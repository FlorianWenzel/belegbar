//! Belege: Eingang, Zuordnung (übersteht den Neuimport), private Auslagen, zwei Geräte am selben
//! Repository. Jeder git-Test läuft mit dem git-Programm und mit libgit2.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use belegbar_core::belege::{self as ablage, BelegStatus, Begleit, Herkunft};
use belegbar_import::erechnung::beispiele;
use belegbar_server::belege::{self, Angaben, Auslage, AuslageBeleg, Datei};
use belegbar_server::dienste::{self, Filter};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tower::ServiceExt;

mod gemeinsam;
use gemeinsam::*;

fn dez(s: &str) -> Decimal {
    s.parse().unwrap()
}

fn datei(name: &str, daten: &[u8]) -> Datei {
    Datei { name: name.into(), daten: daten.to_vec(), text: None }
}

fn zugferd() -> Datei {
    datei("Rechnung Feb.pdf", &beispiele::pdf(Some(("factur-x.xml", beispiele::CII))))
}

fn ohne() -> Angaben {
    Angaben::default()
}

fn geaenderte(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = git(dir, &["show", "--name-only", "--no-renames", "--format=", "HEAD"]).lines().map(String::from).collect();
    v.sort();
    v
}

fn sauber(dir: &Path) {
    assert_eq!(git(dir, &["status", "--porcelain"]), "");
}

fn auf_platte(root: &Path, b: &ablage::Beleg) -> Begleit {
    Begleit::lesen(&root.join(&b.begleit)).unwrap()
}

fn verrechnungskonto(root: &Path) {
    let p = root.join("konten.beancount");
    let t = std::fs::read_to_string(&p).unwrap() + "\n2020-01-01 open Liabilities:Gesellschafter:Verrechnung EUR\n";
    std::fs::write(p, t).unwrap();
}

fn auslage(betrag: &str, satz: &str) -> Auslage {
    serde_json::from_value(json!({
        "datum": "2026-02-12", "betrag": betrag, "lieferant": "Papier \"Meier\"", "text": "Druckerpapier",
        "konto": "Expenses:Software", "ust_satz": satz
    }))
    .unwrap()
}

// ---------------------------------------------------------------- Eingang

fn hinzufuegen_ist_ein_commit_und_ohne_doppelte() {
    let u = Umgebung::neu("");
    let n = u.anzahl_commits();
    let e = belege::hinzufuegen(&u.daten, &[zugferd()], ohne(), None, true).unwrap();
    assert_eq!(u.anzahl_commits(), n + 1);
    let b = &e.belege[0].beleg;
    assert!(b.datei.starts_with("belege/eingang/2026/2026-02-03_software-ag-") && b.datei.ends_with(".pdf"), "{}", b.datei);
    assert_eq!(e.versioniert.commit.unwrap().nachricht, "Beleg erfasst: Software AG 11,90 €");
    assert_eq!(geaenderte(&u.daten), [b.datei.clone(), b.begleit.clone()]);
    let t = auf_platte(&u.daten, b);
    assert_eq!((t.betrag, t.ust_betrag, t.quelle), (Some(dez("11.90")), Some(dez("1.90")), Herkunft::Zugferd));
    assert_eq!((t.rechnungsnummer.as_deref(), t.original.as_deref()), (Some("RE100002"), Some("Rechnung Feb.pdf")));
    sauber(&u.daten);

    // derselbe Inhalt unter anderem Namen: kein Commit
    let e = belege::hinzufuegen(&u.daten, &[Datei { name: "kopie.pdf".into(), ..zugferd() }], ohne(), None, true).unwrap();
    assert!(e.belege.is_empty() && e.versioniert.commit.is_none());
    assert_eq!(e.doppelt[0].datei, b.datei);
    assert_eq!(u.anzahl_commits(), n + 1);

    // mehrere Dateien, eine doppelt: ein Commit
    let e = belege::hinzufuegen(&u.daten, &[datei("x.xml", beispiele::UBL.as_bytes()), zugferd(), datei("a.png", b"\x89PNG\r\n\x1a\nx")], ohne(), None, true).unwrap();
    assert_eq!((e.belege.len(), e.doppelt.len()), (2, 1));
    assert_eq!(e.belege[0].beleg.daten.quelle, Herkunft::Xrechnung);
    assert_eq!(u.anzahl_commits(), n + 2);

    // ein Fehler → gar nichts
    assert_eq!(belege::hinzufuegen(&u.daten, &[datei("ok.jpg", &[0xff, 0xd8, 0xff]), datei("boese.exe", b"MZ")], ohne(), None, true).unwrap_err().status, 400);
    assert_eq!(u.anzahl_commits(), n + 2);
    sauber(&u.daten);
}

