//! Tests gegen eine temporäre Kopie der Testdaten (`testdaten/`, erfundene Beispiel GmbH).

use super::*;
use axum::body::Body;
use axum::http::Request;
use serde_json::json;
use std::path::Path;
use tower::ServiceExt;

fn kopieren(von: &Path, nach: &Path) {
    std::fs::create_dir_all(nach).unwrap();
    for e in std::fs::read_dir(von).unwrap() {
        let e = e.unwrap();
        let ziel = nach.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            kopieren(&e.path(), &ziel);
        } else {
            std::fs::copy(e.path(), ziel).unwrap();
        }
    }
}

/// Temporäre Kopie von `testdaten/` (belegbar.toml, main.beancount, konten.beancount, journal/, belege/).
fn projekt() -> tempfile::TempDir {
    let quelle = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdaten");
    let tmp = tempfile::tempdir().unwrap();
    kopieren(&quelle, tmp.path());
    tmp
}

/// Router mit Datenverzeichnis `p` und einer (noch leeren) Web-Oberfläche in `p/web-dist`.
fn app(p: &tempfile::TempDir) -> Router {
    router(p.path().to_path_buf(), p.path().join("web-dist"))
}

async fn anfrage(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let r = app.clone().oneshot(req).await.unwrap();
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
    let wert = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() };
    (status, wert)
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    anfrage(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

async fn mcp(app: &Router, body: Value) -> (StatusCode, Value) {
    let req = Request::post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(Body::from(body.to_string()))
        .unwrap();
    anfrage(app, req).await
}

#[tokio::test]
async fn api_status() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = get_json(&app, "/api/status").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["buchungen"], 6);
    assert_eq!(v["saldenpruefungen"], 3);
    assert_eq!(v["fehler"], json!([]));
    assert_eq!(v["offen"], json!([{
        "buchung": "2026-02-10/-3.00/1983942d", "datum": "2026-02-10", "payee": "Muster Handel KG",
        "text": "Muster Handel KG Bestellung 4711", "betrag": "-3.00", "bestaetigbar": false, "klaerbar": true
    }]));
    assert_eq!(v["firma"]["name"], "Beispiel GmbH");
    assert_eq!(v["firma"]["kurzname"], "Beispiel");
    assert_eq!(v["konten"]["bank"], "Assets:Bank:Giro");
    assert_eq!(v["konten"]["ungeklaert"], "Expenses:Ungeklaert");
}

#[tokio::test]
async fn api_konfig_und_fehlerhafte_konfig() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = get_json(&app, "/api/konfig").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["firma"]["finanzamt"], "Finanzamt Musterstadt");
    assert_eq!(v["konten"]["vorsteuer_19"], "Assets:Vorsteuer:Satz19");
    assert_eq!(v["regeln"], 3);
    std::fs::write(p.path().join("belegbar.toml"), "[firma\n").unwrap();
    let (s, v) = get_json(&app, "/api/status").await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(v["fehler"].as_str().unwrap().contains("belegbar.toml"));
}

#[tokio::test]
async fn api_status_meldet_fehler_mit_relativem_pfad() {
    let p = projekt();
    std::fs::write(
        p.path().join("journal/2026/manuell.beancount"),
        "2026-05-01 * \"X\" \"kaputt\"\n  Expenses:Software  1.00 EUR\n  Assets:Bank:Giro  -2.00 EUR\n",
    )
    .unwrap();
    let app = app(&p);
    let (_, v) = get_json(&app, "/api/status").await;
    let f = &v["fehler"][0];
    assert_eq!(f["datei"], "journal/2026/manuell.beancount");
    assert_eq!(f["zeile"], 1);
    assert!(f["meldung"].as_str().unwrap().contains("Soll"));
    // UStVA-Buchung bei fehlerhaftem Journal → 409
    let (s, v) = anfrage(&app, Request::post("/api/ustva/2026/1/buchen").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["fehler"].is_string());
}

