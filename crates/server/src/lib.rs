//! Lokaler Webserver von Belegbar: REST-API (`/api`), MCP-Endpunkt (`/mcp`), Belege
//! (`/belege`) aus dem Datenverzeichnis und die gebaute Vue-Oberfläche. Lauscht nur auf 127.0.0.1.
//! Dieselben MCP-Werkzeuge gibt es auch über stdio ([`stdio::starten`], `belegbar mcp`).
//!
//! Schutz: jede Anfrage (auch `/belege` und die Oberfläche) muss `Host`/`Origin` auf localhost
//! haben (gegen DNS-Rebinding). Optional verlangt der Server ein Zugriffstoken
//! (`Authorization: Bearer <token>`) für `/api` und `/mcp`; die Oberfläche bekommt es als
//! `<meta name="belegbar-token">` in der ausgelieferten `index.html` – eine fremde Seite im Browser
//! kann diese wegen der Same-Origin-Policy nicht lesen.
//!
//! Meldungen gibt die REST-API auf Deutsch oder Englisch aus, je Anfrage wählbar (siehe [`sprache`]).

pub mod belege;
pub mod dienste;
pub mod klaeren;
pub mod mcp;
pub mod sprache;
pub mod stdio;

use axum::body::Bytes;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Multipart, Path as UrlPfad, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use belegbar_core::sprache::mit_programmen_in;
use belegbar_core::{Text, t};
use belegbar_import::{Optionen, csv};
use chrono::NaiveDate;
use dienste::{DienstFehler, Filter};
use sprache::{antwort, fehler};
use serde::Deserialize;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use tower_http::services::ServeDir;

/// Gemeinsamer Zustand aller Anfragen.
pub struct Zustand {
    /// Datenverzeichnis (mit `main.beancount` und `belegbar.toml`)
    pub root: PathBuf,
    /// Serialisiert schreibende Vorgänge (Import, UStVA-Buchung, sync)
    pub schreiben: Arc<Mutex<()>>,
    /// Schreibvorgänge committen, wenn git aktiv ist (`false` bei `--kein-commit`)
    pub commit: bool,
    /// Zugriffstoken für `/api` und `/mcp` (`None`: keins verlangt)
    pub token: Option<String>,
}

impl Zustand {
    pub fn neu(root: PathBuf, commit: bool) -> Self {
        Zustand { root, schreiben: Arc::default(), commit, token: None }
    }

    /// Verlangt dieses Zugriffstoken für `/api` und `/mcp`.
    pub fn mit_token(mut self, token: Option<String>) -> Self {
        self.token = token;
        self
    }

    /// Teilt die Schreibsperre mit einem anderen Teil des Programms (App: native Belegerfassung).
    pub fn mit_sperre(mut self, schreiben: Arc<Mutex<()>>) -> Self {
        self.schreiben = schreiben;
        self
    }

    /// Sperre für schreibende Vorgänge
    pub fn sperre(&self) -> std::sync::MutexGuard<'_, ()> {
        self.schreiben.lock().unwrap_or_else(|e| e.into_inner())
    }
}

type Z = State<Arc<Zustand>>;

/// Standardort der gebauten Web-Oberfläche: `web/dist` im Quellbaum, in dem der Server gebaut wurde.
pub fn standard_web() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist")
}

/// Umgebungsvariable mit dem Zugriffstoken für `belegbar serve`
pub const TOKEN_UMGEBUNG: &str = "BELEGBAR_TOKEN";

/// Erzeugt ein zufälliges Zugriffstoken (32 Byte, hexadezimal).
pub fn token_erzeugen() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("Zufallszahlen des Betriebssystems");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Prüft ein vorgegebenes Token: mindestens 16 Zeichen aus `A–Z a–z 0–9 - . _ ~ + / =`.
pub fn token_pruefen_format(t: &str) -> Result<(), Text> {
    if t.len() < 16 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b)) {
        return Err(t!(
            "Zugriffstoken: mindestens 16 Zeichen aus A–Z, a–z, 0–9 und - . _ ~ + / =",
            "access token: at least 16 characters from A–Z, a–z, 0–9 and - . _ ~ + / ="
        ));
    }
    Ok(())
}

