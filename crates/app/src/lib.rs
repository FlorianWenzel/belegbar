//! Belegbar als App (Tauri 2, Desktop und Android).
//!
//! Die App bettet den bekannten axum-Server ein: Er lauscht auf `127.0.0.1` (Desktop: fester
//! Port 7347, falls frei – dann steht auch der MCP-Endpunkt `/mcp` unter einer festen Adresse
//! bereit, solange die App läuft; Android: zufälliger Port), und das Webview lädt die
//! Oberfläche von dort. So gibt es nur eine API (`/api/*`), und `web/` bleibt unverändert
//! nutzbar – im Browser mit `belegbar serve` wie in der App. Die Oberfläche ist in das Programm
//! eingebettet (Tauri-Assets) und wird vom Server ausgeliefert.
//!
//! Zusätzlich zur API des Servers gibt es hier `/api/app/*` für die Einrichtung:
//! Deploy-Key erzeugen (ed25519, im App-Verzeichnis), Repository per SSH klonen oder (Desktop)
//! einen vorhandenen Ordner wählen, Einstellungen anzeigen und zurücksetzen. Solange kein
//! Datenverzeichnis eingerichtet ist, antwortet die übrige API mit 409 und die Oberfläche zeigt
//! die Einrichtung.

#[cfg(target_os = "android")]
mod nativ;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use belegbar_core::git::{self, Backend, GitKonfig, GitLokal, ssh};
use belegbar_server::{Web, WebDatei, Zustand, dienste};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tower::ServiceExt;

/// Port auf dem Desktop (MCP-Adresse bleibt so gleich); belegt → zufälliger Port
const DESKTOP_PORT: u16 = 7347;

/// Einstellungen der App (`<app-config>/einstellungen.json`)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Einstellungen {
    /// gewähltes Datenverzeichnis
    #[serde(default, skip_serializing_if = "Option::is_none")]
    daten: Option<PathBuf>,
    /// Port des eingebetteten Servers (Desktop; Standard 7347)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    /// Zugriffstoken für `/api` und `/mcp` (beim ersten Start erzeugt, bleibt gleich, damit
    /// eingerichtete MCP-Clients weiter funktionieren)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    /// App-Sperre: Öffnen nur mit Biometrie/Gerätesperre (Android)
    #[serde(default)]
    sperre: bool,
    /// Benachrichtigungen zu Fristen (Android)
    #[serde(default)]
    erinnerungen: bool,
    /// Zustimmung zu Googles ML Kit für Scanner und Texterkennung (Android); `None` = noch nicht gefragt
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mlkit: Option<bool>,
}

struct Pfade {
    einstellungen: PathBuf,
    /// App-Daten: Klone der Datenrepositories
    daten: PathBuf,
    /// privater Deploy-Key (`<app-data>/schluessel/id_ed25519`, Rechte 0600)
    schluessel: PathBuf,
    known_hosts: PathBuf,
}

struct App {
    pfade: Pfade,
    einstellungen: Mutex<Einstellungen>,
    /// Router des eingerichteten Datenverzeichnisses
    daten_router: RwLock<Option<Router>>,
    web: Web,
    port: u16,
    /// Zugriffstoken für `/api` und `/mcp` (immer gesetzt)
    token: String,
    /// Grund, warum das gespeicherte Datenverzeichnis nicht geöffnet werden konnte
    fehler: Mutex<Option<String>>,
    /// serialisiert Einrichtungsvorgänge (Klonen, Wechseln)
    einrichten: Mutex<()>,
    /// Schreibsperre des Datenverzeichnisses, gemeinsam mit dem eingebetteten Server
    schreiben: Arc<Mutex<()>>,
    /// App-Sperre aktiv: bis zum Entsperren beantwortet der Server nichts aus der Buchhaltung
    gesperrt: AtomicBool,
}

type S = State<Arc<App>>;

fn fehler(status: StatusCode, meldung: impl Into<String>) -> Response {
    (status, Json(json!({ "fehler": meldung.into() }))).into_response()
}

async fn blockierend<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, Response> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(fehler(StatusCode::BAD_REQUEST, e)),
        Err(e) => Err(fehler(StatusCode::INTERNAL_SERVER_ERROR, format!("interner Fehler: {e}"))),
    }
}

