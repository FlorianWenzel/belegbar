//! Sprache der REST-Antworten. Die Oberfläche nennt sie je Anfrage im Kopf `X-Belegbar-Sprache` (`de` oder `en`);
//! ohne Kopf (oder mit einem unbekannten Wert) bleibt alles deutsch. `Accept-Language` zählt bewusst nicht: Browser
//! und HTTP-Clients senden ihn ungefragt nach der Systemsprache.
//!
//! Die Dienste liefern [`Text`]e mit beiden Sprachen und wissen nichts von der Anfrage. Erst beim Schreiben der
//! Antwort ([`antwort`], [`fehler`]) wird die Sprache gewählt. Journal, Commits und MCP sehen sie nie.

use axum::Json;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use belegbar_core::sprache::in_sprache;
use belegbar_core::{Sprache, Text};
use serde::Serialize;

pub const KOPF: &str = "x-belegbar-sprache";

tokio::task_local! {
    static ANFRAGE: Sprache;
}

/// Sprache laut Kopf der Anfrage; `None` ohne (gültige) Angabe
pub fn aus_kopf(h: &HeaderMap) -> Option<Sprache> {
    h.get(KOPF).and_then(|v| v.to_str().ok()).and_then(Sprache::aus_kuerzel)
}

/// Bearbeitet eine Anfrage so, dass [`antwort`] und [`fehler`] darin in `s` antworten.
pub async fn bearbeiten(s: Sprache, req: Request, next: Next) -> Response {
    ANFRAGE.scope(s, next.run(req)).await
}

/// Middleware: Sprache aus dem Kopf, sonst Deutsch; MCP bleibt deutsch
pub async fn anfrage(req: Request, next: Next) -> Response {
    let s = if req.uri().path() == "/mcp" { Sprache::De } else { aus_kopf(req.headers()).unwrap_or_default() };
    bearbeiten(s, req, next).await
}

/// Sprache der laufenden Anfrage (Deutsch außerhalb einer Anfrage)
pub fn aktuelle() -> Sprache {
    ANFRAGE.try_with(|s| *s).unwrap_or_default()
}

/// JSON-Antwort in der Sprache der laufenden Anfrage
pub fn antwort<T: Serialize>(wert: T) -> Response {
    in_sprache(aktuelle(), || Json(wert).into_response())
}

/// `{"fehler": …}` in der Sprache der laufenden Anfrage
pub fn fehler(status: StatusCode, meldung: Text) -> Response {
    #[derive(Serialize)]
    struct Fehler {
        fehler: Text,
    }
    (status, antwort(Fehler { fehler: meldung })).into_response()
}