/// Startet den Server auf `127.0.0.1:<port>` und läuft bis Strg+C. `web` ist das Verzeichnis
/// der gebauten Oberfläche (`index.html`). `commit = false` schaltet die git-Commits ab.
/// Mit `token` verlangen `/api` und `/mcp` `Authorization: Bearer <token>`.
pub async fn starten(root: PathBuf, web: PathBuf, port: u16, commit: bool, token: Option<String>) -> anyhow::Result<()> {
    if let Some(t) = &token {
        token_pruefen_format(t).map_err(|e| anyhow::anyhow!(e))?;
    }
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
    println!("git:   {}", git_zeile(&root, commit));
    match &token {
        Some(_) => println!("Token: verlangt für /api und /mcp (Authorization: Bearer …); die Oberfläche bekommt es automatisch"),
        None => println!("Token: keins (jeder lokale Prozess kann API und MCP nutzen; --token bzw. {TOKEN_UMGEBUNG} setzt eins)"),
    }
    axum::serve(listener, router_mit(Zustand::neu(root, commit).mit_token(token), web))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// Eine Zeile zum git-Stand für die Startmeldung (`serve`, `mcp`).
pub fn git_zeile(root: &Path, commit: bool) -> String {
    match dienste::git_status(root) {
        Ok(s) if s.aktiv && !commit => "aktiv, aber --kein-commit: Änderungen werden nicht committet".into(),
        Ok(s) if s.aktiv => format!(
            "jede Änderung wird committet (Branch {}{})",
            s.branch.as_deref().unwrap_or("–"),
            if s.auto_push == Some(true) { ", auto_push" } else { "" }
        ),
        Ok(s) => format!("nicht aktiv – {}", s.grund.as_deref().unwrap_or_default()),
        Err(e) => format!("Fehler – {}", e.meldung),
    }
}

/// Router mit Standardzustand (Commits an, wenn git aktiv ist).
pub fn router(root: PathBuf, web: PathBuf) -> Router {
    router_mit(Zustand::neu(root, true), web)
}

/// Eine Datei der Oberfläche: Inhalt und MIME-Typ
pub type WebDatei = (Vec<u8>, String);

/// Woher die gebaute Oberfläche kommt.
#[derive(Clone)]
pub enum Web {
    /// Verzeichnis mit `index.html` (z. B. `web/dist`)
    Verzeichnis(PathBuf),
    /// eingebettet, z. B. in der App: Pfad (ohne führenden `/`) → Datei
    Eingebettet(Arc<dyn Fn(&str) -> Option<WebDatei> + Send + Sync>),
}

/// `index.html` mit dem Zugriffstoken als `<meta name="belegbar-token" content="…">` (vor `</head>`).
pub fn index_mit_token(html: &[u8], token: Option<&str>) -> Vec<u8> {
    let Some(t) = token else { return html.to_vec() };
    let text = String::from_utf8_lossy(html);
    let t = t.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    let meta = format!("<meta name=\"belegbar-token\" content=\"{t}\" />");
    match text.find("</head>") {
        Some(i) => format!("{}{meta}\n{}", &text[..i], &text[i..]).into_bytes(),
        None => format!("{meta}\n{text}").into_bytes(),
    }
}

/// Antwort mit der Oberfläche (`index.html`, ggf. mit Token; nie zwischengespeichert).
fn index_antwort(html: &[u8], mime: &str, token: Option<&str>) -> Response {
    (
        [(header::CONTENT_TYPE, mime.to_string()), (header::CACHE_CONTROL, "no-store".to_string())],
        index_mit_token(html, token),
    )
        .into_response()
}

/// Liefert eine eingebettete Datei; unbekannte Pfade bekommen `index.html` (Single-Page-App), mit
/// dem Zugriffstoken `token`, falls gesetzt.
pub async fn eingebettet_ausliefern(
    quelle: Arc<dyn Fn(&str) -> Option<WebDatei> + Send + Sync>,
    token: Option<String>,
    req: Request,
) -> Response {
    let pfad = req.uri().path().trim_start_matches('/').to_string();
    let datei = if pfad.is_empty() || pfad == "index.html" { None } else { quelle(&pfad) };
    if let Some((inhalt, mime)) = datei {
        return ([(header::CONTENT_TYPE, mime)], inhalt).into_response();
    }
    match quelle("index.html") {
        Some((inhalt, mime)) => index_antwort(&inhalt, &mime, token.as_deref()),
        None => fehler(StatusCode::NOT_FOUND, t!("Oberfläche nicht eingebettet", "the user interface is not included")),
    }
}

/// Liefert eine Datei aus dem Verzeichnis der gebauten Oberfläche; `/`, `/index.html` und
/// unbekannte Pfade bekommen `index.html` (mit Token, falls gesetzt).
async fn verzeichnis_ausliefern(dist: PathBuf, token: Option<String>, req: Request) -> Response {
    let pfad = req.uri().path();
    if pfad != "/" && pfad != "/index.html" {
        let r = match ServeDir::new(&dist).oneshot(req).await {
            Ok(r) => r,
            Err(e) => match e {},
        };
        if r.status() != StatusCode::NOT_FOUND {
            return r.into_response();
        }
    }
    match tokio::fs::read(dist.join("index.html")).await {
        Ok(html) => index_antwort(&html, "text/html; charset=utf-8", token.as_deref()),
        Err(_) => fehler(StatusCode::NOT_FOUND, t!("Oberfläche nicht gebaut (index.html fehlt)", "the user interface is not built (index.html is missing)")),
    }
}

pub fn router_mit(zustand: Zustand, web: PathBuf) -> Router {
    router_mit_web(zustand, Web::Verzeichnis(web))
}

pub fn router_mit_web(zustand: Zustand, web: Web) -> Router {
    let root = zustand.root.clone();
    let token = zustand.token.clone();
    let zustand = Arc::new(zustand);

    let api = Router::new()
        .route("/api/status", get(status))
        .route("/api/konfig", get(konfig))
        .route("/api/buchungen", get(buchungen))
        .route("/api/buchungen/klaeren", get(klaeren_auskunft).post(buchung_klaeren))
        .route("/api/salden", get(salden))
        .route("/api/ustva/{jahr}/{quartal}", get(ustva))
        .route("/api/ustva/{jahr}/{quartal}/buchen", post(ustva_buchen))
        .route("/api/git", get(git_status))
        .route("/api/git/sync", post(git_sync))
        .route("/api/verlauf", get(verlauf))
        .route("/api/import", post(import).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/import/vorschau", post(import_vorschau).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/belege", get(belege_liste).post(beleg_hinzufuegen).layer(DefaultBodyLimit::max(128 * 1024 * 1024)))
        .route("/api/belege/zuordnen", post(beleg_zuordnen))
        .route("/api/belege/loesen", post(beleg_loesen))
        .route("/api/belege/aendern", post(beleg_aendern))
        .route("/api/auslagen", post(auslage_buchen).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/aufwandskonten", get(aufwandskonten))
        .route("/api/{*rest}", any(|| async { fehler(StatusCode::NOT_FOUND, t!("unbekannter API-Pfad", "unknown API path")) }))
        .route("/mcp", post(mcp_post).get(mcp_get).delete(mcp_get))
        .route_layer(middleware::from_fn_with_state(token.clone(), token_verlangen))
        .with_state(zustand);

    let belege = Router::new().fallback_service(ServeDir::new(root.join("belege"))).layer(middleware::from_fn(beleg_ausliefern));
    // `/belege` ohne Pfad ist die Seite der Oberfläche, `/belege/…` sind die Dateien
    let r = api.nest_service("/belege/", belege);
    let r = match web {
        Web::Verzeichnis(dist) => r.fallback(move |req: Request| verzeichnis_ausliefern(dist.clone(), token.clone(), req)),
        Web::Eingebettet(quelle) => r.fallback(move |req: Request| eingebettet_ausliefern(quelle.clone(), token.clone(), req)),
    };
    // Host/Origin-Prüfung für alles: API, MCP, Belege und Oberfläche
    r.layer(middleware::from_fn(herkunft_pruefen)).layer(middleware::from_fn(sprache::anfrage))
}

// ---------------------------------------------------------------- Hilfen

impl IntoResponse for DienstFehler {
    fn into_response(self) -> Response {
        fehler(StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), self.meldung)
    }
}

/// Führt blockierende Arbeit (Dateizugriffe, pdftotext) außerhalb des Async-Runtimes aus.
async fn blockierend<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    let s = sprache::aktuelle();
    tokio::task::spawn_blocking(move || mit_programmen_in(s, f))
        .await
        .map_err(|e| fehler(StatusCode::INTERNAL_SERVER_ERROR, t!("interner Fehler: {e}", "internal error: {e}")))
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

/// Middleware: Host/Origin müssen auf localhost zeigen (403 sonst).
pub async fn herkunft_pruefen(req: Request, next: Next) -> Response {
    if !herkunft_erlaubt(req.headers()) {
        return fehler(StatusCode::FORBIDDEN, t!("Zugriff nur von localhost erlaubt", "access is only allowed from localhost"));
    }
    next.run(req).await
}

/// Middleware für Belegdateien: Typ nie erraten lassen und XML nur als Text. Belege kommen von Dritten;
/// ein XML mit eingebettetem XHTML-Skript liefe sonst im Ursprung der Oberfläche.
async fn beleg_ausliefern(req: Request, next: Next) -> Response {
    let xml = req.uri().path().to_ascii_lowercase().ends_with(".xml");
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    if xml {
        h.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("text/plain; charset=utf-8"));
    }
    r
}