impl App {
    fn einstellungen_speichern(&self, e: &Einstellungen) -> Result<(), String> {
        if let Some(d) = self.pfade.einstellungen.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(e).map_err(|e| e.to_string())?;
        std::fs::write(&self.pfade.einstellungen, text).map_err(|e| e.to_string())
    }

    /// Öffnet das Datenverzeichnis und setzt den Router (oder merkt sich den Fehler).
    fn daten_oeffnen(&self, daten: Option<&Path>) -> Result<(), String> {
        let ergebnis = match daten {
            None => Ok(None),
            Some(d) => belegbar_core::konfig::daten_finden(Some(d), None, d)
                .and_then(|(root, _)| dienste::konfig(&root).map(|_| root).map_err(|e| e.meldung))
                .map(|root| {
                    let z = Zustand::neu(root, true).mit_token(Some(self.token.clone())).mit_sperre(self.schreiben.clone());
                    Some(belegbar_server::router_mit_web(z, self.web.clone()))
                }),
        };
        let mut r = self.daten_router.write().unwrap_or_else(|e| e.into_inner());
        let mut f = self.fehler.lock().unwrap_or_else(|e| e.into_inner());
        match ergebnis {
            Ok(router) => {
                *r = router;
                *f = None;
                Ok(())
            }
            Err(e) => {
                *r = None;
                *f = Some(e.clone());
                Err(e)
            }
        }
    }

    fn einstellungen(&self) -> Einstellungen {
        self.einstellungen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn einstellungen_aendern(&self, f: impl FnOnce(&mut Einstellungen)) -> Result<(), String> {
        let mut e = self.einstellungen.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut e);
        self.einstellungen_speichern(&e)
    }

    fn daten(&self) -> Option<PathBuf> {
        self.einstellungen().daten
    }

    /// Darf ML Kit benutzt werden? Nur nach ausdrücklicher Zustimmung.
    #[cfg(target_os = "android")]
    fn mlkit(&self) -> bool {
        self.einstellungen().mlkit == Some(true)
    }

    #[cfg(target_os = "android")]
    fn sperre(&self) -> std::sync::MutexGuard<'_, ()> {
        self.schreiben.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Datenverzeichnis setzen und speichern
    fn daten_setzen(&self, daten: Option<PathBuf>) -> Result<(), String> {
        self.daten_oeffnen(daten.as_deref())?;
        self.einstellungen_aendern(|e| e.daten = daten)
    }

    /// Liegt das Datenverzeichnis im App-Verzeichnis (von der App geklont)?
    fn ist_app_klon(&self, d: &Path) -> bool {
        d.starts_with(&self.pfade.daten)
    }

    fn schluessel(&self) -> Option<ssh::Oeffentlich> {
        self.pfade.schluessel.is_file().then(|| ssh::oeffentlich(&self.pfade.schluessel).ok()).flatten()
    }

    fn mcp_url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
}

// ---------------------------------------------------------------- /api/app

#[derive(Serialize)]
struct AppZustand {
    app: bool,
    /// Betriebssystem (`macos`, `android`, …)
    plattform: &'static str,
    desktop: bool,
    eingerichtet: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    daten: Option<String>,
    /// von der App geklont (liegt im App-Verzeichnis)
    app_klon: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    fehler: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend: Option<Backend>,
    /// Deploy-Key der App (öffentlicher Teil)
    #[serde(skip_serializing_if = "Option::is_none")]
    schluessel: Option<ssh::Oeffentlich>,
    signieren: bool,
    auto_push: bool,
    mcp_url: String,
    /// App-Sperre eingeschaltet
    sperre: bool,
    /// gerade gesperrt
    gesperrt: bool,
    erinnerungen: bool,
    /// Zustimmung zu ML Kit; fehlt, solange nicht gefragt wurde
    #[serde(skip_serializing_if = "Option::is_none")]
    mlkit: Option<bool>,
}

