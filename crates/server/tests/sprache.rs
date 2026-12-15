//! Sprache der REST-Antworten: je Anfrage über den Kopf `X-Belegbar-Sprache`, ohne Kopf deutsch. Bücher, Commits und
//! MCP bleiben immer deutsch.

mod gemeinsam;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use gemeinsam::{Umgebung, git, head};
use serde_json::{Value, json};
use std::path::Path;
use tower::ServiceExt;

const KOPF: &str = "X-Belegbar-Sprache";

fn app(daten: &Path) -> Router {
    belegbar_server::router(daten.to_path_buf(), daten.join("web-dist"))
}

async fn senden(app: &Router, mut req: Request<Body>, sprache: Option<&str>) -> (StatusCode, Value) {
    if let Some(s) = sprache {
        req.headers_mut().insert(KOPF, s.parse().unwrap());
    }
    let r = app.clone().oneshot(req).await.unwrap();
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn get(app: &Router, uri: &str, sprache: Option<&str>) -> (StatusCode, Value) {
    senden(app, Request::get(uri).body(Body::empty()).unwrap(), sprache).await
}

async fn post(app: &Router, uri: &str, body: Value, sprache: Option<&str>) -> (StatusCode, Value) {
    let r = Request::post(uri).header("content-type", "application/json").header("accept", "application/json");
    senden(app, r.body(Body::from(body.to_string())).unwrap(), sprache).await
}

async fn hochladen(app: &Router, uri: &str, feld: &str, name: &str, daten: &[u8], mehr: &[(&str, &str)], sprache: Option<&str>) -> (StatusCode, Value) {
    let mut b = format!("--X\r\ncontent-disposition: form-data; name=\"{feld}\"; filename=\"{name}\"\r\n\r\n").into_bytes();
    b.extend_from_slice(daten);
    for (n, w) in mehr {
        b.extend_from_slice(format!("\r\n--X\r\ncontent-disposition: form-data; name=\"{n}\"\r\n\r\n{w}").as_bytes());
    }
    b.extend_from_slice(b"\r\n--X--\r\n");
    let r = Request::post(uri).header("content-type", "multipart/form-data; boundary=X");
    senden(app, r.body(Body::from(b)).unwrap(), sprache).await
}

fn fehler(v: &Value) -> &str {
    v["fehler"].as_str().unwrap_or_else(|| panic!("{v}"))
}

/// Verräterische deutsche Wörter oder Zeichen
fn deutsch(t: &str) -> bool {
    let woerter = ["nicht", "der", "die", "das", "und", "ist", "kein", "keine", "bitte", "Buchung", "Beleg", "Konto", "Fehler", "fehlt", "schon", "mit", "von"];
    t.contains(['ä', 'ö', 'ü', 'ß', 'Ä', 'Ö', 'Ü', '„'])
        || t.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| woerter.contains(&w))
}

#[tokio::test]
async fn ohne_kopf_deutsch_mit_kopf_je_anfrage() {
    let u = Umgebung::neu("");
    let app = app(&u.daten);
    let uri = "/api/ustva/2026/5";
    let de = "Quartal muss 1–4 sein";
    for s in [None, Some("de"), Some("fr"), Some("")] {
        assert_eq!(get(&app, uri, s).await, (StatusCode::BAD_REQUEST, json!({ "fehler": de })), "{s:?}");
    }
    assert_eq!(get(&app, uri, Some("en")).await, (StatusCode::BAD_REQUEST, json!({ "fehler": "the quarter must be 1–4" })));
    // die Systemsprache des Browsers zählt nicht
    let r = Request::get(uri).header("accept-language", "en-US,en").body(Body::empty()).unwrap();
    assert_eq!(senden(&app, r, None).await.1["fehler"], de);
    // gleichzeitig in beiden Sprachen
    let viele = (0..60).map(|i| {
        let app = app.clone();
        tokio::spawn(async move {
            let s = ["de", "en"][i % 2];
            (s, get(&app, uri, Some(s)).await.1["fehler"].as_str().unwrap().to_string())
        })
    });
    for h in viele.collect::<Vec<_>>() {
        let (s, f) = h.await.unwrap();
        assert_eq!(f == de, s == "de", "{s}: {f}");
    }
}

