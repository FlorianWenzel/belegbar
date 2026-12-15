//! Lokaler Webserver von Belegbar: REST-API (`/api`), MCP-Endpunkt (`/mcp`), Belege
//! (`/belege`) aus dem Datenverzeichnis und die gebaute Vue-Oberfläche. Lauscht nur auf 127.0.0.1.

pub mod dienste;
pub mod mcp;

use axum::body::Bytes;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Multipart, Path as UrlPfad, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use chrono::NaiveDate;
use dienste::{DienstFehler, Filter};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tower_http::services::{ServeDir, ServeFile};

/// Gemeinsamer Zustand aller Anfragen.
pub struct Zustand {
    /// Datenverzeichnis (mit `main.beancount` und `belegbar.toml`)
    pub root: PathBuf,
    /// Serialisiert schreibende Vorgänge (Import, UStVA-Buchung)
    pub schreiben: Mutex<()>,
}

type Z = State<Arc<Zustand>>;

/// Standardort der gebauten Web-Oberfläche: `web/dist` im Quellbaum, in dem der Server gebaut wurde.
pub fn standard_web() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist")
}

/// Startet den Server auf `127.0.0.1:<port>` und läuft bis Strg+C. `web` ist das Verzeichnis
/// der gebauten Oberfläche (`index.html`).
pub async fn starten(root: PathBuf, web: PathBuf, port: u16) -> anyhow::Result<()> {
    // Konfiguration und Regeln vorab prüfen, damit Fehler sofort auffallen
    let konfig = dienste::konfig(&root).map_err(|e| anyhow::anyhow!(e.meldung))?;
    belegbar_import::regeln::Regelwerk::neu(&konfig).map_err(|e| anyhow::anyhow!("belegbar.toml: {e}"))?;
    let web = web.canonicalize().unwrap_or(web);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Belegbar läuft auf http://127.0.0.1:{port}  (MCP: http://127.0.0.1:{port}/mcp)");
    println!("Firma: {}", konfig.firma.name);
    println!("Daten: {}", root.display());
    if web.join("index.html").is_file() {
        println!("Web:   {}", web.display());
    } else {
        println!("Web:   {} fehlt – erst `npm run build` in web/ (oder --web angeben); API und MCP laufen trotzdem", web.display());
    }
    axum::serve(listener, router(root, web))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

pub fn router(root: PathBuf, web: PathBuf) -> Router {
    let dist = web;
    let spa = ServeDir::new(&dist).fallback(ServeFile::new(dist.join("index.html")));
    let zustand = Arc::new(Zustand { root: root.clone(), schreiben: Mutex::new(()) });

    let api = Router::new()
        .route("/api/status", get(status))
        .route("/api/konfig", get(konfig))
        .route("/api/buchungen", get(buchungen))
        .route("/api/salden", get(salden))
        .route("/api/ustva/{jahr}/{quartal}", get(ustva))
        .route("/api/ustva/{jahr}/{quartal}/buchen", post(ustva_buchen))
        .route("/api/import", post(import).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/{*rest}", any(|| async { fehler(StatusCode::NOT_FOUND, "unbekannter API-Pfad") }))
        .route("/mcp", post(mcp_post).get(mcp_get).delete(mcp_get))
        .layer(middleware::from_fn(herkunft_pruefen))
        .with_state(zustand);

    api.nest_service("/belege", ServeDir::new(root.join("belege"))).fallback_service(spa)
}

// ---------------------------------------------------------------- Hilfen

fn fehler(status: StatusCode, meldung: impl Into<String>) -> Response {
    (status, Json(json!({ "fehler": meldung.into() }))).into_response()
}

impl IntoResponse for DienstFehler {
    fn into_response(self) -> Response {
        fehler(StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), self.meldung)
    }
}

/// Führt blockierende Arbeit (Dateizugriffe, pdftotext) außerhalb des Async-Runtimes aus.
async fn blockierend<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| fehler(StatusCode::INTERNAL_SERVER_ERROR, format!("interner Fehler: {e}")))
}

fn lokal(wert: &str, mit_schema: bool) -> bool {
    let rest = if mit_schema {
        match wert.strip_prefix("http://").or_else(|| wert.strip_prefix("https://")) {
            Some(r) => r,
            None => return false,
        }
    } else {
        wert
    };
    let host = if let Some(r) = rest.strip_prefix("[::1]") {
        return r.is_empty() || (r.starts_with(':') && r[1..].bytes().all(|b| b.is_ascii_digit()));
    } else {
        rest
    };
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    matches!(name, "localhost" | "127.0.0.1") && port.bytes().all(|b| b.is_ascii_digit())
}

/// Schutz gegen DNS-Rebinding: ein vorhandener `Origin`-Header muss `http://localhost:*` oder
/// `http://127.0.0.1:*` sein, ein vorhandener `Host`-Header muss auf localhost/127.0.0.1 zeigen.
pub fn herkunft_erlaubt(headers: &HeaderMap) -> bool {
    let ok = |name, mit_schema| match headers.get(name) {
        None => true,
        Some(v) => v.to_str().is_ok_and(|s| lokal(s, mit_schema)),
    };
    ok(header::ORIGIN, true) && ok(header::HOST, false)
}

async fn herkunft_pruefen(req: Request, next: Next) -> Response {
    if !herkunft_erlaubt(req.headers()) {
        return fehler(StatusCode::FORBIDDEN, "Zugriff nur von localhost erlaubt");
    }
    next.run(req).await
}