fn zustand_berechnen(app: &App) -> AppZustand {
    let e = app.einstellungen();
    let daten = e.daten.clone();
    let eingerichtet = app.daten_router.read().map(|r| r.is_some()).unwrap_or(false);
    let konfig = daten.as_deref().filter(|_| eingerichtet).and_then(|d| belegbar_core::Konfig::laden(d).ok());
    let status = daten.as_deref().filter(|_| eingerichtet).and_then(|d| dienste::git_status(d).ok());
    AppZustand {
        app: true,
        plattform: std::env::consts::OS,
        desktop: cfg!(desktop),
        eingerichtet,
        app_klon: daten.as_deref().is_some_and(|d| app.ist_app_klon(d)),
        daten: daten.map(|d| d.display().to_string()),
        fehler: app.fehler.lock().ok().and_then(|f| f.clone()),
        remote_url: status.as_ref().and_then(|s| s.remote_url.clone()),
        backend: status.as_ref().and_then(|s| s.backend),
        schluessel: app.schluessel(),
        signieren: konfig.as_ref().is_some_and(|k| k.git.signieren == Some(true)),
        auto_push: konfig.as_ref().is_some_and(|k| k.git.auto_push),
        mcp_url: app.mcp_url(),
        sperre: e.sperre,
        gesperrt: app.gesperrt.load(Ordering::SeqCst),
        erinnerungen: e.erinnerungen,
        mlkit: e.mlkit,
    }
}

async fn zustand(State(app): S) -> Response {
    match blockierend(move || Ok(zustand_berechnen(&app))).await {
        Ok(z) => Json(z).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize, Default)]
struct SchluesselAnfrage {
    /// vorhandenen Schlüssel ersetzen
    #[serde(default)]
    neu: bool,
}