fn bearbeiten_und_ignorieren() {
    let u = Umgebung::neu("");
    let b = belege::hinzufuegen(&u.daten, &[datei("q.jpg", &[0xff, 0xd8, 0xff, 1])], ohne(), None, true).unwrap().belege.remove(0).beleg;
    // eigene Einträge in der Begleitdatei überleben das Bearbeiten
    let pfad = u.daten.join(&b.begleit);
    std::fs::write(&pfad, std::fs::read_to_string(&pfad).unwrap() + "projekt = \"A\"\n").unwrap();
    git(&u.daten, &["commit", "-qam", "von Hand"]);
    let a: Angaben = serde_json::from_value(json!({ "datum": "2026-02-09", "betrag": "3.00", "lieferant": "Muster Handel" })).unwrap();
    belege::aendern(&u.daten, &b.datei, a.clone(), false, true).unwrap();
    assert!(std::fs::read_to_string(&pfad).unwrap().contains("projekt = \"A\""));
    let v = belege::uebersicht(&u.daten).unwrap();
    assert_eq!(v.eingang[0].vorschlaege[0].payee, "Muster Handel KG");
    // beim Zuordnen bekommt die Datei den Namen nach den ergänzten Daten
    let z = belege::zuordnen(&u.daten, &b.datei, &v.eingang[0].vorschlaege[0].buchung, true).unwrap().beleg.beleg.datei;
    assert!(z.starts_with("belege/rechnungen/2026/2026-02-09_muster-handel-"), "{z}");
    let b = belege::loesen(&u.daten, &z, true).unwrap().beleg.beleg;
    let pfad = u.daten.join(&b.begleit);
    let g = belege::aendern(&u.daten, &b.datei, a, true, true).unwrap();
    assert!(g.versioniert.commit.unwrap().nachricht.starts_with("Beleg ignoriert"));
    let v = belege::uebersicht(&u.daten).unwrap();
    assert_eq!((v.eingang.len(), v.ignoriert.len()), (0, 1));
    assert_eq!(dienste::status(&u.daten).unwrap().belege_offen, 0);
    // kaputte Begleitdatei wird nicht überschrieben
    std::fs::write(&pfad, "betrag = [").unwrap();
    assert_eq!(belege::aendern(&u.daten, &b.datei, ohne(), false, true).unwrap_err().status, 409);
    assert_eq!(std::fs::read_to_string(&pfad).unwrap(), "betrag = [");
}

// ---------------------------------------------------------------- Zuordnung