/// Vergleich in konstanter Zeit (bezogen auf den Inhalt)
fn gleich(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Ist die Anfrage mit `Authorization: Bearer <token>` versehen (bzw. kein Token verlangt)?
pub fn token_erlaubt(headers: &HeaderMap, token: Option<&str>) -> bool {
    let Some(t) = token else { return true };
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .is_some_and(|v| gleich(v.trim().as_bytes(), t.as_bytes()))
}

/// Middleware: verlangt das Zugriffstoken (401 sonst).
pub async fn token_verlangen(State(token): State<Option<String>>, req: Request, next: Next) -> Response {
    if !token_erlaubt(req.headers(), token.as_deref()) {
        let mut r = fehler(StatusCode::UNAUTHORIZED, t!("Zugriffstoken fehlt oder ist falsch (Authorization: Bearer …)", "the access token is missing or wrong (Authorization: Bearer …)"));
        r.headers_mut().insert(header::WWW_AUTHENTICATE, header::HeaderValue::from_static("Bearer"));
        return r;
    }
    next.run(req).await
}

// ---------------------------------------------------------------- REST

async fn status(State(z): Z) -> Response {
    match blockierend(move || dienste::status(&z.root)).await {
        Ok(Ok(s)) => antwort(s),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

async fn konfig(State(z): Z) -> Response {
    match blockierend(move || dienste::konfig_info(&z.root)).await {
        Ok(Ok(k)) => antwort(k),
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
        return fehler(StatusCode::BAD_REQUEST, t!("ungültige Parameter (jahr=JJJJ, monat=1–12)", "invalid parameters (jahr=YYYY, monat=1–12)"));
    };
    let f = Filter { jahr: q.jahr, monat: q.monat, suche: q.suche };
    match blockierend(move || dienste::buchungen(&z.root, &f)).await {
        Ok(b) => antwort(b),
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
            Err(_) => return fehler(StatusCode::BAD_REQUEST, t!("Datum ungültig: {d} (JJJJ-MM-TT)", "invalid date: {d} (YYYY-MM-DD)")),
        },
        Err(_) => return fehler(StatusCode::BAD_REQUEST, t!("ungültige Parameter", "invalid parameters")),
    };
    match blockierend(move || dienste::salden(&z.root, datum)).await {
        Ok(s) => antwort(s),
        Err(r) => r,
    }
}

type JahrQuartal = Result<UrlPfad<(i32, u32)>, PathRejection>;

async fn ustva(State(z): Z, p: JahrQuartal) -> Response {
    let Ok(UrlPfad((jahr, quartal))) = p else {
        return fehler(StatusCode::BAD_REQUEST, t!("Pfad: /api/ustva/<jahr>/<quartal 1–4>", "path: /api/ustva/<year>/<quarter 1–4>"));
    };
    match blockierend(move || dienste::ustva(&z.root, jahr, quartal)).await {
        Ok(Ok(u)) => antwort(u),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

async fn ustva_buchen(State(z): Z, p: JahrQuartal) -> Response {
    let Ok(UrlPfad((jahr, quartal))) = p else {
        return fehler(StatusCode::BAD_REQUEST, t!("Pfad: /api/ustva/<jahr>/<quartal 1–4>/buchen", "path: /api/ustva/<year>/<quarter 1–4>/buchen"));
    };
    let r = blockierend(move || {
        let _sperre = z.sperre();
        dienste::ustva_buchen(&z.root, jahr, quartal, z.commit)
    })
    .await;
    match r {
        Ok(Ok(u)) => antwort(u),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

/// Formular zum Import
#[derive(Default)]
struct ImportFormular {
    dateien: Vec<(tempfile::NamedTempFile, String)>,
    optionen: Optionen,
    lesen: csv::Leseart,
}

async fn import_formular(mut mp: Multipart) -> Result<ImportFormular, Response> {
    let schlecht = |m: Text| fehler(StatusCode::BAD_REQUEST, m);
    let intern = |e: std::io::Error| fehler(StatusCode::INTERNAL_SERVER_ERROR, t!("Temporärdatei: {e}", "temporary file: {e}"));
    let mut f = ImportFormular::default();
    while let Some(feld) = mp.next_field().await.map_err(|e| schlecht(t!("Upload fehlerhaft: {e}", "the upload failed: {e}")))? {
        let an = |w: &str| matches!(w.trim(), "true" | "1" | "on");
        match feld.name().unwrap_or_default().to_string().as_str() {
            // „pdf" heißt das Feld seit der ersten Fassung; es nimmt jedes Format
            art @ ("pdf" | "datei" | "auszug_pdf") => {
                let name = feld.file_name().unwrap_or("upload.pdf").to_string();
                let daten = feld.bytes().await.map_err(|e| schlecht(t!("{name}: Upload fehlerhaft: {e}", "{name}: the upload failed: {e}")))?;
                if art == "auszug_pdf" {
                    f.optionen.auszug_pdf = Some(daten.to_vec());
                    continue;
                }
                let mut tmp = tempfile::Builder::new().prefix("belegbar-upload-").suffix(".datei").tempfile().map_err(intern)?;
                tmp.write_all(&daten).and_then(|_| tmp.flush()).map_err(intern)?;
                f.dateien.push((tmp, name));
            }
            name => {
                let wert = feld.text().await.unwrap_or_default();
                let json = |e: serde_json::Error| schlecht(t!("ungültige Angaben: {e}", "invalid values: {e}"));
                match name {
                    "force" => f.optionen.force = an(&wert),
                    "ohne_saldo" => f.optionen.ohne_saldo = an(&wert),
                    "schlusssaldo" if !wert.trim().is_empty() => f.optionen.schlusssaldo = Some(csv::eingabe(&wert).map_err(schlecht)?),
                    "zuordnung" if !wert.trim().is_empty() => f.optionen.csv = Some(serde_json::from_str(&wert).map_err(json)?),
                    "lesen" if !wert.trim().is_empty() => f.lesen = serde_json::from_str(&wert).map_err(json)?,
                    _ => {}
                }
            }
        }
    }
    Ok(f)
}

/// `multipart/form-data`: ein oder mehrere Felder `datei` (oder `pdf`), optional `force=true`; zu einer einzelnen Datei
/// auch `zuordnung` (JSON, CSV-Spalten), `schlusssaldo` oder `ohne_saldo=true` und `auszug_pdf` (PDF zum Ablegen).
async fn import(State(z): Z, mp: Multipart) -> Response {
    let f = match import_formular(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let dateien: Vec<(PathBuf, String)> = f.dateien.iter().map(|(t, n)| (t.path().to_path_buf(), n.clone())).collect();
            let _sperre = z.sperre();
            dienste::importieren_mit(&z.root, &dateien, &f.optionen, z.commit)
        })
        .await,
    )
}

/// Wie [`import`] für eine Datei, schreibt aber nichts. Bei CSV zusätzlich `lesen` (JSON: `trennzeichen`, `zeichensatz`,
/// `kopfzeile`), um den Vorschlag zu steuern.
async fn import_vorschau(State(z): Z, mp: Multipart) -> Response {
    let f = match import_formular(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || match f.dateien.as_slice() {
            [(t, n)] => dienste::import_vorschau(&z.root, (t.path(), n), &f.lesen, &f.optionen),
            _ => Err(DienstFehler::ungueltig(t!("genau eine Datei angeben", "give exactly one file"))),
        })
        .await,
    )
}

// ---------------------------------------------------------------- Belege

/// Ergebnis eines Dienstes als JSON-Antwort
fn json_antwort<T: serde::Serialize>(r: Result<Result<T, DienstFehler>, Response>) -> Response {
    match r {
        Ok(Ok(v)) => antwort(v),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

async fn belege_liste(State(z): Z) -> Response {
    json_antwort(blockierend(move || belege::uebersicht(&z.root)).await)
}

async fn aufwandskonten(State(z): Z) -> Response {
    json_antwort(blockierend(move || belege::aufwandskonten(&z.root)).await)
}

/// Liest ein Formular: Dateien (`datei`) und Textfelder (leere entfallen).
async fn formular(mut mp: Multipart) -> Result<(Vec<belege::Datei>, serde_json::Map<String, Value>), Response> {
    let schlecht = |m: Text| fehler(StatusCode::BAD_REQUEST, m);
    let (mut dateien, mut felder) = (Vec::new(), serde_json::Map::new());
    while let Some(feld) = mp.next_field().await.map_err(|e| schlecht(t!("Upload fehlerhaft: {e}", "the upload failed: {e}")))? {
        let Some(name) = feld.name().map(str::to_string) else { continue };
        if name == "datei" {
            let dateiname = feld.file_name().unwrap_or("beleg").to_string();
            let daten = feld.bytes().await.map_err(|e| schlecht(t!("{dateiname}: Upload fehlerhaft: {e}", "{dateiname}: the upload failed: {e}")))?;
            dateien.push(belege::Datei { name: dateiname, daten: daten.to_vec(), text: None });
        } else {
            let wert = feld.text().await.map_err(|e| schlecht(Text::roh(format!("{name}: {e}"))))?;
            if !wert.trim().is_empty() {
                felder.insert(name, Value::String(wert.trim().to_string()));
            }
        }
    }
    Ok((dateien, felder))
}

fn aus_feldern<T: serde::de::DeserializeOwned>(felder: serde_json::Map<String, Value>) -> Result<T, Response> {
    serde_json::from_value(Value::Object(felder)).map_err(|e| fehler(StatusCode::BAD_REQUEST, t!("ungültige Angaben: {e}", "invalid values: {e}")))
}

/// `multipart/form-data`: ein oder mehrere Felder `datei`, optional die Angaben zum Beleg
/// (`datum`, `betrag`, …; nur bei einer Datei).
async fn beleg_hinzufuegen(State(z): Z, mp: Multipart) -> Response {
    let (dateien, felder) = match formular(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    let angaben = match aus_feldern(felder) {
        Ok(a) => a,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let _sperre = z.sperre();
            belege::hinzufuegen(&z.root, &dateien, angaben, None, z.commit)
        })
        .await,
    )
}

/// JSON-Body lesen; Fehler in der üblichen Form `{fehler}`
fn koerper<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|e| fehler(StatusCode::BAD_REQUEST, t!("ungültige Anfrage: {e}", "invalid request: {e}")))
}

#[derive(Deserialize)]
struct KlaerenQuery {
    buchung: String,
    /// Beleg im Eingang, der gerade zugeordnet wird
    beleg: Option<String>,
}

/// Konten, Vorschläge und Vorbelegung für „Wofür war das?"
async fn klaeren_auskunft(State(z): Z, q: Result<Query<KlaerenQuery>, QueryRejection>) -> Response {
    let Ok(Query(q)) = q else {
        return fehler(StatusCode::BAD_REQUEST, t!("Parameter `buchung` (Schlüssel) fehlt", "the parameter `buchung` (key) is missing"));
    };
    json_antwort(blockierend(move || klaeren::auskunft(&z.root, &q.buchung, q.beleg.as_deref())).await)
}

async fn buchung_klaeren(State(z): Z, body: Bytes) -> Response {
    let a = match koerper(&body).and_then(|v| klaeren::Anfrage::aus_json(v).map_err(|e| fehler(StatusCode::BAD_REQUEST, e))) {
        Ok(a) => a,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let _sperre = z.sperre();
            a.ausfuehren(&z.root, z.commit)
        })
        .await,
    )
}