async fn schluessel(State(app): S, a: Option<Json<SchluesselAnfrage>>) -> Response {
    let neu = a.map(|Json(a)| a.neu).unwrap_or(false);
    let r = blockierend(move || {
        if !neu && let Some(o) = app.schluessel() {
            return Ok(o);
        }
        let geraet = if cfg!(target_os = "android") { "android" } else { std::env::consts::OS };
        ssh::schluessel_erzeugen(&app.pfade.schluessel, &format!("belegbar@{geraet}"))
    })
    .await;
    match r {
        Ok(o) => Json(o).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct KlonAnfrage {
    url: String,
    #[serde(default)]
    autor_name: Option<String>,
    #[serde(default)]
    autor_email: Option<String>,
    /// Commits mit dem Deploy-Key signieren
    #[serde(default)]
    signieren: bool,
}

fn leer_zu_none(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn klonen_ausfuehren(app: &App, a: KlonAnfrage) -> Result<(), String> {
    let _sperre = app.einrichten.lock().unwrap_or_else(|e| e.into_inner());
    let url = a.url.trim().to_string();
    if url.is_empty() {
        return Err("Bitte die Adresse des Repositorys angeben (z. B. git@github.com:firma/buchhaltung.git)".into());
    }
    if app.schluessel().is_none() {
        ssh::schluessel_erzeugen(&app.pfade.schluessel, "belegbar@app")?;
    }
    std::fs::create_dir_all(&app.pfade.daten).map_err(|e| e.to_string())?;
    // nie einen vorhandenen Klon überschreiben (er könnte ungepushte Commits enthalten)
    let ziel = (1..)
        .map(|i| app.pfade.daten.join(if i == 1 { "daten".to_string() } else { format!("daten-{i}") }))
        .find(|p| !p.exists())
        .expect("freier Name");
    let mut k = GitKonfig {
        deploy_key: Some(app.pfade.schluessel.display().to_string()),
        known_hosts: Some(app.pfade.known_hosts.display().to_string()),
        ..Default::default()
    };
    let mut ergebnis = git::klonen(&url, &ziel, &k);
    if let Err(git::GitFehler::NichtInstalliert(_)) = ergebnis {
        // Desktop ohne git: eingebaute libgit2 nehmen
        k.backend = Some(Backend::Libgit2);
        ergebnis = git::klonen(&url, &ziel, &k);
    }
    if let Err(e) = ergebnis {
        let _ = std::fs::remove_dir_all(&ziel);
        return Err(format!("Klonen fehlgeschlagen: {e}"));
    }
    if !ziel.join(belegbar_core::konfig::HAUPTDATEI).is_file() {
        let leer = std::fs::read_dir(&ziel).map(|d| d.filter_map(|e| e.ok()).all(|e| e.file_name() == ".git")).unwrap_or(true);
        let _ = std::fs::remove_dir_all(&ziel);
        return Err(if leer {
            "Das Repository ist leer. Bitte das Datenverzeichnis zuerst am Rechner anlegen und pushen (siehe README, \
             „Aufbau des Datenverzeichnisses\")."
                .into()
        } else {
            format!("Im Repository fehlt {} – ist das ein Belegbar-Datenverzeichnis?", belegbar_core::konfig::HAUPTDATEI)
        });
    }
    let lokal = GitLokal {
        backend: k.backend,
        deploy_key: k.deploy_key.clone(),
        known_hosts: k.known_hosts.clone(),
        signieren: Some(a.signieren),
        auto_push: Some(true),
        autor_name: leer_zu_none(a.autor_name),
        autor_email: leer_zu_none(a.autor_email),
        ..Default::default()
    };
    lokal.speichern(&ziel)?;
    app.daten_setzen(Some(ziel))
}

async fn klonen(State(app): S, Json(a): Json<KlonAnfrage>) -> Response {
    let app2 = app.clone();
    match blockierend(move || klonen_ausfuehren(&app2, a)).await {
        Ok(()) => zustand(State(app)).await,
        Err(r) => r,
    }
}

#[derive(Deserialize, Default)]
struct OrdnerAnfrage {
    /// Pfad; fehlt er, öffnet sich der Ordnerdialog (nur Desktop)
    #[serde(default)]
    pfad: Option<String>,
}

#[cfg(desktop)]
fn ordner_dialog(app: &tauri::AppHandle) -> Option<PathBuf> {
    use tauri_plugin_dialog::DialogExt;
    app.dialog().file().set_title("Datenverzeichnis wählen (mit main.beancount)").blocking_pick_folder()?.into_path().ok()
}

#[cfg(not(desktop))]
fn ordner_dialog(_: &tauri::AppHandle) -> Option<PathBuf> {
    None
}

async fn ordner(State(app): S, handle: axum::Extension<tauri::AppHandle>, a: Option<Json<OrdnerAnfrage>>) -> Response {
    let pfad = a.and_then(|Json(a)| a.pfad).filter(|p| !p.trim().is_empty());
    let app2 = app.clone();
    let r = blockierend(move || {
        let _sperre = app2.einrichten.lock().unwrap_or_else(|e| e.into_inner());
        let p = match pfad {
            Some(p) => PathBuf::from(p.trim()),
            None if cfg!(desktop) => match ordner_dialog(&handle) {
                Some(p) => p,
                None => return Ok(false), // abgebrochen
            },
            None => return Err("Auf diesem Gerät bitte ein Repository klonen".into()),
        };
        let (root, _) = belegbar_core::konfig::daten_finden(Some(&p), None, &p)?;
        app2.daten_setzen(Some(root))?;
        Ok(true)
    })
    .await;
    match r {
        Ok(_) => zustand(State(app)).await,
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct GitAnfrage {
    #[serde(default)]
    signieren: Option<bool>,
    #[serde(default)]
    auto_push: Option<bool>,
}

/// Lokale git-Einstellungen der Arbeitskopie ändern (`<git-dir>/belegbar-lokal.toml`)
async fn git_einstellungen(State(app): S, Json(a): Json<GitAnfrage>) -> Response {
    let app2 = app.clone();
    let r = blockierend(move || {
        let d = app2.daten().ok_or("kein Datenverzeichnis eingerichtet")?;
        let mut l = GitLokal::laden(&d)?.unwrap_or_default();
        if a.signieren.is_some() {
            l.signieren = a.signieren;
        }
        if a.auto_push.is_some() {
            l.auto_push = a.auto_push;
        }
        l.speichern(&d)
    })
    .await;
    match r {
        Ok(()) => zustand(State(app)).await,
        Err(r) => r,
    }
}

#[derive(Deserialize, Default)]
struct ZuruecksetzenAnfrage {
    /// den Klon der App löschen (nur Verzeichnisse im App-Verzeichnis)
    #[serde(default)]
    loeschen: bool,
}

async fn zuruecksetzen(State(app): S, a: Option<Json<ZuruecksetzenAnfrage>>) -> Response {
    let loeschen = a.map(|Json(a)| a.loeschen).unwrap_or(false);
    let app2 = app.clone();
    let r = blockierend(move || {
        let _sperre = app2.einrichten.lock().unwrap_or_else(|e| e.into_inner());
        let alt = app2.daten();
        app2.daten_setzen(None)?;
        if loeschen && let Some(d) = alt.filter(|d| app2.ist_app_klon(d)) {
            std::fs::remove_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        Ok(())
    })
    .await;
    match r {
        Ok(()) => zustand(State(app)).await,
        Err(r) => r,
    }
}

/// Alles andere: an das eingerichtete Datenverzeichnis, sonst Oberfläche bzw. 409.
async fn weiter(State(app): S, #[allow(unused_variables)] handle: axum::Extension<tauri::AppHandle>, req: Request) -> Response {
    let router = app.daten_router.read().ok().and_then(|r| r.clone());
    if let Some(r) = router {
        // danach können sich Fristen geändert haben (verbuchte UStVA, neue belegbar.toml)
        #[cfg(target_os = "android")]
        let planen = req.method() == axum::http::Method::POST
            && (req.uri().path() == "/api/git/sync" || req.uri().path().starts_with("/api/ustva/"));
        let antwort = match r.oneshot(req).await {
            Ok(antwort) => antwort,
            Err(e) => match e {},
        };
        #[cfg(target_os = "android")]
        if planen && antwort.status().is_success() {
            nativ::erinnerungen_auffrischen(app.clone(), handle.0.clone());
        }
        return antwort;
    }
    let pfad = req.uri().path();
    if pfad.starts_with("/api/") || pfad == "/mcp" || pfad.starts_with("/belege/") {
        return fehler(StatusCode::CONFLICT, "Noch kein Datenverzeichnis eingerichtet – bitte in der App einrichten");
    }
    match &app.web {
        Web::Eingebettet(q) => belegbar_server::eingebettet_ausliefern(q.clone(), Some(app.token.clone()), req).await,
        Web::Verzeichnis(_) => fehler(StatusCode::NOT_FOUND, "nicht gefunden"),
    }
}

/// Host/Origin auf localhost (gegen DNS-Rebinding) und für `/api` und `/mcp` das Zugriffstoken.
async fn pruefen(State(app): S, req: Request, next: Next) -> Response {
    if !belegbar_server::herkunft_erlaubt(req.headers()) {
        return fehler(StatusCode::FORBIDDEN, "Zugriff nur von localhost erlaubt");
    }
    let pfad = req.uri().path();
    let geschuetzt = pfad.starts_with("/api/") || pfad == "/api" || pfad == "/mcp";
    if geschuetzt && !belegbar_server::token_erlaubt(req.headers(), Some(&app.token)) {
        return fehler(StatusCode::UNAUTHORIZED, "Zugriffstoken fehlt oder ist falsch (Authorization: Bearer …)");
    }
    // App-Sperre: auch die Vorschau der Belege und MCP; frei sind nur Zustand und Entsperren
    let frei = matches!(pfad, "/api/app/zustand" | "/api/app/entsperren");
    if app.gesperrt.load(Ordering::SeqCst) && !frei && (geschuetzt || pfad.starts_with("/belege/")) {
        return fehler(StatusCode::LOCKED, "Belegbar ist gesperrt");
    }
    next.run(req).await
}

/// Endpunkte für native Funktionen (nur Android)
#[cfg(target_os = "android")]
fn native_routen(r: Router<Arc<App>>) -> Router<Arc<App>> {
    r.route("/api/app/scannen", post(nativ::scannen))
        .route("/api/app/bilder", post(nativ::bilder))
        .route("/api/app/geteilt", post(nativ::geteilt))
        .route("/api/app/pdf", post(nativ::pdf))
        .route("/api/app/entsperren", post(nativ::entsperren))
        .route("/api/app/sperren", post(nativ::sperren))
        .route("/api/app/geraet", post(nativ::geraet))
}

#[cfg(not(target_os = "android"))]
fn native_routen(r: Router<Arc<App>>) -> Router<Arc<App>> {
    r
}

fn router(app: Arc<App>, handle: tauri::AppHandle) -> Router {
    let r = Router::new()
        .route("/api/app/zustand", get(zustand))
        .route("/api/app/schluessel", post(schluessel))
        .route("/api/app/klonen", post(klonen))
        .route("/api/app/ordner", post(ordner))
        .route("/api/app/git", post(git_einstellungen))
        .route("/api/app/zuruecksetzen", post(zuruecksetzen));
    native_routen(r)
        .fallback(weiter)
        .layer(axum::Extension(handle))
        .layer(middleware::from_fn_with_state(app.clone(), pruefen))
        .with_state(app)
}

// ---------------------------------------------------------------- Start

fn starten(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let pfad = app.path();
    let config = pfad.app_config_dir()?;
    let daten = pfad.app_data_dir()?;
    let cache = pfad.app_cache_dir().unwrap_or_else(|_| daten.join("tmp"));
    // Android: /data/local/tmp ist für Apps nicht beschreibbar – Uploads im App-Cache ablegen
    std::fs::create_dir_all(&cache)?;
    let _ = tempfile::env::override_temp_dir(&cache);

    let pfade = Pfade {
        einstellungen: config.join("einstellungen.json"),
        daten: daten.clone(),
        schluessel: daten.join("schluessel").join("id_ed25519"),
        known_hosts: daten.join("schluessel").join("known_hosts"),
    };
    let mut einstellungen: Einstellungen =
        std::fs::read(&pfade.einstellungen).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Zugriffstoken: einmal erzeugen und behalten
    let token = match einstellungen.token.clone().filter(|t| belegbar_server::token_pruefen_format(t).is_ok()) {
        Some(t) => t,
        None => {
            let t = belegbar_server::token_erzeugen();
            einstellungen.token = Some(t.clone());
            t
        }
    };

    // Oberfläche aus den eingebetteten Tauri-Assets
    let assets = handle.clone();
    let web = Web::Eingebettet(Arc::new(move |p: &str| -> Option<WebDatei> {
        let a = assets.asset_resolver().get(format!("/{p}"))?;
        Some((a.bytes().to_vec(), a.mime_type().to_string()))
    }));

    let wunsch = if cfg!(desktop) { einstellungen.port.unwrap_or(DESKTOP_PORT) } else { 0 };
    let listener = std::net::TcpListener::bind(("127.0.0.1", wunsch)).or_else(|_| std::net::TcpListener::bind(("127.0.0.1", 0)))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();

    let zustand = Arc::new(App {
        pfade,
        daten_router: RwLock::new(None),
        web,
        port,
        token,
        fehler: Mutex::new(None),
        einrichten: Mutex::new(()),
        schreiben: Arc::default(),
        // gesperrt starten; auf dem Desktop gibt es keine Sperre
        gesperrt: AtomicBool::new(einstellungen.sperre && cfg!(target_os = "android")),
        einstellungen: Mutex::new(einstellungen.clone()),
    });
    let _ = zustand.einstellungen_speichern(&einstellungen);
    let _ = zustand.daten_oeffnen(einstellungen.daten.as_deref());

    #[cfg(target_os = "android")]
    {
        if einstellungen.sperre {
            nativ::sichtschutz_starten(&handle);
        }
        nativ::erinnerungen_auffrischen(zustand.clone(), handle.clone());
    }
    let r = router(zustand, handle.clone());
    tauri::async_runtime::spawn(async move {
        match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => {
                if let Err(e) = axum::serve(l, r).await {
                    eprintln!("Belegbar: Server beendet: {e}");
                }
            }
            Err(e) => eprintln!("Belegbar: Server nicht gestartet: {e}"),
        }
    });

    let url: tauri::Url = format!("http://127.0.0.1:{port}/").parse()?;
    let fenster = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url));
    #[cfg(desktop)]
    let fenster = fenster.title("Belegbar").inner_size(1200.0, 820.0).min_inner_size(360.0, 560.0)
        // sonst fängt Tauri abgelegte Dateien ab, und Belege lassen sich nicht ins Fenster ziehen
        .disable_drag_drop_handler();
    fenster.build()?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    git::zeitlimits_setzen();
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_dialog::init());
    #[cfg(target_os = "android")]
    let builder = builder.plugin(tauri_plugin_biometric::init()).plugin(tauri_plugin_notification::init()).plugin(nativ::plugin());
    builder
        .setup(|app| starten(app))
        .run(tauri::generate_context!())
        .expect("Belegbar konnte nicht gestartet werden");
}