#[tokio::test]
async fn meldungen_in_beiden_sprachen() {
    let u = Umgebung::neu("\n[fristen]\ntermine = [{ datum = 2099-01-01, titel = \"Jahresabschluss für Müller\" }]\n");
    let app = app(&u.daten);
    let mut faelle: Vec<String> = Vec::new();
    // (Status, deutscher Anfang wie bisher, englischer Text)
    macro_rules! fall {
        ($status:ident, $de:literal, $en:literal, $s:ident => $anfrage:expr) => {{
            let $s = None;
            let (a, d) = $anfrage;
            let $s = Some("en");
            let (b, e) = $anfrage;
            assert_eq!((a, b), (StatusCode::$status, StatusCode::$status), "{d} {e}");
            assert!(fehler(&d).contains($de), "{d}");
            assert!(fehler(&e).contains($en), "{e}");
            faelle.push(fehler(&e).into());
        }};
    }
    fall!(BAD_REQUEST, "kaputt.pdf: ", "kaputt.pdf: ", s => hochladen(&app, "/api/import", "pdf", "kaputt.pdf", b"%PDF-1.4 kaputt", &[], s).await);
    let leer = gemeinsam::text_pdf("Hallo");
    fall!(BAD_REQUEST, "rechnung.pdf: Zeitraum nicht gefunden", "rechnung.pdf: no statement period found", s => hochladen(&app, "/api/import", "pdf", "rechnung.pdf", &leer, &[], s).await);
    fall!(BAD_REQUEST, "boese.exe: kein PDF, JPG", "boese.exe: not a PDF, JPG", s => hochladen(&app, "/api/belege", "datei", "boese.exe", b"MZ", &[], s).await);
    fall!(BAD_REQUEST, "x.xml: keine E-Rechnung", "x.xml: not an e-invoice", s => hochladen(&app, "/api/belege", "datei", "x.xml", b"<a/>", &[], s).await);
    fall!(BAD_REQUEST, "betrag: höchstens zwei", "betrag: no more than two", s => hochladen(&app, "/api/belege", "datei", "a.pdf", b"%PDF-", &[("betrag", "1.234")], s).await);
    fall!(NOT_FOUND, "kein Beleg im Eingang", "no receipt in the inbox", s => post(&app, "/api/belege/zuordnen", json!({ "datei": "belege/eingang/x.pdf", "buchung": "x" }), s).await);
    fall!(NOT_FOUND, "keine Buchung mit dem Schlüssel", "no transaction with the key", s => get(&app, "/api/buchungen/klaeren?buchung=x", s).await);
    fall!(BAD_REQUEST, "`buchung` fehlt", "`buchung` is missing", s => post(&app, "/api/buchungen/klaeren", json!({}), s).await);
    fall!(BAD_REQUEST, "Datum ungültig", "invalid date", s => get(&app, "/api/salden?datum=morgen", s).await);
    fall!(NOT_FOUND, "unbekannter API-Pfad", "unknown API path", s => get(&app, "/api/gibtsnicht", s).await);

    // Datei mit nicht committeten Änderungen
    let ustva = u.daten.join("journal/2026/ustva.beancount");
    let vorher = std::fs::read(&ustva).ok();
    std::fs::write(&ustva, "; von Hand\n").unwrap();
    fall!(CONFLICT, "nicht committete Änderungen an journal/2026/ustva.beancount", "uncommitted changes in journal/2026/ustva.beancount", s => post(&app, "/api/ustva/2026/1/buchen", json!({}), s).await);
    match vorher {
        Some(v) => std::fs::write(&ustva, v).unwrap(),
        None => std::fs::remove_file(&ustva).unwrap(),
    }
    // Quartal schon verbucht
    assert_eq!(post(&app, "/api/ustva/2026/1/buchen", json!({}), Some("en")).await.0, StatusCode::OK);
    fall!(CONFLICT, "ist schon verbucht (kein Nachtrag offen)", "is already posted (no late changes)", s => post(&app, "/api/ustva/2026/1/buchen", json!({}), s).await);
    // verschachtelt: git-Fehler im Dienst
    git(&u.daten, &["checkout", "--quiet", "--detach"]);
    fall!(CONFLICT, "kein Branch ausgecheckt", "no branch is checked out", s => post(&app, "/api/git/sync", json!({}), s).await);
    let (_, g) = get(&app, "/api/git", Some("en")).await;
    assert!(g["warnung"].as_str().unwrap().ends_with("Belegbar refuses to write or sync"), "{g}");
    git(&u.daten, &["checkout", "--quiet", "main"]);
    // kaputte Konfiguration, auch aus eigenem Deserialize
    let toml = u.daten.join("belegbar.toml");
    let gut = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, gut.replace("2099-01-01", "\"1.1.2099\"")).unwrap();
    fall!(INTERNAL_SERVER_ERROR, "ungültiges Datum: 1.1.2099", "invalid date: 1.1.2099", s => get(&app, "/api/status", s).await);
    std::fs::write(&toml, gut).unwrap();

    for e in &faelle {
        // ohne Pfade und Daten des Nutzers
        assert!(!deutsch(&e.replace(u.daten.to_str().unwrap(), "").replace("Jahresabschluss für Müller", "")), "{e}");
    }

    // Journalfehler, Warnungen und Fristen
    std::fs::write(u.daten.join("journal/2026/manuell.beancount"), "2026-05-01 * \"X\" \"Y\"\n  Expenses:Software  1.00 EUR\n  Assets:Bank:Giro  -2.00 EUR\n").unwrap();
    let (_, d) = get(&app, "/api/status", None).await;
    let (_, e) = get(&app, "/api/status", Some("en")).await;
    assert_eq!(d["fehler"][0]["meldung"], "Soll ≠ Haben: Buchung ergibt -1.00 EUR statt 0");
    assert_eq!(e["fehler"][0]["meldung"], "debit ≠ credit: the transaction adds up to -1.00 EUR instead of 0");
    let titel = |v: &Value| v["fristen"].as_array().unwrap().iter().map(|f| f["titel"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(titel(&d)[0].starts_with("UStVA Q") && titel(&e)[0].starts_with("VAT return (UStVA) Q"), "{:?}", titel(&e));
    // eigene Termine sind Daten des Nutzers; alles außer den Meldungen ist gleich
    assert!(titel(&e).contains(&"Jahresabschluss für Müller".to_string()));
    for feld in ["firma", "konten", "buchungen", "offen", "ohne_beleg"] {
        assert_eq!(d[feld], e[feld]);
    }
}

/// Dieselben Schreibvorgänge mit deutscher und englischer Oberfläche ergeben dieselben Bücher und Commits.
#[tokio::test]
async fn buecher_und_commits_bleiben_deutsch() {
    let mut ergebnis = Vec::new();
    for s in [None, Some("en")] {
        let u = Umgebung::neu("");
        let app = app(&u.daten);
        let offen = get(&app, "/api/status", s).await.1["offen"][0]["buchung"].as_str().unwrap().to_string();
        let (st, v) = post(&app, "/api/buchungen/klaeren", json!({ "buchung": offen, "neues_konto": { "name": "Bürobedarf" }, "ust_satz": "0", "immer": true }), s).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        let (st, v) = post(&app, "/api/ustva/2026/1/buchen", json!({}), s).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["commit"]["nachricht"], "UStVA Q1/2026 verbucht (Kz 66: 3,80 €)");
        let (st, v) = post(&app, "/api/buchungen/klaeren", json!({ "buchung": offen, "zuruecksetzen": true }), s).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["buchungen"][0]["posten"][0]["name"], if s.is_some() { "Unexplained" } else { "Ungeklärt" });
        ergebnis.push((git(&u.daten, &["log", "--format=%B"]), git(&u.daten, &["rev-parse", "HEAD^{tree}"])));
        assert_ne!(head(&u.daten), "");
    }
    assert_eq!(ergebnis[0], ergebnis[1]);
    assert!(ergebnis[0].0.contains("Buchung wieder ungeklärt"), "{}", ergebnis[0].0);
}

#[tokio::test]
async fn mcp_bleibt_deutsch() {
    let u = Umgebung::neu("");
    let app = app(&u.daten);
    let fehler = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "ustva", "arguments": { "jahr": 2026, "quartal": 7 } } });
    let liste = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    for (a, text) in [(fehler, "Quartal muss 1–4 sein"), (liste, "Umsatzsteuer-Voranmeldung")] {
        let (_, d) = post(&app, "/mcp", a.clone(), None).await;
        assert_eq!(post(&app, "/mcp", a, Some("en")).await.1, d);
        assert!(d.to_string().contains(text), "{d}");
    }
}