#[tokio::test]
async fn api_salden() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = get_json(&app, "/api/salden?datum=2026-03-01").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["datum"], "2026-03-01");
    assert_eq!(v["summe"], "0.00");
    let bank = v["konten"].as_array().unwrap().iter().find(|k| k["konto"] == "Assets:Bank:Giro").unwrap();
    assert_eq!(bank["saldo"], "968.20");
    assert_eq!(bank["skr04"], "1800");
    assert_eq!(bank["name"], "Girokonto Beispielbank");
    let kapital = v["konten"].as_array().unwrap().iter().find(|k| k["konto"] == "Equity:GezeichnetesKapital").unwrap();
    assert_eq!(kapital["saldo"], "-1000.00");
    assert!(v["konten"].as_array().unwrap().iter().all(|k| k["saldo"] != "0.00"));

    let (s, v) = get_json(&app, "/api/salden?datum=morgen").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["fehler"].is_string());

    let (s, v) = get_json(&app, "/api/salden").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["datum"], dienste::morgen().to_string());
}

#[tokio::test]
async fn api_buchungen_und_ustva() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = get_json(&app, "/api/buchungen?jahr=2026").await;
    assert_eq!(s, StatusCode::OK);
    let b = v.as_array().unwrap();
    assert_eq!(b.len(), 6);
    assert!(b.windows(2).all(|w| w[0]["datum"].as_str() <= w[1]["datum"].as_str()));
    let mit_beleg = b.iter().find(|b| !b["beleg_url"].is_null()).unwrap();
    assert!(mit_beleg["beleg_url"].as_str().unwrap().starts_with("/belege/bank/2026/"));
    assert!(matches!(mit_beleg["flag"].as_str(), Some("ok" | "pruefen")));
    assert!(mit_beleg["postings"][0]["betrag"].as_str().unwrap().contains('.'));
    let (_, v) = get_json(&app, "/api/buchungen?jahr=2025").await;
    assert_eq!(v, json!([]));

    let (s, v) = get_json(&app, "/api/ustva/2026/1").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!({ "jahr": 2026, "quartal": 1, "von": "2026-01-01", "bis": "2026-03-31", "frist": "2026-04-10",
                "kz81": "0.00", "ust81": "0.00", "kz86": "0.00", "ust86": "0.00",
                "kz66": "3.80", "kz83": "-3.80", "gebucht": false, "nachtrag": "0.00", "korrekturen": 0, "hinweise": [] })
    );
    let (s, _) = get_json(&app, "/api/ustva/2026/5").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let (s, v) = anfrage(&app, Request::post("/api/ustva/2026/1/buchen").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["gebucht"], true);
    assert_eq!(v["kz66"], "3.80");
    let datei = std::fs::read_to_string(p.path().join("journal/2026/ustva.beancount")).unwrap();
    let erwartet = format!(
        "\n2026-03-31 * \"Finanzamt Musterstadt\" \"UStVA Q1/2026 — Vorsteuer als Erstattungsanspruch\"\n  ustva_abschluss: \"2026-Q1\"\n  {:<40} {:>14}\n  {:<40} {:>14}\n",
        "Assets:Forderungen:Umsatzsteuer", "3.80 EUR", "Assets:Vorsteuer:Satz19", "-3.80 EUR"
    );
    assert!(datei.ends_with(&erwartet), "{datei}");
    let (s, v) = anfrage(&app, Request::post("/api/ustva/2026/1/buchen").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["fehler"].as_str().unwrap().contains("schon"));

    let (s, v) = get_json(&app, "/api/gibtsnicht").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(v["fehler"].is_string());
}

#[tokio::test]
async fn mcp_initialize() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = mcp(
        &app,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } } }),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["jsonrpc"], "2.0");
    assert_eq!(v["id"], 1);
    assert_eq!(v["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(v["result"]["capabilities"], json!({ "tools": {} }));
    assert_eq!(v["result"]["serverInfo"]["name"], "belegbar");
    let anleitung = v["result"]["instructions"].as_str().unwrap();
    assert!(anleitung.contains("Beispiel GmbH"), "{anleitung}");
    assert!(anleitung.contains("Assets:Bank:Giro"), "{anleitung}");

    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": "a", "method": "initialize", "params": { "protocolVersion": "2099-01-01" } })).await;
    assert_eq!(v["id"], "a");
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");

    let (s, v) = mcp(&app, json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(v, Value::Null);

    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).await;
    assert_eq!(v["result"], json!({}));
}

#[tokio::test]
async fn mcp_tools_list() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).await;
    assert_eq!(s, StatusCode::OK);
    let tools = v["result"]["tools"].as_array().unwrap();
    let namen: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(namen, [
        "status", "buchungen", "salden", "ustva", "ustva_buchen", "importieren", "import_vorschau", "belege_offen", "beleg_hinzufuegen", "beleg_zuordnen",
        "buchung_klaeren", "auslage_buchen", "git_status", "verlauf", "sync"
    ]);
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object");
        assert!(!t["description"].as_str().unwrap().is_empty());
    }
    let imp = tools.iter().find(|t| t["name"] == "importieren").unwrap();
    assert_eq!(imp["inputSchema"]["required"], json!(["pfade"]));
    assert_eq!(imp["inputSchema"]["properties"]["pfade"]["type"], "array");
}