fn zuordnung_uebersteht_neuimport_mit_force() {
    let u = Umgebung::neu("");
    let pdf = auszug_pdf(u.tmp.path(), 3);
    let pdfs = [(pdf, "auszug.pdf".to_string())];
    dienste::importieren(&u.daten, &pdfs, false, true).unwrap();
    let vorher = dienste::status(&u.daten).unwrap().ohne_beleg;

    let xml = beispiele::CII.replace("20260203", "20260301").replace("RE100002", "RE100003");
    let b = belege::hinzufuegen(&u.daten, &[datei("r.xml", xml.as_bytes())], ohne(), None, true).unwrap().belege.remove(0).beleg;
    let v = belege::uebersicht(&u.daten).unwrap();
    let best = &v.eingang[0].vorschlaege[0];
    assert_eq!((best.datum.to_string().as_str(), best.payee.as_str()), ("2026-03-05", "Software AG"));
    let monat = u.daten.join("journal/2026/2026-03.beancount");
    let monatsdatei = std::fs::read_to_string(&monat).unwrap();

    let n = u.anzahl_commits();
    let z = belege::zuordnen(&u.daten, &b.datei, &best.buchung, true).unwrap();
    assert_eq!(u.anzahl_commits(), n + 1);
    assert!(z.hinweis.is_none());
    let neu = z.beleg.beleg.datei.clone();
    assert!(neu.starts_with("belege/rechnungen/2026/2026-03-01_software-ag-"), "{neu}");
    assert_eq!(std::fs::read_to_string(&monat).unwrap(), monatsdatei, "Monatsdatei bleibt unberührt");
    let mut erwartet =
        [b.datei.clone(), b.begleit.clone(), neu.clone(), z.beleg.beleg.begleit.clone(), "journal/2026/belege.beancount".into(), "main.beancount".into()];
    erwartet.sort();
    assert_eq!(geaenderte(&u.daten), erwartet);
    let t = auf_platte(&u.daten, &z.beleg.beleg);
    assert_eq!((t.status, t.buchung.as_deref()), (BelegStatus::Zugeordnet, Some(best.buchung.as_str())));
    sauber(&u.daten);

    let pruefen = || {
        let s = dienste::status(&u.daten).unwrap();
        assert!(s.fehler.is_empty(), "{:?}", s.fehler);
        assert_eq!((s.ohne_beleg, s.belege_offen), (vorher - 1, 0));
        let bu = dienste::buchungen(&u.daten, &Filter { jahr: Some(2026), monat: Some(3), suche: Some("Software".into()) });
        assert_eq!(bu[0].meta["beleg_datei"], neu);
        assert_eq!(bu[0].belege[0].url.as_deref(), Some(format!("/{neu}").as_str()));
    };
    pruefen();
    // Neuimport – auch nach geänderter Regel (anderer Payee und Text)
    let toml = u.daten.join("belegbar.toml");
    std::fs::write(&toml, std::fs::read_to_string(&toml).unwrap().replace("payee = \"Software AG\"", "payee = \"Software-Haus\"")).unwrap();
    git(&u.daten, &["commit", "-qam", "Regel"]);
    dienste::importieren(&u.daten, &pdfs, true, true).unwrap();
    assert_ne!(std::fs::read_to_string(&monat).unwrap(), monatsdatei, "Monatsdatei wurde neu geschrieben");
    pruefen();
    assert!(belege::uebersicht(&u.daten).unwrap().verwaist.is_empty());

    // Beleg ist nicht mehr im Eingang
    assert_eq!(belege::zuordnen(&u.daten, &b.datei, &best.buchung, true).unwrap_err().status, 404);

    // rückgängig: wieder im Eingang, Buchung wieder ohne Beleg
    let g = belege::loesen(&u.daten, &neu, true).unwrap();
    assert_eq!(g.beleg.beleg.datei, b.datei);
    let s = dienste::status(&u.daten).unwrap();
    assert!(s.fehler.is_empty(), "{:?}", s.fehler);
    assert_eq!((s.ohne_beleg, s.belege_offen), (vorher, 1));
    sauber(&u.daten);
}