// ---------------------------------------------------------------- REST

async fn status(State(z): Z) -> Response {
    match blockierend(move || dienste::status(&z.root)).await {
        Ok(Ok(s)) => Json(s).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

async fn konfig(State(z): Z) -> Response {
    match blockierend(move || dienste::konfig_info(&z.root)).await {
        Ok(Ok(k)) => Json(k).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct BuchungenQuery {
    jahr: Option<i32>,
    monat: Option<u32>,
    suche: Option<String>,
}

async fn buchungen(State(z): Z, q: Result<Query<BuchungenQuery>, QueryRejection>) -> Response {
    let Ok(Query(q)) = q else {
        return fehler(StatusCode::BAD_REQUEST, "ungültige Parameter (jahr=JJJJ, monat=1–12)");
    };
    let f = Filter { jahr: q.jahr, monat: q.monat, suche: q.suche };
    match blockierend(move || dienste::buchungen(&z.root, &f)).await {
        Ok(b) => Json(b).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct SaldenQuery {
    datum: Option<String>,
}

async fn salden(State(z): Z, q: Result<Query<SaldenQuery>, QueryRejection>) -> Response {
    let datum = match q.map(|Query(q)| q.datum.filter(|d| !d.is_empty())) {
        Ok(None) => None,
        Ok(Some(d)) => match NaiveDate::parse_from_str(&d, "%Y-%m-%d") {
            Ok(d) => Some(d),
            Err(_) => return fehler(StatusCode::BAD_REQUEST, format!("Datum ungültig: {d} (JJJJ-MM-TT)")),
        },
        Err(_) => return fehler(StatusCode::BAD_REQUEST, "ungültige Parameter"),
    };
    match blockierend(move || dienste::salden(&z.root, datum)).await {
        Ok(s) => Json(s).into_response(),
        Err(r) => r,
    }
}

type JahrQuartal = Result<UrlPfad<(i32, u32)>, PathRejection>;

async fn ustva(State(z): Z, p: JahrQuartal) -> Response {
    let Ok(UrlPfad((jahr, quartal))) = p else {
        return fehler(StatusCode::BAD_REQUEST, "Pfad: /api/ustva/<jahr>/<quartal 1–4>");
    };
    match blockierend(move || dienste::ustva(&z.root, jahr, quartal)).await {
        Ok(Ok(u)) => Json(u).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

async fn ustva_buchen(State(z): Z, p: JahrQuartal) -> Response {
    let Ok(UrlPfad((jahr, quartal))) = p else {
        return fehler(StatusCode::BAD_REQUEST, "Pfad: /api/ustva/<jahr>/<quartal 1–4>/buchen");
    };
    let r = blockierend(move || {
        let _sperre = z.schreiben.lock().unwrap_or_else(|e| e.into_inner());
        dienste::ustva_buchen(&z.root, jahr, quartal)
    })
    .await;
    match r {
        Ok(Ok(u)) => Json(u).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

/// `multipart/form-data`: ein oder mehrere Felder `pdf` (Dateien), optional `force=true`.
async fn import(State(z): Z, mut mp: Multipart) -> Response {
    let mut dateien: Vec<(tempfile::NamedTempFile, String)> = Vec::new();
    let mut force = false;
    loop {
        let feld = match mp.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => return fehler(StatusCode::BAD_REQUEST, format!("Upload fehlerhaft: {e}")),
        };
        match feld.name() {
            Some("pdf") => {
                let name = feld.file_name().unwrap_or("upload.pdf").to_string();
                let daten = match feld.bytes().await {
                    Ok(d) => d,
                    Err(e) => return fehler(StatusCode::BAD_REQUEST, format!("{name}: Upload fehlerhaft: {e}")),
                };
                let tmp = tempfile::Builder::new().prefix("belegbar-upload-").suffix(".pdf").tempfile();
                let mut tmp = match tmp {
                    Ok(t) => t,
                    Err(e) => return fehler(StatusCode::INTERNAL_SERVER_ERROR, format!("Temporärdatei: {e}")),
                };
                if let Err(e) = tmp.write_all(&daten).and_then(|_| tmp.flush()) {
                    return fehler(StatusCode::INTERNAL_SERVER_ERROR, format!("Temporärdatei: {e}"));
                }
                dateien.push((tmp, name));
            }
            Some("force") => {
                let wert = feld.text().await.unwrap_or_default();
                force = matches!(wert.trim(), "true" | "1" | "on");
            }
            _ => {}
        }
    }
    let r = blockierend(move || {
        let pdfs: Vec<(PathBuf, String)> = dateien.iter().map(|(t, n)| (t.path().to_path_buf(), n.clone())).collect();
        let _sperre = z.schreiben.lock().unwrap_or_else(|e| e.into_inner());
        let r = dienste::importieren(&z.root, &pdfs, force);
        drop(dateien);
        r
    })
    .await;
    match r {
        Ok(Ok(i)) => Json(i).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

// ---------------------------------------------------------------- MCP

async fn mcp_post(State(z): Z, body: Bytes) -> Response {
    let wert: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(mcp::rpc_fehler(&Value::Null, -32700, format!("Parse error: {e}"))))
                .into_response();
        }
    };
    match blockierend(move || mcp::body(&z, &wert)).await {
        Ok(Some(antwort)) => Json(antwort).into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r,
    }
}

/// Kein SSE-Stream und keine Sitzungen: GET/DELETE sind nicht erlaubt.
async fn mcp_get() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response()
}

#[cfg(test)]
mod tests;