#[tokio::test]
async fn mcp_tools_call() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "status", "arguments": {} } })).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["result"]["isError"], false);
    let inhalt = &v["result"]["content"][0];
    assert_eq!(inhalt["type"], "text");
    let status: Value = serde_json::from_str(inhalt["text"].as_str().unwrap()).unwrap();
    assert_eq!(status["buchungen"], 6);
    assert_eq!(status["saldenpruefungen"], 3);

    // Suche ohne Groß-/Kleinschreibung
    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": "buchungen", "arguments": { "jahr": 2026, "suche": "FINANZAMT" } } })).await;
    let liste: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(!liste.as_array().unwrap().is_empty());

    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": { "name": "ustva", "arguments": { "jahr": 2026, "quartal": 1 } } })).await;
    let u: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(u["kz66"], "3.80");

    // Werkzeugfehler → isError
    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": "ustva_buchen", "arguments": { "jahr": 2026, "quartal": 5 } } })).await;
    assert_eq!(v["result"]["isError"], true);
    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/call",
        "params": { "name": "importieren", "arguments": { "pfade": ["relativ.pdf"] } } })).await;
    assert_eq!(v["result"]["isError"], true);
    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": { "name": "salden", "arguments": { "datum": "gestern" } } })).await;
    assert_eq!(v["result"]["isError"], true);

    // unbekanntes Werkzeug → JSON-RPC-Fehler
    let (_, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": { "name": "loeschen" } })).await;
    assert_eq!(v["error"]["code"], -32602);
}