fn fehlgeschlagene_zuordnung_laesst_alles_wie_vorher() {
    let u = Umgebung::neu("");
    let b = belege::hinzufuegen(&u.daten, &[zugferd()], ohne(), None, true).unwrap().belege.remove(0).beleg;
    let s = belege::uebersicht(&u.daten).unwrap().eingang[0].vorschlaege[0].buchung.clone();
    assert_eq!(belege::zuordnen(&u.daten, &b.datei, "2026-01-01/1.00/00000000", true).unwrap_err().status, 404);
    assert_eq!(belege::zuordnen(&u.daten, "belege/eingang/../../main.beancount", &s, true).unwrap_err().status, 400);
    // nicht committete Handarbeit in der Zieldatei
    let haupt = u.daten.join("main.beancount");
    std::fs::write(&haupt, std::fs::read_to_string(&haupt).unwrap() + "; von Hand\n").unwrap();
    assert_eq!(belege::zuordnen(&u.daten, &b.datei, &s, true).unwrap_err().status, 409);
    assert!(u.daten.join(&b.datei).exists());
    assert!(!u.daten.join("belege/rechnungen").exists() && !u.daten.join("journal/2026/belege.beancount").exists());
    git(&u.daten, &["checkout", "-q", "main.beancount"]);
    // Commit scheitert (Signieren unmöglich)
    let lokal = u.daten.join(".git/belegbar-lokal.toml");
    let gut = std::fs::read_to_string(&lokal).unwrap();
    std::fs::write(&lokal, format!("{gut}signieren = true\nsignatur_key = \"/gibt/es/nicht\"\n")).unwrap();
    assert!(belege::zuordnen(&u.daten, &b.datei, &s, true).unwrap_err().meldung.contains("Commit fehlgeschlagen"));
    sauber(&u.daten);
    std::fs::write(&lokal, gut).unwrap();
    belege::zuordnen(&u.daten, &b.datei, &s, true).unwrap();
}

// ---------------------------------------------------------------- Auslagen

fn private_auslage() {
    let u = Umgebung::neu("");
    let neu = || AuslageBeleg::Neu(datei("bon.jpg", &[0xff, 0xd8, 0xff, 7]));
    // ohne Verrechnungskonto: verständlicher Fehler, nichts geschrieben
    let f = belege::auslage_buchen(&u.daten, auslage("11.90", "19"), neu(), true).unwrap_err();
    assert!(f.status == 409 && f.meldung.contains("Liabilities:Gesellschafter:Verrechnung"), "{}", f.meldung);
    sauber(&u.daten);
    verrechnungskonto(&u.daten);
    git(&u.daten, &["commit", "-qam", "Konto"]);

    let n = u.anzahl_commits();
    let a = belege::auslage_buchen(&u.daten, auslage("11.90", "19"), neu(), true).unwrap();
    assert_eq!(u.anzahl_commits(), n + 1);
    assert_eq!((a.netto, a.vorsteuer, a.datei.as_str()), (dez("10.00"), dez("1.90"), "journal/2026/auslagen.beancount"));
    assert!(a.beleg.beleg.datei.starts_with("belege/rechnungen/2026/2026-02-12_papier-meier-"));
    sauber(&u.daten);
    let s = dienste::status(&u.daten).unwrap();
    assert!(s.fehler.is_empty(), "{:?}", s.fehler);
    let b = dienste::buchungen(&u.daten, &Filter { suche: Some("Druckerpapier".into()), ..Default::default() });
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].belege.len(), 1);
    let p: Vec<(&str, Decimal)> = b[0].postings.iter().map(|p| (p.konto.as_str(), p.betrag)).collect();
    assert_eq!(
        p,
        [("Expenses:Software", dez("10.00")), ("Assets:Vorsteuer:Satz19", dez("1.90")), ("Liabilities:Gesellschafter:Verrechnung", dez("-11.90"))]
    );
    assert!(belege::uebersicht(&u.daten).unwrap().ohne_beleg.iter().all(|o| o.buchung != b[0].schluessel));
    // derselbe Beleg nicht noch einmal
    assert_eq!(belege::auslage_buchen(&u.daten, auslage("11.90", "19"), neu(), true).unwrap_err().status, 409);

    // aus dem Eingang, ohne Vorsteuer; main.beancount wird nicht doppelt ergänzt
    let e = belege::hinzufuegen(&u.daten, &[datei("m.xml", beispiele::UBL.as_bytes())], ohne(), None, true).unwrap().belege.remove(0).beleg;
    let a = belege::auslage_buchen(&u.daten, auslage("22.00", "0"), AuslageBeleg::Eingang(e.datei.clone()), true).unwrap();
    assert_eq!((a.netto, a.vorsteuer), (dez("22.00"), dez("0")));
    assert!(a.hinweise[0].contains("22,60"), "{:?}", a.hinweise);
    assert!(!u.daten.join(&e.datei).exists());
    assert_eq!(std::fs::read_to_string(u.daten.join("main.beancount")).unwrap().matches("auslagen.beancount").count(), 1);
    assert_eq!(dienste::status(&u.daten).unwrap().buchungen, s.buchungen + 1);
    sauber(&u.daten);

    for (betrag, satz) in [("-1", "0"), ("1", "16"), ("1.005", "0")] {
        assert_eq!(belege::auslage_buchen(&u.daten, auslage(betrag, satz), neu(), true).unwrap_err().status, 400, "{betrag} {satz}");
    }
    assert!(belege::auslage_buchen(&u.daten, auslage("1", "7"), neu(), true).unwrap_err().meldung.contains("vorsteuer_7"));
}