#[derive(Deserialize)]
struct ZuordnenAnfrage {
    datei: String,
    buchung: String,
    /// ungeklärte Buchung im selben Schritt klären
    klaerung: Option<klaeren::Angaben>,
}

async fn beleg_zuordnen(State(z): Z, body: Bytes) -> Response {
    let a: ZuordnenAnfrage = match koerper(&body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let _sperre = z.sperre();
            belege::zuordnen_und_klaeren(&z.root, &a.datei, &a.buchung, a.klaerung.as_ref(), z.commit)
        })
        .await,
    )
}

#[derive(Deserialize)]
struct LoesenAnfrage {
    datei: String,
}

async fn beleg_loesen(State(z): Z, body: Bytes) -> Response {
    let a: LoesenAnfrage = match koerper(&body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let _sperre = z.sperre();
            belege::loesen(&z.root, &a.datei, z.commit)
        })
        .await,
    )
}

#[derive(Deserialize)]
struct AendernAnfrage {
    datei: String,
    /// ersetzt alle Angaben; fehlende werden geleert
    angaben: belege::Angaben,
    #[serde(default)]
    ignorieren: bool,
}

async fn beleg_aendern(State(z): Z, body: Bytes) -> Response {
    let a: AendernAnfrage = match koerper(&body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let _sperre = z.sperre();
            belege::aendern(&z.root, &a.datei, a.angaben, a.ignorieren, z.commit)
        })
        .await,
    )
}

