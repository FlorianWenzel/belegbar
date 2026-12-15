//! Native Funktionen der Android-App: Belege scannen, Bilder wählen, Geteiltes annehmen (mit
//! Texterkennung auf dem Gerät), PDF-Vorschau, App-Sperre und Erinnerungen an Fristen.
//!
//! Die Oberfläche ruft wie überall HTTP-Endpunkte auf (`/api/app/*`); der Server spricht von hier aus mit
//! den Kotlin-Plugins. Das WebView selbst bekommt keinen Zugriff auf Tauri-Befehle.

use crate::{App, S, blockierend, zustand};
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use belegbar_core::belege::{Herkunft, pfad_sicher};
use belegbar_core::fristen;
use belegbar_server::belege::{Angaben, Datei, Hinzugefuegt, hinzufuegen};
use belegbar_server::dienste::{self, Versioniert};
use chrono::{Local, TimeZone, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::plugin::mobile::PluginInvokeError;
use tauri::plugin::{PermissionState, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_biometric::{AuthOptions, BiometricExt};
use tauri_plugin_notification::{NotificationExt, Schedule};

type H = axum::Extension<AppHandle>;

struct Nativ(PluginHandle<Wry>);

pub fn plugin() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("nativ")
        .setup(|app, api| {
            app.manage(Nativ(api.register_android_plugin("dev.belegbar.app", "NativPlugin")?));
            Ok(())
        })
        .build()
}

/// Ruft einen Befehl des Kotlin-Plugins auf (blockierend). `Ok(None)`: vom Nutzer abgebrochen.
fn rufen<T: DeserializeOwned>(h: &AppHandle, befehl: &str, args: Value) -> Result<Option<T>, String> {
    match h.state::<Nativ>().0.run_mobile_plugin(befehl, args) {
        Ok(t) => Ok(Some(t)),
        Err(PluginInvokeError::InvokeRejected(e)) if e.code.as_deref() == Some("ABGEBROCHEN") => Ok(None),
        Err(PluginInvokeError::InvokeRejected(e)) => Err(e.message.unwrap_or_else(|| "unbekannter Fehler".into())),
        Err(e) => Err(e.to_string()),
    }
}

// ---------------------------------------------------------------- Belege

/// Vom Plugin abgelegte Datei (im App-Verzeichnis, in einem eigenen Ordner)
#[derive(Deserialize)]
struct NativDatei {
    pfad: PathBuf,
    name: String,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct NativDateien {
    dateien: Vec<NativDatei>,
    /// nicht übernommene geteilte Dateien (Meldungen)
    #[serde(default)]
    fehler: Vec<String>,
}

impl NativDatei {
    fn lesen(&self) -> Result<Datei, String> {
        let daten = std::fs::read(&self.pfad).map_err(|e| format!("{}: {e}", self.name))?;
        Ok(Datei { name: self.name.clone(), daten, text: self.text.clone() })
    }

    fn loeschen(&self) {
        if let Some(ordner) = self.pfad.parent() {
            let _ = std::fs::remove_dir_all(ordner);
        }
    }
}

fn nichts() -> Hinzugefuegt {
    Hinzugefuegt { belege: vec![], doppelt: vec![], hinweise: vec![], versioniert: Versioniert { commit: None, push_fehler: None } }
}

/// Startet Scanner bzw. Bildauswahl und legt das Ergebnis in den Eingang. Schlägt das Ablegen fehl,
/// bleiben die Dateien als „Geteiltes" erhalten und kommen beim nächsten Öffnen an die Reihe.
fn erfassen(app: &App, h: &AppHandle, befehl: &str, quelle: Herkunft) -> Result<Hinzugefuegt, String> {
    let daten = app.daten().ok_or("kein Datenverzeichnis eingerichtet")?;
    let Some(NativDateien { dateien, .. }) = rufen(h, befehl, json!({ "mlkit": app.mlkit() }))? else { return Ok(nichts()) };
    let gelesen = dateien.iter().map(NativDatei::lesen).collect::<Result<Vec<_>, _>>()?;
    let ergebnis = {
        let _sperre = app.sperre();
        hinzufuegen(&daten, &gelesen, Angaben::default(), Some(quelle), true)
    };
    match ergebnis {
        Ok(e) => {
            dateien.iter().for_each(NativDatei::loeschen);
            Ok(e)
        }
        Err(e) => {
            let ziel = h.path().app_data_dir().map(|d| d.join("files").join("geteilt"));
            let gerettet = ziel.is_ok_and(|z| {
                let _ = std::fs::create_dir_all(&z);
                dateien.iter().all(|d| {
                    d.pfad.parent().is_some_and(|o| o.file_name().is_some_and(|n| std::fs::rename(o, z.join(n)).is_ok()))
                })
            });
            Err(if gerettet { format!("{} – der Beleg ist gesichert und wird beim nächsten Öffnen der App erneut abgelegt", e.meldung) } else { e.meldung })
        }
    }
}

pub async fn scannen(State(app): S, h: H) -> Response {
    antwort(blockierend(move || erfassen(&app, &h, "scannen", Herkunft::Scan)).await)
}

pub async fn bilder(State(app): S, h: H) -> Response {
    antwort(blockierend(move || erfassen(&app, &h, "bilder", Herkunft::Upload)).await)
}

/// Nimmt an die App geteilte Dateien in den Eingang auf (je Datei ein Commit – eine unbrauchbare soll die
/// anderen nicht aufhalten). Unbrauchbare Dateien werden gemeldet und verworfen; bei anderen Fehlern
/// (z. B. git) bleiben sie für den nächsten Versuch liegen.
pub async fn geteilt(State(app): S, h: H) -> Response {
    let r = blockierend(move || {
        let Some(daten) = app.daten() else { return Ok(nichts()) };
        let Some(NativDateien { dateien, fehler }) = rufen(&h, "geteilt", json!({ "mlkit": app.mlkit() }))? else { return Ok(nichts()) };
        let mut e = nichts();
        e.hinweise = fehler;
        for d in dateien {
            let r = {
                let _sperre = app.sperre();
                hinzufuegen(&daten, &[d.lesen()?], Angaben::default(), Some(Herkunft::EmailShare), true)
            };
            match r {
                Ok(n) => {
                    d.loeschen();
                    e.belege.extend(n.belege);
                    e.doppelt.extend(n.doppelt);
                    e.hinweise.extend(n.hinweise);
                    e.versioniert = n.versioniert;
                }
                Err(f) => {
                    if f.status == 400 {
                        d.loeschen();
                    }
                    e.hinweise.push(f.meldung);
                }
            }
        }
        Ok(e)
    })
    .await;
    antwort(r)
}

#[derive(Deserialize)]
pub struct PdfAnfrage {
    datei: String,
}

/// Seiten eines Belegs als Bilder (das WebView von Android zeigt keine PDFs).
pub async fn pdf(State(app): S, h: H, Json(a): Json<PdfAnfrage>) -> Response {
    let r = blockierend(move || {
        let daten = app.daten().ok_or("kein Datenverzeichnis eingerichtet")?;
        if !pfad_sicher(&a.datei) {
            return Err(format!("ungültiger Pfad: {}", a.datei));
        }
        rufen::<Value>(&h, "pdfSeiten", json!({ "pfad": daten.join(&a.datei) }))
    })
    .await;
    antwort(r)
}

fn antwort<T: Serialize>(r: Result<T, Response>) -> Response {
    match r {
        Ok(t) => Json(t).into_response(),
        Err(r) => r,
    }
}

// ---------------------------------------------------------------- App-Sperre

fn authentifizieren(h: &AppHandle, grund: &str) -> Result<(), String> {
    let o = AuthOptions {
        allow_device_credential: true,
        title: Some("Belegbar".into()),
        confirmation_required: Some(false),
        ..Default::default()
    };
    h.biometric().authenticate(grund.into(), o).map_err(|e| format!("Nicht entsperrt: {e}"))
}

/// Entsperrt die App mit Fingerabdruck, Gesicht oder Gerätesperre.
pub async fn entsperren(State(app): S, h: H) -> Response {
    let a = app.clone();
    let r = blockierend(move || {
        authentifizieren(&h, "Buchhaltung entsperren")?;
        a.gesperrt.store(false, Ordering::SeqCst);
        Ok(())
    })
    .await;
    match r {
        Ok(()) => zustand(State(app)).await,
        Err(r) => r,
    }
}

/// Sperrt wieder (die Oberfläche ruft das nach längerer Zeit im Hintergrund auf).
pub async fn sperren(State(app): S) -> Response {
    if app.einstellungen().sperre {
        app.gesperrt.store(true, Ordering::SeqCst);
    }
    zustand(State(app)).await
}

/// Blendet bei eingeschalteter Sperre das Vorschaubild in der App-Übersicht aus.
pub fn sichtschutz(h: &AppHandle, an: bool) {
    if let Err(e) = rufen::<Value>(h, "sichtschutz", json!({ "an": an })) {
        eprintln!("Belegbar: Sichtschutz: {e}");
    }
}

/// Wie [`sichtschutz`] beim Start (in einem eigenen Thread: der Hauptthread darf nicht auf das Plugin warten).
pub fn sichtschutz_starten(h: &AppHandle) {
    let h = h.clone();
    std::thread::spawn(move || sichtschutz(&h, true));
}

#[derive(Deserialize)]
pub struct GeraetAnfrage {
    #[serde(default)]
    sperre: Option<bool>,
    #[serde(default)]
    erinnerungen: Option<bool>,
    /// Zustimmung zu Googles ML Kit (Scanner und Texterkennung)
    #[serde(default)]
    mlkit: Option<bool>,
}

/// Einstellungen dieses Geräts. Die Sperre lässt sich nur nach erfolgreicher Anmeldung ein- oder
/// ausschalten – so sperrt sich niemand aus, dessen Gerät keine Bildschirmsperre hat.
pub async fn geraet(State(app): S, h: H, Json(a): Json<GeraetAnfrage>) -> Response {
    let app2 = app.clone();
    let r = blockierend(move || {
        if let Some(an) = a.sperre {
            authentifizieren(&h, if an { "App-Sperre einschalten" } else { "App-Sperre ausschalten" })?;
            app2.einstellungen_aendern(|e| e.sperre = an)?;
            sichtschutz(&h, an);
        }
        if let Some(an) = a.mlkit {
            app2.einstellungen_aendern(|e| e.mlkit = Some(an))?;
        }
        if let Some(an) = a.erinnerungen {
            if an && !matches!(h.notification().request_permission(), Ok(PermissionState::Granted)) {
                return Err("Benachrichtigungen sind für Belegbar nicht erlaubt – bitte in den Android-Einstellungen freigeben".into());
            }
            app2.einstellungen_aendern(|e| e.erinnerungen = an)?;
            erinnerungen_planen(&app2, &h)?;
        }
        Ok(())
    })
    .await;
    match r {
        Ok(()) => zustand(State(app)).await,
        Err(r) => r,
    }
}

// ---------------------------------------------------------------- Erinnerungen

/// Plant alle Erinnerungen neu (verbuchte UStVA und gelöschte Termine fallen so weg).
pub fn erinnerungen_planen(app: &App, h: &AppHandle) -> Result<(), String> {
    let n = h.notification();
    // nicht cancel_all(): das stürzt im Plugin (2.8.1) auf Android mit einer NullPointerException ab
    n.cancel((1..=fristen::MAX_ERINNERUNGEN as i32).collect()).map_err(|e| e.to_string())?;
    let Some(daten) = app.daten().filter(|_| app.einstellungen().erinnerungen) else { return Ok(()) };
    let k = dienste::konfig(&daten).map_err(|e| e.meldung)?;
    let jetzt = Local::now().naive_local();
    let liste = fristen::erinnerungen(&fristen::fristen(&k, &dienste::laden(&daten), jetzt.date()), jetzt);
    for (i, fristen::Erinnerung { wann, titel, text }) in liste.into_iter().enumerate() {
        let Some(zeit) = Local.from_local_datetime(&wann).earliest() else { continue };
        let date = time::OffsetDateTime::from_unix_timestamp(zeit.with_timezone(&Utc).timestamp()).map_err(|e| e.to_string())?;
        n.builder()
            .id(i as i32 + 1)
            .title(titel)
            .body(text)
            .auto_cancel()
            .schedule(Schedule::At { date, repeating: false, allow_while_idle: true })
            .show()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Plant im Hintergrund neu (Start der App, nach Abgleich oder UStVA-Buchung).
pub fn erinnerungen_auffrischen(app: std::sync::Arc<App>, h: AppHandle) {
    if app.einstellungen().erinnerungen {
        std::thread::spawn(move || {
            if let Err(e) = erinnerungen_planen(&app, &h) {
                eprintln!("Belegbar: Erinnerungen: {e}");
            }
        });
    }
}