// ---------------------------------------------------------------- zwei Geräte

fn zwei_geraete_ohne_konflikt() {
    let u = Umgebung::neu("\n[git]\nauto_push = true\n");
    let handy = u.klon("handy");
    let lokal = u.daten.join(".git/belegbar-lokal.toml");
    std::fs::copy(&lokal, handy.join(".git/belegbar-lokal.toml")).unwrap();
    let foto = |n: u8| datei("foto.jpg", &[0xff, 0xd8, 0xff, n]);
    // abwechselnd: jedes Gerät holt vorher und pusht danach
    for n in 0..4u8 {
        let d: &PathBuf = if n % 2 == 0 { &u.daten } else { &handy };
        let e = belege::hinzufuegen(d, &[foto(n)], ohne(), None, true).unwrap();
        assert_eq!(e.versioniert.push_fehler, None);
        assert_eq!(head(d), u.remote_main());
    }
    // ohne Netz auf beiden Geräten erfasst (gleicher Tag, gleicher Name) → später konfliktfrei
    let url = git(&handy, &["remote", "get-url", "origin"]);
    for d in [&u.daten, &handy] {
        git(d, &["remote", "set-url", "origin", "/gibt/es/nicht"]);
    }
    for (d, n) in [(&u.daten, 10), (&handy, 11)] {
        let e = belege::hinzufuegen(d, &[foto(n)], ohne(), None, true).unwrap();
        assert!(e.versioniert.commit.is_some() && e.versioniert.push_fehler.is_some(), "lokal gespeichert");
    }
    for d in [&u.daten, &handy] {
        git(d, &["remote", "set-url", "origin", &url]);
    }
    dienste::sync(&u.daten).unwrap();
    // das zweite Gerät schreibt weiter: holt, spielt seine Commits darauf und pusht
    let e = belege::hinzufuegen(&handy, &[foto(12)], ohne(), None, true).unwrap();
    assert_eq!(e.versioniert.push_fehler, None);
    dienste::sync(&u.daten).unwrap();
    assert_eq!(head(&u.daten), head(&handy));
    assert_eq!(belege::uebersicht(&u.daten).unwrap().eingang.len(), 7);
    // auf einem Gerät zugeordnet, auf dem anderen schon veraltet angezeigt → 404 statt doppelter Verknüpfung
    let b = belege::hinzufuegen(&u.daten, &[zugferd()], ohne(), None, true).unwrap().belege.remove(0).beleg;
    let s = belege::uebersicht(&u.daten).unwrap().eingang.iter().find_map(|e| e.vorschlaege.first()).unwrap().buchung.clone();
    belege::zuordnen(&handy, &b.datei, &s, true).unwrap();
    assert_eq!(belege::zuordnen(&u.daten, &b.datei, &s, true).unwrap_err().status, 404);
    sauber(&u.daten);
}