/// `multipart/form-data`: Beleg als Feld `datei` oder `eingang` (Pfad eines Belegs im Eingang), dazu
/// `datum`, `betrag`, `lieferant`, `text`, `konto`, optional `ust_satz`, `rechnungsnummer`.
async fn auslage_buchen(State(z): Z, mp: Multipart) -> Response {
    let (mut dateien, mut felder) = match formular(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    let beleg = match (dateien.pop(), dateien.is_empty(), felder.remove("eingang")) {
        (Some(d), true, None) => belege::AuslageBeleg::Neu(d),
        (None, _, Some(Value::String(e))) => belege::AuslageBeleg::Eingang(e),
        _ => return fehler(StatusCode::BAD_REQUEST, t!("genau ein Beleg nötig: `datei` oder `eingang`", "exactly one receipt is needed: `datei` or `eingang`")),
    };
    let auslage = match aus_feldern(felder) {
        Ok(a) => a,
        Err(r) => return r,
    };
    json_antwort(
        blockierend(move || {
            let _sperre = z.sperre();
            belege::auslage_buchen(&z.root, auslage, beleg, z.commit)
        })
        .await,
    )
}

// ---------------------------------------------------------------- git

async fn git_status(State(z): Z) -> Response {
    match blockierend(move || dienste::git_status(&z.root)).await {
        Ok(Ok(s)) => antwort(s),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

async fn git_sync(State(z): Z) -> Response {
    let r = blockierend(move || {
        let _sperre = z.sperre();
        dienste::sync(&z.root)
    })
    .await;
    match r {
        Ok(Ok(s)) => antwort(s),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct VerlaufQuery {
    n: Option<usize>,
}

async fn verlauf(State(z): Z, q: Result<Query<VerlaufQuery>, QueryRejection>) -> Response {
    let Ok(Query(q)) = q else {
        return fehler(StatusCode::BAD_REQUEST, t!("ungültige Parameter (n = Anzahl Commits)", "invalid parameters (n = number of commits)"));
    };
    let n = q.n.unwrap_or(20);
    match blockierend(move || dienste::verlauf(&z.root, n)).await {
        Ok(Ok(v)) => antwort(v),
        Ok(Err(e)) => e.into_response(),
        Err(r) => r,
    }
}

// ---------------------------------------------------------------- MCP

/// Akzeptiert der Client JSON (`Accept` mit `application/json`, `application/*` oder `*/*`)?
fn akzeptiert_json(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|t| {
        let typ = t.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        matches!(typ.as_str(), "application/json" | "application/*" | "*/*")
    })
}

async fn mcp_post(State(z): Z, headers: HeaderMap, body: Bytes) -> Response {
    let rpc = |status: StatusCode, code: i64, m: String| (status, Json(mcp::rpc_fehler(&Value::Null, code, m))).into_response();
    if !akzeptiert_json(&headers) {
        return rpc(StatusCode::NOT_ACCEPTABLE, -32600, "Not Acceptable: Accept muss application/json enthalten".into());
    }
    let protokoll = match headers.get("mcp-protocol-version").map(|v| v.to_str().unwrap_or("")) {
        None => None,
        Some(v) if mcp::PROTOKOLLE.contains(&v) => Some(v.to_string()),
        Some(v) => {
            return rpc(
                StatusCode::BAD_REQUEST,
                -32600,
                format!("MCP-Protocol-Version „{v}\" nicht unterstützt (unterstützt: {})", mcp::PROTOKOLLE.join(", ")),
            );
        }
    };
    let wert: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return rpc(StatusCode::BAD_REQUEST, -32700, format!("Parse error: {e}")),
    };
    if let Err(f) = mcp::batch_pruefen(&wert, protokoll.as_deref()) {
        return (StatusCode::BAD_REQUEST, Json(f)).into_response();
    }
    match blockierend(move || mcp::body(&z, &wert, protokoll.as_deref())).await {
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
