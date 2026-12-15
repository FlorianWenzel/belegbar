//! Tests des Programms `belegbar`: MCP über stdio, `--kein-commit`, git-Befehle.

use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

#[path = "../../server/tests/gemeinsam/mod.rs"]
mod gemeinsam;
use gemeinsam::*;

fn belegbar(daten: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_belegbar"))
        .arg("--daten")
        .arg(daten)
        .args(args)
        .env_remove("BELEGBAR_DATEN")
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn mcp_prozess(daten: &Path) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_belegbar"))
        .arg("--daten")
        .arg(daten)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn mcp_ueber_stdio() {
    let u = Umgebung::neu("");
    let mut kind = mcp_prozess(&u.daten);
    let nachrichten = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "status", "arguments": {} } }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "git_status", "arguments": {} } }),
        json!([{ "jsonrpc": "2.0", "id": 5, "method": "ping" },
               { "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "verlauf", "arguments": { "n": 5 } } }]),
    ];
    {
        let mut ein = kind.stdin.take().unwrap();
        for n in &nachrichten {
            writeln!(ein, "{n}").unwrap();
        }
        writeln!(ein).unwrap(); // Leerzeile wird ignoriert
        writeln!(ein, "{{kaputt").unwrap();
    } // stdin schließen → Server endet
    let o = kind.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let fehlerausgabe = String::from_utf8_lossy(&o.stderr);
    assert!(fehlerausgabe.contains("Belegbar MCP (stdio)"), "{fehlerausgabe}");

    let antworten: Vec<Value> = stdout(&o).lines().map(|z| serde_json::from_str(z).expect("jede Zeile ist JSON")).collect();
    assert_eq!(antworten.len(), 6, "{antworten:#?}"); // keine Antwort auf die Benachrichtigung

    assert_eq!(antworten[0]["id"], 1);
    // 2025-03-26: Batches erlaubt (mit 2025-06-18 nicht mehr)
    assert_eq!(antworten[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(antworten[0]["result"]["serverInfo"]["name"], "belegbar");
    let anleitung = antworten[0]["result"]["instructions"].as_str().unwrap();
    assert!(anleitung.contains("git-Commit"), "{anleitung}");

    let namen: Vec<&str> =
        antworten[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(namen, [
        "status", "buchungen", "salden", "ustva", "ustva_buchen", "importieren", "import_vorschau", "belege_offen", "beleg_hinzufuegen", "beleg_zuordnen",
        "buchung_klaeren", "auslage_buchen", "git_status", "verlauf", "sync"
    ]);

    assert_eq!(antworten[2]["id"], 3);
    let status: Value = serde_json::from_str(antworten[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(status["buchungen"], 6);

    let git: Value = serde_json::from_str(antworten[3]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(git["aktiv"], true);
    assert_eq!(git["branch"], "main");

    let batch = antworten[4].as_array().unwrap();
    assert_eq!(batch[0]["result"], json!({}));
    let verlauf: Value = serde_json::from_str(batch[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(verlauf[0]["betreff"], "Anfang");

    assert_eq!(antworten[5]["error"]["code"], -32700);
}

#[test]
fn mcp_stdio_schreibt_mit_commit() {
    let u = Umgebung::neu("");
    let mut kind = mcp_prozess(&u.daten);
    let pdf = auszug_pdf(u.tmp.path(), 3);
    writeln!(
        kind.stdin.take().unwrap(),
        "{}",
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "importieren", "arguments": { "pfade": [pdf] } } })
    )
    .unwrap();
    let o = kind.wait_with_output().unwrap();
    let v: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(v["result"]["isError"], false, "{v}");
    let e: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(e["commit"]["nachricht"], "Import Kontoauszug 2026-03 (2 Buchungen)");
    assert_eq!(e["commit"]["hash"], head(&u.daten));
    assert_eq!(e["importiert"][0]["offen"], 1);
}

#[test]
fn import_mit_und_ohne_commit() {
    let u = Umgebung::neu("");
    let vorher = u.anzahl_commits();
    let pdf = auszug_pdf(u.tmp.path(), 3);
    let o = belegbar(&u.daten, &["--kein-commit", "import", pdf.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("importiert: journal/2026/2026-03.beancount (2 Buchungen, 1 ungeklärt)"), "{}", stdout(&o));
    assert!(stdout(&o).contains("nicht committet (--kein-commit)"));
    assert_eq!(u.anzahl_commits(), vorher);
    assert!(git(&u.daten, &["status", "--porcelain"]).contains("journal/"));

    // ohne --kein-commit wird die nun nicht committete Datei nicht überschrieben
    let o = belegbar(&u.daten, &["import", "--force", pdf.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("nicht committete Änderungen"));

    // aufräumen und regulär importieren
    git(&u.daten, &["clean", "-fdq"]);
    let o = belegbar(&u.daten, &["import", pdf.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let kurz = &head(&u.daten)[..7];
    assert!(stdout(&o).contains(&format!("Commit {kurz}: Import Kontoauszug 2026-03 (2 Buchungen)")), "{}", stdout(&o));
    assert_eq!(u.anzahl_commits(), vorher + 1);

    // UStVA per CLI
    let o = belegbar(&u.daten, &["ustva", "2026-Q1", "--buchen"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("UStVA Q1/2026 verbucht (Kz 66: 5,70 €)"), "{}", stdout(&o));
}

#[test]
fn git_befehle() {
    let u = Umgebung::neu("");
    let pdf = auszug_pdf(u.tmp.path(), 3);
    assert!(belegbar(&u.daten, &["import", pdf.to_str().unwrap()]).status.success());

    let o = belegbar(&u.daten, &["git", "status"]);
    let s = stdout(&o);
    assert!(o.status.success());
    assert!(s.contains("Branch:   main"), "{s}");
    assert!(s.contains("↑1 ↓0"), "{s}");
    assert!(s.contains("noch nie gefetcht"), "{s}");
    assert!(s.contains("unsigniert"), "{s}");

    let o = belegbar(&u.daten, &["verlauf", "-n", "1"]);
    let s = stdout(&o);
    assert!(s.contains("Import Kontoauszug 2026-03") && s.contains("journal/2026/2026-03.beancount"), "{s}");
    assert!(!s.contains("Anfang"), "{s}");

    let o = belegbar(&u.daten, &["sync"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("1 Commit(s) nach origin/main gepusht"), "{}", stdout(&o));
    assert_eq!(u.remote_main(), head(&u.daten));
    let s = stdout(&belegbar(&u.daten, &["git", "status"]));
    assert!(s.contains("↑0 ↓0  (Stand des letzten fetch 20"), "{s}");
}

#[test]
fn ohne_git_programm_klare_meldung() {
    let u = Umgebung::neu("");
    let o = Command::new(env!("CARGO_BIN_EXE_belegbar"))
        .arg("--daten")
        .arg(&u.daten)
        .args(["git", "status"])
        .env("BELEGBAR_GIT", "/gibt/es/nicht/git")
        .output()
        .unwrap();
    assert!(!o.status.success());
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(e.contains("git nicht gefunden"), "{e}");
}

#[test]
fn klaeren() {
    let u = Umgebung::neu("");
    let o = stdout(&belegbar(&u.daten, &["klaeren"]));
    let s = o.split_whitespace().next().unwrap().to_string();
    assert!(s.starts_with("2026-02-10/-3.00/"), "{o}");
    let o = stdout(&belegbar(&u.daten, &["klaeren", &s]));
    assert!(o.contains("6837  Expenses:Software"), "{o}");
    let o = belegbar(&u.daten, &["klaeren", &s, "--konto", "6837", "--ust", "19", "--nur-pruefen"]);
    assert!(stdout(&o).contains("0,48 €") && stdout(&o).contains("nichts geschrieben"), "{}", stdout(&o));
    let n = u.anzahl_commits();
    let pruefen = || belegbar(&u.daten, &["pruefen"]);
    assert!(!pruefen().status.success() && stdout(&pruefen()).contains("ungeklärt: 2026-02-10"));
    let o = belegbar(&u.daten, &["klaeren", &s, "--konto", "software-abos", "--text", "Lizenz", "--immer", "--auch-gleiche"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("mit „Muster Handel KG\" beginnt") && stdout(&o).contains("Commit "), "{}", stdout(&o));
    assert_eq!(u.anzahl_commits(), n + 1);
    assert!(pruefen().status.success());
    assert!(belegbar(&u.daten, &["klaeren", &s, "--zuruecksetzen"]).status.success());
    assert!(!pruefen().status.success());
    assert!(!belegbar(&u.daten, &["klaeren", &s, "--konto", "x", "--passt"]).status.success());
}