// ---------------------------------------------------------------- REST und MCP

fn multipart(felder: &[(&str, &str)], dateien: &[(&str, &[u8])]) -> Body {
    let mut b = Vec::new();
    for (n, w) in felder {
        b.extend(format!("--grenze\r\nContent-Disposition: form-data; name=\"{n}\"\r\n\r\n{w}\r\n").bytes());
    }
    for (n, d) in dateien {
        b.extend(format!("--grenze\r\nContent-Disposition: form-data; name=\"datei\"; filename=\"{n}\"\r\n\r\n").bytes());
        b.extend_from_slice(d);
        b.extend(b"\r\n");
    }
    b.extend(b"--grenze--\r\n");
    Body::from(b)
}

#[tokio::test]
async fn rest_und_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("daten");
    kopieren(&testdaten(), &root);
    verrechnungskonto(&root);
    let web = tmp.path().join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<html>Oberfläche</html>").unwrap();
    let app = belegbar_server::router(root.clone(), web);
    let senden = |req: Request<Body>| {
        let app = app.clone();
        async move {
            let r = app.oneshot(req).await.unwrap();
            let (s, h) = (r.status(), r.headers().clone());
            (s, h, axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap())
        }
    };
    let form = |uri: &str, f: &[(&str, &str)], d: &[(&str, &[u8])]| {
        Request::post(uri).header("content-type", "multipart/form-data; boundary=grenze").body(multipart(f, d)).unwrap()
    };
    let json_req = |uri: &str, v: Value| {
        Request::post(uri)
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap()
    };
    let holen = |uri: &str| Request::get(uri).body(Body::empty()).unwrap();
    let als_json = |b: &[u8]| serde_json::from_slice::<Value>(b).unwrap();

    let (s, _, b) = senden(form("/api/belege", &[], &[("r.xml", beispiele::CII.as_bytes())])).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let v = als_json(&b);
    let url = v["belege"][0]["url"].as_str().unwrap().to_string();
    assert_eq!(v["belege"][0]["betrag"], "11.90");
    // fremdes XML nie als Dokument im Ursprung der Oberfläche
    let (s, h, _) = senden(holen(&url)).await;
    assert_eq!((s, h["content-type"].to_str().unwrap()), (StatusCode::OK, "text/plain; charset=utf-8"));
    assert_eq!(h["x-content-type-options"], "nosniff");
    // die Seite /belege ist die Oberfläche, nicht das Verzeichnis
    let (s, _, b) = senden(holen("/belege")).await;
    assert!(s == StatusCode::OK && b.starts_with(b"<html>"), "{s}");

    let (_, _, b) = senden(holen("/api/belege")).await;
    let v = als_json(&b);
    let (datei, buchung) = (v["eingang"][0]["datei"].clone(), v["eingang"][0]["vorschlaege"][0]["buchung"].clone());
    assert_eq!(v["ohne_beleg"].as_array().unwrap().len(), 3, "Kontoführung zählt nicht (beleg_noetig = false)");
    let (s, _, b) = senden(json_req("/api/belege/zuordnen", json!({ "datei": datei, "buchung": buchung }))).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let neu = als_json(&b)["beleg"]["datei"].clone();
    let (s, _, _) = senden(json_req("/api/belege/loesen", json!({ "datei": neu }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = senden(json_req("/api/belege/aendern", json!({ "datei": datei, "angaben": { "betrag": "x" } }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let felder = [("datum", "2026-02-12"), ("betrag", "11.90"), ("lieferant", "Kiosk"), ("text", "Wasser"), ("konto", "Expenses:Software"), ("ust_satz", "19")];
    let (s, _, b) = senden(form("/api/auslagen", &felder, &[("a.png", b"\x89PNG\r\n\x1a\n")])).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert_eq!(als_json(&b)["vorsteuer"], "1.90");
    let (s, _, _) = senden(form("/api/auslagen", &felder, &[])).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // MCP
    let quelle = tmp.path().join("quittung.jpg");
    std::fs::write(&quelle, [0xff, 0xd8, 0xff, 9]).unwrap();
    let ruf = |name: &str, args: Value| {
        json_req("/mcp", json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }))
    };
    let (_, _, b) = senden(ruf("beleg_hinzufuegen", json!({ "pfad": quelle, "betrag": "3.00", "datum": "2026-02-08" }))).await;
    let r = als_json(&b);
    assert_eq!(r["result"]["isError"], false, "{r}");
    let (_, _, b) = senden(ruf("belege_offen", json!({}))).await;
    let o = als_json(als_json(&b)["result"]["content"][0]["text"].as_str().unwrap().as_bytes());
    let e = o["eingang"].as_array().unwrap().iter().find(|e| e["betrag"] == "3.00").unwrap().clone();
    let (_, _, b) = senden(ruf("beleg_zuordnen", json!({ "datei": e["datei"], "buchung": e["vorschlaege"][0]["buchung"] }))).await;
    assert_eq!(als_json(&b)["result"]["isError"], false);
    std::fs::write(&quelle, [0xff, 0xd8, 0xff, 10]).unwrap();
    let args = json!({ "pfad": quelle, "datum": "2026-02-12", "betrag": "5.00", "lieferant": "Taxi", "text": "Fahrt", "konto": "Expenses:Software" });
    let (_, _, b) = senden(ruf("auslage_buchen", args)).await;
    assert_eq!(als_json(&b)["result"]["isError"], false);
    let (_, _, b) = senden(ruf("beleg_hinzufuegen", json!({ "pfad": "relativ.pdf" }))).await;
    assert_eq!(als_json(&b)["result"]["isError"], true);
    assert!(dienste::status(&root).unwrap().fehler.is_empty());
}

#[test]
fn erkannter_text_fuellt_nur_luecken() {
    let tmp = tempfile::tempdir().unwrap();
    kopieren(&testdaten(), tmp.path());
    let d = Datei {
        text: Some("Kiosk Sonne\nSumme 11,90 EUR\n19% MwSt 1,90\n03.02.2026".into()),
        ..datei("scan.jpg", &[0xff, 0xd8, 0xff])
    };
    let b = belege::hinzufuegen(tmp.path(), &[d], ohne(), Some(Herkunft::Scan), true).unwrap().belege.remove(0).beleg;
    assert!(b.datei.contains("/2026-02-03_kiosk-sonne-"));
    assert_eq!((b.daten.betrag, b.daten.ust_satz, b.daten.quelle), (Some(dez("11.90")), Some(dez("19")), Herkunft::Scan));
}

macro_rules! fuer_beide {
    ($modul:ident, $backend:literal, $($test:ident),+ $(,)?) => {
        mod $modul {
            $(#[test]
            fn $test() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::$test()
            })+
        }
    };
}
macro_rules! alle_tests {
    ($modul:ident, $backend:literal) => {
        fuer_beide!(
            $modul, $backend,
            hinzufuegen_ist_ein_commit_und_ohne_doppelte,
            bearbeiten_und_ignorieren,
            zuordnung_uebersteht_neuimport_mit_force,
            fehlgeschlagene_zuordnung_laesst_alles_wie_vorher,
            private_auslage,
            zwei_geraete_ohne_konflikt,
        );
    };
}
alle_tests!(cli, "cli");
alle_tests!(libgit2, "libgit2");