#[tokio::test]
async fn mcp_unbekannte_methode_und_parsefehler() {
    let p = projekt();
    let app = app(&p);
    let (s, v) = mcp(&app, json!({ "jsonrpc": "2.0", "id": 11, "method": "resources/list" })).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["id"], 11);
    assert_eq!(v["error"]["code"], -32601);

    let req = Request::post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(Body::from("{kaputt"))
        .unwrap();
    let (s, v) = anfrage(&app, req).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["error"]["code"], -32700);

    let r = app.clone().oneshot(Request::get("/mcp").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn mcp_origin_pruefung() {
    let p = projekt();
    let app = app(&p);
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    for (origin, erwartet) in [
        ("http://evil.example", StatusCode::FORBIDDEN),
        ("http://localhost.evil.example:7337", StatusCode::FORBIDDEN),
        ("null", StatusCode::FORBIDDEN),
        ("http://localhost:5173", StatusCode::OK),
        ("http://127.0.0.1:7337", StatusCode::OK),
    ] {
        let req = Request::post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("origin", origin)
            .body(Body::from(init.to_string()))
            .unwrap();
        let (s, _) = anfrage(&app, req).await;
        assert_eq!(s, erwartet, "Origin {origin}");
    }
    // DNS-Rebinding über fremden Host-Header
    let req = Request::get("/api/status").header("host", "evil.example:7337").body(Body::empty()).unwrap();
    let (s, v) = anfrage(&app, req).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(v["fehler"].is_string());
    let req = Request::get("/api/status").header("host", "127.0.0.1:7337").body(Body::empty()).unwrap();
    assert_eq!(anfrage(&app, req).await.0, StatusCode::OK);
}

#[tokio::test]
async fn statische_dateien_ohne_web_dist() {
    let p = projekt();
    let app = app(&p);
    let r = app.clone().oneshot(Request::get("/irgendwas").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let r = app
        .clone()
        .oneshot(Request::get("/belege/bank/2026/Kontoauszug_2026-01_FYRST.pdf").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    std::fs::create_dir_all(p.path().join("web-dist")).unwrap();
    std::fs::write(p.path().join("web-dist/index.html"), "<!doctype html>spa").unwrap();
    let r = app.clone().oneshot(Request::get("/buchungen/2026").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("spa"));
}

/// Host-Prüfung gilt auch für Belege und Oberfläche (DNS-Rebinding), nicht nur für die API.
#[tokio::test]
async fn dns_rebinding_auch_fuer_belege_und_oberflaeche() {
    let p = projekt();
    std::fs::create_dir_all(p.path().join("web-dist/assets")).unwrap();
    std::fs::write(p.path().join("web-dist/index.html"), "<!doctype html><html><head></head><body>spa</body></html>").unwrap();
    std::fs::write(p.path().join("web-dist/assets/app.js"), "console.log(1)").unwrap();
    let app = app(&p);
    for pfad in ["/belege/bank/2026/Kontoauszug_2026-01_FYRST.pdf", "/", "/index.html", "/assets/app.js", "/buchungen/2026", "/api/status"] {
        let req = Request::get(pfad).header("host", "evil.example:7337").body(Body::empty()).unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{pfad}");
        let req = Request::get(pfad).header("host", "127.0.0.1:7337").body(Body::empty()).unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{pfad}");
    }
}

/// Optionales Zugriffstoken: /api und /mcp nur mit `Authorization: Bearer`, die Oberfläche bekommt
/// es in index.html; Belege und Dateien der Oberfläche brauchen es nicht.
#[tokio::test]
async fn zugriffstoken() {
    let p = projekt();
    std::fs::create_dir_all(p.path().join("web-dist/assets")).unwrap();
    std::fs::write(p.path().join("web-dist/index.html"), "<!doctype html><html><head><title>B</title></head><body></body></html>").unwrap();
    std::fs::write(p.path().join("web-dist/assets/app.js"), "console.log(1)").unwrap();
    let token = "0123456789abcdef0123456789abcdef";
    let app = router_mit(Zustand::neu(p.path().to_path_buf(), true).mit_token(Some(token.into())), p.path().join("web-dist"));
    let mit = |pfad: &str, auth: Option<&str>| {
        let mut b = Request::get(pfad);
        if let Some(a) = auth {
            b = b.header("authorization", a);
        }
        b.body(Body::empty()).unwrap()
    };
    let (s, v) = anfrage(&app, mit("/api/status", None)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(v["fehler"].as_str().unwrap().contains("Zugriffstoken"));
    assert_eq!(anfrage(&app, mit("/api/status", Some("Bearer falsch-falsch-falsch-falsch"))).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(anfrage(&app, mit("/api/gibtsnicht", None)).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(anfrage(&app, mit("/api/status", Some(&format!("Bearer {token}")))).await.0, StatusCode::OK);
    let req = Request::post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(Body::from(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string()))
        .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(r.headers()["www-authenticate"], "Bearer");

    // Oberfläche: Token als meta-Tag, nicht zwischengespeichert; andere Dateien unverändert
    for pfad in ["/", "/index.html", "/ustva"] {
        let r = app.clone().oneshot(mit(pfad, None)).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{pfad}");
        assert_eq!(r.headers()["cache-control"], "no-store");
        let html = String::from_utf8(axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap();
        assert!(html.contains(&format!("<meta name=\"belegbar-token\" content=\"{token}\" />\n</head>")), "{html}");
    }
    let r = app.clone().oneshot(mit("/assets/app.js", None)).await.unwrap();
    assert_eq!(axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap(), "console.log(1)");
    let r = app.clone().oneshot(mit("/belege/bank/2026/Kontoauszug_2026-01_FYRST.pdf", None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // ohne Token: kein meta-Tag
    let ohne = app_ohne_token(&p);
    let r = ohne.oneshot(mit("/", None)).await.unwrap();
    let html = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
    assert!(!String::from_utf8_lossy(&html).contains("belegbar-token"));

    assert!(token_pruefen_format("kurz").is_err());
    assert!(token_pruefen_format("mit leerzeichen 0123456789").is_err());
    assert_eq!(token_erzeugen().len(), 64);
    assert_ne!(token_erzeugen(), token_erzeugen());
}

fn app_ohne_token(p: &tempfile::TempDir) -> Router {
    app(p)
}

async fn mcp_mit(app: &Router, body: &str, kopf: &[(&str, &str)]) -> (StatusCode, Value) {
    let mut b = Request::post("/mcp").header("content-type", "application/json");
    for (k, v) in kopf {
        b = b.header(*k, *v);
    }
    anfrage(app, b.body(Body::from(body.to_string())).unwrap()).await
}

/// MCP: jsonrpc 2.0 und id-Typ Pflicht, Batches nur bis 2025-03-26, Protokoll-Header und Accept.
#[tokio::test]
async fn mcp_konformitaet() {
    let p = projekt();
    let app = app(&p);
    let json_accept = ("accept", "application/json, text/event-stream");
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let batch = r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#;

    // Batches: ohne Header (= 2025-03-26) und mit 2025-03-26 erlaubt, mit 2025-06-18 nicht
    let (s, v) = mcp_mit(&app, batch, &[json_accept]).await;
    assert_eq!((s, v.as_array().map(Vec::len)), (StatusCode::OK, Some(2)));
    let (s, v) = mcp_mit(&app, batch, &[json_accept, ("mcp-protocol-version", "2025-03-26")]).await;
    assert_eq!((s, v.as_array().map(Vec::len)), (StatusCode::OK, Some(2)));
    let (s, v) = mcp_mit(&app, batch, &[json_accept, ("mcp-protocol-version", "2025-06-18")]).await;
    assert_eq!((s, &v["error"]["code"]), (StatusCode::BAD_REQUEST, &json!(-32600)));
    let (s, _) = mcp_mit(&app, r#"[{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}]"#, &[json_accept]).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Protokoll-Header: unbekannte Version → 400
    let (s, v) = mcp_mit(&app, ping, &[json_accept, ("mcp-protocol-version", "1999-01-01")]).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"]["message"].as_str().unwrap().contains("1999-01-01"));
    assert_eq!(mcp_mit(&app, ping, &[json_accept, ("mcp-protocol-version", "2025-06-18")]).await.0, StatusCode::OK);

    // Accept muss JSON zulassen
    assert_eq!(mcp_mit(&app, ping, &[]).await.0, StatusCode::NOT_ACCEPTABLE);
    assert_eq!(mcp_mit(&app, ping, &[("accept", "text/event-stream")]).await.0, StatusCode::NOT_ACCEPTABLE);
    assert_eq!(mcp_mit(&app, ping, &[("accept", "*/*")]).await.0, StatusCode::OK);

    // jsonrpc und id
    for (body, id) in [
        (r#"{"id":1,"method":"ping"}"#, json!(1)),
        (r#"{"jsonrpc":"1.0","id":"x","method":"ping"}"#, json!("x")),
        (r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#, Value::Null),
        (r#"{"jsonrpc":"2.0","id":true,"method":"ping"}"#, Value::Null),
        (r#"{"jsonrpc":"2.0","id":{"a":1},"method":"ping"}"#, Value::Null),
        (r#"{"jsonrpc":"2.0","id":[1],"method":"ping"}"#, Value::Null),
    ] {
        let (s, v) = mcp_mit(&app, body, &[json_accept]).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        assert_eq!(v["error"]["code"], -32600, "{body}: {v}");
        assert_eq!(v["id"], id, "{body}");
    }
    let (_, v) = mcp_mit(&app, r#"{"jsonrpc":"2.0","id":"abc","method":"ping"}"#, &[json_accept]).await;
    assert_eq!(v["result"], json!({}));
}

/// stdio: nach `initialize` mit 2025-06-18 keine Batches, mit 2025-03-26 schon.
#[test]
fn mcp_stdio_batches_nach_protokoll() {
    let p = projekt();
    let z = Zustand::neu(p.path().to_path_buf(), false);
    let batch = r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#;
    for (version, erlaubt) in [("2025-06-18", false), ("2025-03-26", true)] {
        let mut s = stdio::Sitzung::default();
        let init = format!(r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{"protocolVersion":"{version}"}}}}"#);
        stdio::zeile(&z, &mut s, &init).unwrap();
        assert_eq!(s.protokoll.as_deref(), Some(version));
        let v: Value = serde_json::from_str(&stdio::zeile(&z, &mut s, batch).unwrap()).unwrap();
        assert_eq!(v.is_array(), erlaubt, "{version}: {v}");
        if !erlaubt {
            assert_eq!(v["error"]["code"], -32600);
        }
    }
}
