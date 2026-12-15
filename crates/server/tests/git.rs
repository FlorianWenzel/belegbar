//! git-Integration: Testrepositories mit einem lokalen Bare-Repository als Remote.
//! Die Repositories setzen `commit.gpgsign=false` lokal, damit keine Schlüssel nötig sind.
//! Jeder Test läuft zweimal: mit dem `git`-Programm (`cli::…`) und mit libgit2 (`libgit2::…`).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use belegbar_core::git::SyncAktion;
use belegbar_server::dienste;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use tower::ServiceExt;

mod gemeinsam;
use gemeinsam::*;

/// Geänderte Dateien eines Commits
fn dateien(dir: &Path, rev: &str) -> Vec<String> {
    let mut d: Vec<String> =
        git(dir, &["show", "--name-only", "--format=", rev]).lines().filter(|l| !l.is_empty()).map(String::from).collect();
    d.sort();
    d
}

fn anhaengen(datei: &Path, text: &str) {
    let mut t = std::fs::read_to_string(datei).unwrap_or_default();
    t.push_str(text);
    std::fs::write(datei, t).unwrap();
}

/// Erzeugt Auszüge der Monate (im Temp-Verzeichnis der Umgebung) für `dienste::importieren`.
fn pdfs(u: &Umgebung, monate: &[u32]) -> Vec<(PathBuf, String)> {
    monate
        .iter()
        .map(|m| {
            let p = auszug_pdf(u.tmp.path(), *m);
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            (p, name)
        })
        .collect()
}

// ---------------------------------------------------------------- Schreiben → Commit

fn import_ergibt_genau_einen_commit_mit_den_dateien() {
    let u = Umgebung::neu("");
    let vorher = u.anzahl_commits();
    // unabhängige Änderungen: geändert, neu und im Index – bleiben unberührt
    anhaengen(&u.daten.join("journal/2026/manuell.beancount"), "; von Hand\n");
    std::fs::write(u.daten.join("notiz.txt"), "privat\n").unwrap();
    anhaengen(&u.daten.join("konten.beancount"), "; vorgemerkt\n");
    git(&u.daten, &["add", "konten.beancount"]);

    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    let c = e.versioniert.commit.expect("Commit");
    assert_eq!(c.hash, head(&u.daten));
    assert_eq!(c.nachricht, "Import Kontoauszug 2026-03 (2 Buchungen)");
    assert!(e.versioniert.push_fehler.is_none());
    assert_eq!(u.anzahl_commits(), vorher + 1);
    assert_eq!(
        dateien(&u.daten, "HEAD"),
        ["belege/bank/2026/Kontoauszug_2026-03_FYRST.pdf", "journal/2026/2026-03.beancount"]
    );
    let nachricht = git(&u.daten, &["log", "-1", "--format=%B"]);
    assert!(nachricht.contains("- journal/2026/2026-03.beancount: 2 Buchungen, 1 ungeklärt"), "{nachricht}");
    assert!(nachricht.ends_with(&format!("Belegbar-Version: {}", env!("CARGO_PKG_VERSION"))), "{nachricht}");
    assert_eq!(git(&u.daten, &["log", "-1", "--format=%(trailers:key=Belegbar-Version,valueonly)"]), env!("CARGO_PKG_VERSION"));

    let status = git(&u.daten, &["status", "--porcelain"]);
    assert_eq!(status.lines().count(), 3, "{status}");
    assert!(status.contains("?? notiz.txt"), "{status}");
    assert!(status.contains("M  konten.beancount"), "{status}"); // weiterhin im Index
    assert!(status.contains("M journal/2026/manuell.beancount"), "{status}");
    assert!(std::fs::read_to_string(u.daten.join("journal/2026/manuell.beancount")).unwrap().ends_with("; von Hand\n"));
}

fn mehrere_auszuege_ein_commit() {
    let u = Umgebung::neu("");
    let vorher = u.anzahl_commits();
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[4, 3]), false, true).unwrap();
    assert_eq!(e.importiert.len(), 2);
    assert_eq!(e.versioniert.commit.unwrap().nachricht, "Import 2 Kontoauszüge 2026-03 bis 2026-04 (4 Buchungen)");
    assert_eq!(u.anzahl_commits(), vorher + 1);
    assert_eq!(dateien(&u.daten, "HEAD").len(), 4);
    assert_eq!(git(&u.daten, &["status", "--porcelain"]), "");

    // erneut: nichts geschrieben → kein Commit
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    assert!(e.importiert[0].uebersprungen);
    assert!(e.versioniert.commit.is_none());
    // force mit identischem Inhalt: nichts zu committen
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), true, true).unwrap();
    assert!(e.versioniert.commit.is_none());
    assert_eq!(u.anzahl_commits(), vorher + 1);
}

fn ustva_buchen_ergibt_commit() {
    let u = Umgebung::neu("");
    let g = dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap();
    assert!(g.ustva.gebucht);
    let c = g.versioniert.commit.unwrap();
    assert_eq!(c.nachricht, "UStVA Q1/2026 verbucht (Kz 66: 3,80 €)");
    assert_eq!(c.hash, head(&u.daten));
    assert_eq!(dateien(&u.daten, "HEAD"), ["journal/2026/ustva.beancount"]);
    assert_eq!(git(&u.daten, &["status", "--porcelain"]), "");
}

fn verweigert_bei_geaenderter_zieldatei() {
    let u = Umgebung::neu("");
    dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    let vorher = u.anzahl_commits();
    let ziel = u.daten.join("journal/2026/2026-03.beancount");
    anhaengen(&ziel, "; Korrektur von Hand\n");
    let inhalt = std::fs::read_to_string(&ziel).unwrap();
    let f = dienste::importieren(&u.daten, &pdfs(&u, &[3]), true, true).unwrap_err();
    assert_eq!(f.status, 409);
    assert!(f.meldung.contains("journal/2026/2026-03.beancount") && f.meldung.contains("nicht committete"), "{}", f.meldung);
    assert_eq!(std::fs::read_to_string(&ziel).unwrap(), inhalt);
    assert_eq!(u.anzahl_commits(), vorher);

    // UStVA: geänderte ustva.beancount
    anhaengen(&u.daten.join("journal/2026/ustva.beancount"), "; Notiz\n");
    git(&u.daten, &["checkout", "--", "journal/2026/2026-03.beancount"]);
    let f = dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap_err();
    assert_eq!(f.status, 409);
    assert!(f.meldung.contains("ustva.beancount"), "{}", f.meldung);
    assert!(!std::fs::read_to_string(u.daten.join("journal/2026/ustva.beancount")).unwrap().contains("ustva_abschluss"));

    // neue, nicht verfolgte Zieldatei zählt auch
    let u = Umgebung::neu("");
    std::fs::write(u.daten.join("journal/2026/2026-03.beancount"), "; schon angefangen\n").unwrap();
    let f = dienste::importieren(&u.daten, &pdfs(&u, &[3]), true, true).unwrap_err();
    assert_eq!(f.status, 409, "{}", f.meldung);
    assert!(!u.daten.join("belege/bank/2026/Kontoauszug_2026-03_FYRST.pdf").exists());
}

fn kein_commit_schreibt_nur() {
    let u = Umgebung::neu("");
    let vorher = u.anzahl_commits();
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, false).unwrap();
    assert!(e.versioniert.commit.is_none());
    assert_eq!(u.anzahl_commits(), vorher);
    assert!(u.daten.join("journal/2026/2026-03.beancount").is_file());
    assert!(git(&u.daten, &["status", "--porcelain"]).contains("journal/"));
}

fn auto_push_und_push_fehler() {
    let u = Umgebung::neu("\n[git]\nauto_push = true\n");
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    let c = e.versioniert.commit.unwrap();
    assert!(e.versioniert.push_fehler.is_none());
    assert_eq!(u.remote_main(), c.hash);

    // Remote nicht erreichbar: Commit bleibt, Fehler wird gemeldet
    git(&u.daten, &["remote", "set-url", "origin", u.tmp.path().join("gibt-es-nicht.git").to_str().unwrap()]);
    let g = dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap();
    let c = g.versioniert.commit.unwrap();
    assert_eq!(head(&u.daten), c.hash);
    assert!(g.versioniert.push_fehler.as_deref().unwrap().contains("git push"), "{:?}", g.versioniert.push_fehler);
}

fn deploy_key_wird_fuer_netzwerk_genutzt() {
    // Lokales Remote braucht kein SSH; der Schlüssel darf den Ablauf also nicht stören,
    // und die gebaute Umgebung wird im Modultest von belegbar-core geprüft.
    let u = Umgebung::neu("\n[git]\nauto_push = true\ndeploy_key = \"~/.ssh/gibt_es_nicht\"\n");
    let k = belegbar_core::Konfig::laden(&u.daten).unwrap();
    let g = belegbar_core::git::Git::oeffnen(&u.daten, &k.git).unwrap().unwrap();
    let home = belegbar_core::system::home().unwrap().display().to_string().replace('\\', "/");
    assert_eq!(
        g.netz_umgebung(),
        [("GIT_SSH_COMMAND".to_string(), format!("ssh -i {home}/.ssh/gibt_es_nicht -o IdentitiesOnly=yes"))]
    );
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    assert!(e.versioniert.push_fehler.is_none());
}

fn falscher_branch_wird_verweigert() {
    let u = Umgebung::neu("\n[git]\nbranch = \"main\"\n");
    git(&u.daten, &["checkout", "--quiet", "-b", "versuch"]);
    let f = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap_err();
    assert_eq!(f.status, 409);
    assert!(f.meldung.contains("„main\""), "{}", f.meldung);
    assert!(dienste::sync(&u.daten).is_err());
}

// ---------------------------------------------------------------- sync

fn sync_fast_forward_und_pruefung() {
    let u = Umgebung::neu("");
    let b = u.klon("rechner-b");
    anhaengen(&b.join("journal/2026/manuell.beancount"), "; von Rechner B\n");
    git(&b, &["commit", "--quiet", "-am", "B: Notiz"]);
    git(&b, &["push", "--quiet"]);
    // unabhängige Änderung in A stört den fast-forward nicht
    std::fs::write(u.daten.join("notiz.txt"), "x").unwrap();

    let s = dienste::sync(&u.daten).unwrap();
    assert_eq!(s.sync.aktion, SyncAktion::Vorgespult);
    assert_eq!((s.sync.geholt, s.sync.gepusht), (1, 0));
    let p = s.pruefung.expect("Prüfung nach dem Holen");
    assert_eq!(p.buchungen, 6);
    assert!(p.fehler.is_empty());
    assert_eq!(head(&u.daten), head(&b));

    let s = dienste::sync(&u.daten).unwrap();
    assert_eq!(s.sync.aktion, SyncAktion::Aktuell);
    assert!(s.pruefung.is_none());
}

fn sync_meldet_fehler_im_geholten_journal() {
    let u = Umgebung::neu("");
    let b = u.klon("rechner-b");
    anhaengen(
        &b.join("journal/2026/manuell.beancount"),
        "2026-05-01 * \"X\" \"kaputt\"\n  Expenses:Software  1.00 EUR\n  Assets:Bank:Giro  -2.00 EUR\n",
    );
    git(&b, &["commit", "--quiet", "-am", "B: kaputt"]);
    git(&b, &["push", "--quiet"]);
    let s = dienste::sync(&u.daten).unwrap();
    let p = s.pruefung.unwrap();
    assert_eq!(p.fehler.len(), 1);
    assert_eq!(p.fehler[0].datei, "journal/2026/manuell.beancount");
}

fn sync_pusht_wenn_nur_lokal_neu() {
    let u = Umgebung::neu("");
    let c = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap().versioniert.commit.unwrap();
    assert_ne!(u.remote_main(), c.hash);
    let st = dienste::git_status(&u.daten).unwrap();
    assert_eq!((st.ahead, st.behind), (Some(1), Some(0)));
    let s = dienste::sync(&u.daten).unwrap();
    assert_eq!(s.sync.aktion, SyncAktion::Gepusht);
    assert_eq!((s.sync.geholt, s.sync.gepusht), (0, 1));
    assert!(s.pruefung.is_none());
    assert_eq!(u.remote_main(), c.hash);
}

fn sync_rebase_bei_abweichung() {
    let u = Umgebung::neu("");
    let b = u.klon("rechner-b");
    anhaengen(&b.join("journal/2026/manuell.beancount"), "; von Rechner B\n");
    git(&b, &["commit", "--quiet", "-am", "B: Notiz"]);
    git(&b, &["push", "--quiet"]);
    let b_commit = head(&b);
    dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();

    let s = dienste::sync(&u.daten).unwrap();
    assert_eq!(s.sync.aktion, SyncAktion::Rebase);
    assert_eq!((s.sync.geholt, s.sync.gepusht), (1, 1));
    assert!(s.pruefung.unwrap().fehler.is_empty());
    assert_eq!(u.remote_main(), head(&u.daten));
    assert_eq!(git(&u.daten, &["rev-parse", "HEAD~1"]), b_commit);
    assert_eq!(git(&u.daten, &["log", "-1", "--format=%s"]), "Import Kontoauszug 2026-03 (2 Buchungen)");
}

fn sync_konflikt_wird_abgebrochen_und_gemeldet() {
    let u = Umgebung::neu("");
    let b = u.klon("rechner-b");
    std::fs::write(b.join("journal/2026/manuell.beancount"), "; Version B\n").unwrap();
    git(&b, &["commit", "--quiet", "-am", "B"]);
    git(&b, &["push", "--quiet"]);
    std::fs::write(u.daten.join("journal/2026/manuell.beancount"), "; Version A\n").unwrap();
    git(&u.daten, &["commit", "--quiet", "-am", "A"]);
    let a_vorher = head(&u.daten);
    let remote_vorher = u.remote_main();

    let f = dienste::sync(&u.daten).unwrap_err();
    assert_eq!(f.status, 409);
    assert!(f.meldung.contains("Konflikt") && f.meldung.contains("journal/2026/manuell.beancount"), "{}", f.meldung);
    assert_eq!(head(&u.daten), a_vorher);
    assert_eq!(u.remote_main(), remote_vorher);
    assert_eq!(git(&u.daten, &["status", "--porcelain"]), "");
    let git_dir = u.daten.join(".git");
    assert!(!git_dir.join("rebase-merge").exists() && !git_dir.join("rebase-apply").exists());
    assert_eq!(std::fs::read_to_string(u.daten.join("journal/2026/manuell.beancount")).unwrap(), "; Version A\n");
}

// ---------------------------------------------------------------- Status, Verlauf, REST

fn status_und_verlauf() {
    let u = Umgebung::neu("");
    dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    std::fs::write(u.daten.join("notiz.txt"), "x").unwrap();
    let s = dienste::git_status(&u.daten).unwrap();
    assert!(s.aktiv);
    if let Some(b) = backend() {
        assert_eq!(s.backend.map(|x| x.to_string()).as_deref(), Some(b));
    }
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!(s.remote.as_deref(), Some("origin"));
    assert_eq!(s.remote_url.as_deref(), u.remote.to_str());
    assert_eq!(s.geaendert.as_deref(), Some(&["notiz.txt".to_string()][..]));
    let l = s.letzter_commit.unwrap();
    assert_eq!(l.betreff, "Import Kontoauszug 2026-03 (2 Buchungen)");
    assert_eq!(l.signatur, "N");
    assert!(!l.signiert);
    assert_eq!(l.autor, "Test Person");

    let v = dienste::verlauf(&u.daten, 20).unwrap();
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].dateien.len(), 2);
    assert_eq!(v[1].betreff, "Anfang");
    assert_eq!(dienste::verlauf(&u.daten, 1).unwrap().len(), 1);
}

fn autor_aus_konfig() {
    let u = Umgebung::neu("\n[git]\nautor_name = \"Belegbar Bot\"\nautor_email = \"bot@example.org\"\n");
    dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap();
    assert_eq!(git(&u.daten, &["log", "-1", "--format=%an <%ae>"]), "Belegbar Bot <bot@example.org>");
}

fn ohne_repository() {
    let tmp = tempfile::tempdir().unwrap();
    kopieren(&testdaten(), tmp.path());
    let s = dienste::git_status(tmp.path()).unwrap();
    assert!(!s.aktiv);
    assert!(s.grund.unwrap().contains("kein"));
    assert!(dienste::sync(tmp.path()).is_err());
    let g = dienste::ustva_buchen(tmp.path(), 2026, 1, true).unwrap();
    assert!(g.versioniert.commit.is_none());

    // aktiv = true verlangt ein Repository
    anhaengen(&tmp.path().join("belegbar.toml"), "\n[git]\naktiv = true\n");
    let f = dienste::git_status(tmp.path()).unwrap_err();
    assert!(f.meldung.contains("kein git-Repository"), "{}", f.meldung);
}

fn abgeschaltet_trotz_repository() {
    let u = Umgebung::neu("\n[git]\naktiv = false\n");
    let vorher = u.anzahl_commits();
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    assert!(e.versioniert.commit.is_none());
    assert_eq!(u.anzahl_commits(), vorher);
    assert!(!dienste::git_status(&u.daten).unwrap().aktiv);
}

async fn rest(app: &axum::Router, methode: &str, uri: &str) -> (StatusCode, Value) {
    let r = app.clone().oneshot(Request::builder().method(methode).uri(uri).body(Body::empty()).unwrap()).await.unwrap();
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn rest_endpunkte() {
    let u = Umgebung::neu("");
    let app = belegbar_server::router(u.daten.clone(), u.daten.join("web-dist"));
    let (s, v) = rest(&app, "GET", "/api/git").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["aktiv"], true);
    assert_eq!(v["branch"], "main");
    assert_eq!((v["ahead"].as_u64(), v["behind"].as_u64()), (Some(0), Some(0)));

    let (s, v) = rest(&app, "POST", "/api/ustva/2026/1/buchen").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["gebucht"], true);
    assert_eq!(v["commit"]["nachricht"], "UStVA Q1/2026 verbucht (Kz 66: 3,80 €)");
    assert_eq!(v["commit"]["hash"], head(&u.daten));
    assert!(v.get("push_fehler").is_none());

    let (s, v) = rest(&app, "GET", "/api/verlauf?n=1").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["dateien"], serde_json::json!(["journal/2026/ustva.beancount"]));
    assert_eq!(v[0]["signiert"], false);

    let (s, v) = rest(&app, "POST", "/api/git/sync").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["aktion"], "gepusht");
    assert_eq!(v["gepusht"], 1);

    // MCP über HTTP: git_status, verlauf
    let body = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "verlauf", "arguments": { "n": 1 } } });
    let r = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let v: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(v["result"]["isError"], false);
    let liste: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(liste[0]["betreff"], "UStVA Q1/2026 verbucht (Kz 66: 3,80 €)");
}

async fn rest_ohne_git() {
    let tmp = tempfile::tempdir().unwrap();
    kopieren(&testdaten(), tmp.path());
    let app = belegbar_server::router(tmp.path().to_path_buf(), tmp.path().join("web-dist"));
    let (s, v) = rest(&app, "GET", "/api/git").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["aktiv"], false);
    let (s, _) = rest(&app, "POST", "/api/git/sync").await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, v) = rest(&app, "POST", "/api/ustva/2026/1/buchen").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["commit"], Value::Null);
}


// ---------------------------------------------------------------- Signatur, Klonen

/// Commits mit SSH-Signatur (Deploy-Key): git selbst muss sie mit allowed_signers als gültig
/// erkennen, Belegbar im Verlauf ebenso.
fn signierte_commits() {
    if Command::new("ssh-keygen").arg("-?").output().is_err() {
        eprintln!("ssh-keygen fehlt – übersprungen");
        return;
    }
    let u = Umgebung::neu("");
    let schluessel = u.tmp.path().join("schluessel/id_ed25519");
    let o = belegbar_core::git::ssh::schluessel_erzeugen(&schluessel, "belegbar@test").unwrap();
    let lokal = belegbar_core::git::GitLokal {
        backend: backend().map(|b| if b == "cli" { belegbar_core::git::Backend::Cli } else { belegbar_core::git::Backend::Libgit2 }),
        deploy_key: Some(schluessel.to_string_lossy().into()),
        signieren: Some(true),
        ..Default::default()
    };
    lokal.speichern(&u.daten).unwrap();
    let c = dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap().versioniert.commit.unwrap();
    let erlaubt = u.tmp.path().join("allowed_signers");
    std::fs::write(&erlaubt, format!("test@example.org {}\n", o.schluessel)).unwrap();
    let erlaubt_opt = format!("gpg.ssh.allowedSignersFile={}", erlaubt.display());
    assert_eq!(git(&u.daten, &["-c", &erlaubt_opt, "log", "-1", "--format=%G?", &c.hash]), "G");
    let v = dienste::verlauf(&u.daten, 2).unwrap();
    assert!(v[0].signiert && v[0].signatur_gueltig, "{:?}", v[0]);
    assert!(!v[1].signiert);
    if backend() == Some("libgit2") {
        // eigener Schlüssel gilt als vertraut
        assert_eq!(v[0].signatur, "G");
    }
}

/// Klonen (wie die App bei der Einrichtung), dann Import und Sync aus dem Klon.
fn klonen_und_sync() {
    let u = Umgebung::neu("");
    let ziel = u.tmp.path().join("klon");
    let k = belegbar_core::git::GitKonfig {
        backend: backend().map(|b| if b == "cli" { belegbar_core::git::Backend::Cli } else { belegbar_core::git::Backend::Libgit2 }),
        ..Default::default()
    };
    belegbar_core::git::klonen(u.remote.to_str().unwrap(), &ziel, &k).unwrap();
    assert!(ziel.join("main.beancount").is_file());
    einrichten(&ziel);
    belegbar_core::git::GitLokal { backend: k.backend, auto_push: Some(true), ..Default::default() }.speichern(&ziel).unwrap();
    let e = dienste::importieren(&ziel, &pdfs(&u, &[3]), false, true).unwrap();
    assert!(e.versioniert.push_fehler.is_none());
    assert_eq!(u.remote_main(), e.versioniert.commit.unwrap().hash);
    assert_eq!(dienste::sync(&u.daten).unwrap().sync.aktion, SyncAktion::Vorgespult);
}

/// Leeres Remote klonen (neues Datenverzeichnis), dann erster Commit und Sync legt den Branch an.
fn leeres_remote_klonen() {
    let tmp = tempfile::tempdir().unwrap();
    let remote = tmp.path().join("leer.git");
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--quiet", "--bare", "-b", "main"]);
    let ziel = tmp.path().join("klon");
    let k = belegbar_core::git::GitKonfig {
        backend: backend().map(|b| if b == "cli" { belegbar_core::git::Backend::Cli } else { belegbar_core::git::Backend::Libgit2 }),
        ..Default::default()
    };
    belegbar_core::git::klonen(remote.to_str().unwrap(), &ziel, &k).unwrap();
    einrichten(&ziel);
    belegbar_core::git::GitLokal { backend: k.backend, ..Default::default() }.speichern(&ziel).unwrap();
    assert_eq!(dienste::sync(&ziel).unwrap().sync.aktion, SyncAktion::Aktuell);
    kopieren(&testdaten(), &ziel);
    git(&ziel, &["add", "-A"]);
    git(&ziel, &["commit", "--quiet", "-m", "Anfang"]);
    let s = dienste::sync(&ziel).unwrap();
    assert_eq!(s.sync.aktion, SyncAktion::Gepusht);
    assert_eq!(git(&remote, &["rev-parse", "main"]), head(&ziel));
}

// ---------------------------------------------------------------- Review-Befunde

fn d(j: i32, m: u32, t: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(j, m, t).unwrap()
}

/// Zwei Auszüge im selben Monat (01.–15.03. und 16.–31.03.) und einer, der sich überschneidet.
fn zwei_auszuege_im_monat(u: &Umgebung) -> [(PathBuf, String); 3] {
    let dir = u.tmp.path();
    let a = auszug_pdf_frei(dir, "a.pdf", d(2026, 3, 1), d(2026, 3, 15), 96820, &[(d(2026, 3, 5), -1190, "Muster Handel KG", "Bestellung 1")]);
    let b = auszug_pdf_frei(dir, "b.pdf", d(2026, 3, 16), d(2026, 3, 31), 95630, &[(d(2026, 3, 20), -300, "Muster Handel KG", "Bestellung 2")]);
    let c = auszug_pdf_frei(dir, "c.pdf", d(2026, 3, 10), d(2026, 3, 20), 95630, &[(d(2026, 3, 12), -100, "Muster Handel KG", "Bestellung 3")]);
    [(a, "a.pdf".into()), (b, "b.pdf".into()), (c, "c.pdf".into())]
}

fn zweiter_auszug_im_selben_monat() {
    let u = Umgebung::neu("");
    let [a, b, c] = zwei_auszuege_im_monat(&u);
    let e = dienste::importieren(&u.daten, std::slice::from_ref(&a), false, true).unwrap();
    assert_eq!(e.importiert[0].datei, "journal/2026/2026-03.beancount");
    assert_eq!(e.importiert[0].beleg, "belege/bank/2026/Kontoauszug_2026-03_FYRST.pdf");

    // zweiter Auszug desselben Monats: eigene Datei und eigenes PDF, nicht übersprungen
    let e = dienste::importieren(&u.daten, std::slice::from_ref(&b), false, true).unwrap();
    let i = &e.importiert[0];
    assert!(!i.uebersprungen);
    assert_eq!(i.datei, "journal/2026/2026-03-b.beancount");
    assert_eq!(i.beleg, "belege/bank/2026/Kontoauszug_2026-03-16_bis_2026-03-31_FYRST.pdf");
    assert_eq!(dateien(&u.daten, "HEAD"), [i.beleg.as_str(), i.datei.as_str()]);
    let st = dienste::status(&u.daten).unwrap();
    assert!(st.fehler.is_empty(), "{:?}", st.fehler);
    assert_eq!(st.buchungen, 6 + 2);
    let text = std::fs::read_to_string(u.daten.join(&i.datei)).unwrap();
    assert!(text.starts_with("; FYRST-Kontoauszug 16.03.2026–31.03.2026\n; Quelle: belege/bank/2026/Kontoauszug_2026-03-16_bis_2026-03-31_FYRST.pdf\n"), "{text}");

    // derselbe Auszug noch einmal: übersprungen, gleich welcher
    for p in [&a, &b] {
        let e = dienste::importieren(&u.daten, std::slice::from_ref(p), false, true).unwrap();
        assert!(e.importiert[0].uebersprungen && e.versioniert.commit.is_none());
    }
    // force ersetzt genau diesen Auszug samt PDF
    let erster = std::fs::read(u.daten.join("journal/2026/2026-03.beancount")).unwrap();
    std::fs::write(u.daten.join("belege/bank/2026/Kontoauszug_2026-03-16_bis_2026-03-31_FYRST.pdf"), b"kaputt").unwrap();
    git(&u.daten, &["commit", "--quiet", "-am", "PDF beschädigt"]);
    let e = dienste::importieren(&u.daten, std::slice::from_ref(&b), true, true).unwrap();
    assert_eq!(e.importiert[0].datei, "journal/2026/2026-03-b.beancount");
    assert_eq!(dateien(&u.daten, "HEAD"), ["belege/bank/2026/Kontoauszug_2026-03-16_bis_2026-03-31_FYRST.pdf"]);
    assert_eq!(std::fs::read(u.daten.join("journal/2026/2026-03.beancount")).unwrap(), erster);
    assert_eq!(std::fs::read(u.daten.join(&e.importiert[0].beleg)).unwrap(), std::fs::read(&b.0).unwrap());

    // überschneidender Zeitraum → Fehler, nichts geschrieben
    let vorher = u.anzahl_commits();
    let f = dienste::importieren(&u.daten, std::slice::from_ref(&c), false, true).unwrap_err();
    assert_eq!(f.status, 400);
    assert!(f.meldung.contains("überschneidet"), "{}", f.meldung);
    assert_eq!(u.anzahl_commits(), vorher);

    // beide in einem Import
    let u = Umgebung::neu("");
    let [a, b, _] = zwei_auszuege_im_monat(&u);
    let e = dienste::importieren(&u.daten, &[a.clone(), b, a], false, true).unwrap();
    let namen: Vec<(&str, bool)> = e.importiert.iter().map(|i| (i.datei.as_str(), i.uebersprungen)).collect();
    assert_eq!(namen, [("journal/2026/2026-03.beancount", false), ("journal/2026/2026-03-b.beancount", false), ("journal/2026/2026-03.beancount", true)]);
    assert_eq!(dateien(&u.daten, "HEAD").len(), 4);
}

/// Commit schlägt fehl (Signieren unmöglich): Dateien und Index wie vorher, Wiederholung klappt.
fn fehlgeschlagener_commit_wird_zurueckgenommen() {
    let u = Umgebung::neu("");
    if backend() == Some("libgit2") {
        std::fs::write(u.daten.join(".git/belegbar-lokal.toml"), "[git]\nbackend = \"libgit2\"\nsignieren = true\n").unwrap();
    } else {
        git(&u.daten, &["config", "commit.gpgsign", "true"]);
        git(&u.daten, &["config", "gpg.format", "openpgp"]);
        git(&u.daten, &["config", "gpg.program", "false"]);
    }
    let vorher = u.anzahl_commits();
    let ustva_vorher = std::fs::read(u.daten.join("journal/2026/ustva.beancount")).unwrap();

    let f = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap_err();
    assert!(f.meldung.contains("Commit fehlgeschlagen") && f.meldung.contains("vorherigen Zustand"), "{}", f.meldung);
    assert!(!u.daten.join("journal/2026/2026-03.beancount").exists());
    assert!(!u.daten.join("belege/bank/2026/Kontoauszug_2026-03_FYRST.pdf").exists());
    assert_eq!(git(&u.daten, &["status", "--porcelain"]), "");

    let f = dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap_err();
    assert!(f.meldung.contains("Commit fehlgeschlagen"), "{}", f.meldung);
    assert_eq!(std::fs::read(u.daten.join("journal/2026/ustva.beancount")).unwrap(), ustva_vorher);
    assert_eq!(git(&u.daten, &["status", "--porcelain"]), "");
    assert_eq!(u.anzahl_commits(), vorher);

    // Signieren repariert: die Wiederholung schreibt und committet (statt „übersprungen")
    if backend() == Some("libgit2") {
        std::fs::write(u.daten.join(".git/belegbar-lokal.toml"), "[git]\nbackend = \"libgit2\"\n").unwrap();
    } else {
        git(&u.daten, &["config", "commit.gpgsign", "false"]);
    }
    let e = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap();
    assert!(!e.importiert[0].uebersprungen);
    assert_eq!(dateien(&u.daten, "HEAD"), ["belege/bank/2026/Kontoauszug_2026-03_FYRST.pdf", "journal/2026/2026-03.beancount"]);
    assert!(dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap().versioniert.commit.is_some());
}

/// Regression (v0.1.0): Mit `force` und dem bereits abgelegten PDF als Quelle wurde die Datei auf
/// sich selbst kopiert und dabei auf 0 Bytes gekürzt.
fn force_mit_abgelegtem_pdf_leert_es_nicht() {
    let u = Umgebung::neu("");
    let quelle = pdfs(&u, &[3]);
    let e = dienste::importieren(&u.daten, &quelle, false, true).unwrap();
    let abgelegt = u.daten.join(&e.importiert[0].beleg);
    let inhalt = std::fs::read(&abgelegt).unwrap();
    assert!(!inhalt.is_empty());

    let vorher = u.anzahl_commits();
    let e = dienste::importieren(&u.daten, &[(abgelegt.clone(), "x.pdf".into())], true, true).unwrap();
    assert_eq!(std::fs::read(&abgelegt).unwrap(), inhalt);
    assert!(e.versioniert.commit.is_none(), "nichts geändert, also kein Commit");
    assert_eq!(u.anzahl_commits(), vorher);
}

/// Detached HEAD: Status warnt, Schreiben wird verweigert (auch ohne `[git] branch`).
fn detached_head_verweigert_schreiben() {
    let u = Umgebung::neu("");
    git(&u.daten, &["checkout", "--quiet", "--detach"]);
    let s = dienste::git_status(&u.daten).unwrap();
    assert!(s.warnung.as_deref().is_some_and(|w| w.contains("detached HEAD")), "{:?}", s.warnung);
    let vorher = u.anzahl_commits();
    let f = dienste::importieren(&u.daten, &pdfs(&u, &[3]), false, true).unwrap_err();
    assert_eq!(f.status, 409);
    assert!(f.meldung.contains("detached HEAD"), "{}", f.meldung);
    assert!(!u.daten.join("journal/2026/2026-03.beancount").exists());
    assert_eq!(dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap_err().status, 409);
    assert_eq!(u.anzahl_commits(), vorher);
    git(&u.daten, &["checkout", "--quiet", "main"]);
    assert!(dienste::git_status(&u.daten).unwrap().warnung.is_none());
}

/// Rechnung des Quartals nach der UStVA-Abschlussbuchung: Nachtrag, Warnung, Korrekturbuchung.
fn ustva_nachtrag_nach_abschluss() {
    let u = Umgebung::neu("");
    dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap();
    assert!(dienste::status(&u.daten).unwrap().warnungen.is_empty());
    anhaengen(
        &u.daten.join("journal/2026/manuell.beancount"),
        "\n2026-03-20 * \"Software AG\" \"Rechnung nachgereicht\"\n  Expenses:Software  10.00 EUR\n  Assets:Vorsteuer:Satz19  1.90 EUR\n  Assets:Bank:Giro  -11.90 EUR\n",
    );
    git(&u.daten, &["commit", "--quiet", "-am", "nachgereicht"]);
    let v = dienste::ustva(&u.daten, 2026, 1).unwrap();
    assert!(v.gebucht);
    assert_eq!((v.kz66.to_string(), v.nachtrag.to_string()), ("5.70".into(), "-1.90".into()));
    let w = dienste::status(&u.daten).unwrap().warnungen;
    assert!(w.len() == 1 && w[0].contains("2026-Q1") && w[0].contains("-1,90"), "{w:?}");

    let g = dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap();
    assert_eq!(g.versioniert.commit.unwrap().nachricht, "UStVA Q1/2026 Korrektur verbucht (Nachtrag Kz 83: -1,90 €)");
    assert!(g.ustva.nachtrag.is_zero() && g.ustva.korrekturen == 1);
    let text = std::fs::read_to_string(u.daten.join("journal/2026/ustva.beancount")).unwrap();
    assert!(text.contains("\"UStVA Q1/2026 — Korrektur\"\n  ustva_abschluss: \"2026-Q1\"\n  ustva_korrektur: \"1\"\n"), "{text}");
    let st = dienste::status(&u.daten).unwrap();
    assert!(st.fehler.is_empty() && st.warnungen.is_empty(), "{:?} {:?}", st.fehler, st.warnungen);
    assert_eq!(dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap_err().status, 409);
}

// ---------------------------------------------------------------- beide Umsetzungen

macro_rules! fuer_beide {
    ($modul:ident, $backend:literal) => {
        mod $modul {
            #[test]
            fn zweiter_auszug_im_selben_monat() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::zweiter_auszug_im_selben_monat()
            }
            #[test]
            fn fehlgeschlagener_commit_wird_zurueckgenommen() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::fehlgeschlagener_commit_wird_zurueckgenommen()
            }
            #[test]
            fn force_mit_abgelegtem_pdf_leert_es_nicht() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::force_mit_abgelegtem_pdf_leert_es_nicht()
            }
            #[test]
            fn detached_head_verweigert_schreiben() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::detached_head_verweigert_schreiben()
            }
            #[test]
            fn ustva_nachtrag_nach_abschluss() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::ustva_nachtrag_nach_abschluss()
            }
            #[test]
            fn leeres_remote_klonen() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::leeres_remote_klonen()
            }
            #[test]
            fn klonen_und_sync() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::klonen_und_sync()
            }
            #[test]
            fn signierte_commits() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::signierte_commits()
            }
            #[test]
            fn import_ergibt_genau_einen_commit_mit_den_dateien() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::import_ergibt_genau_einen_commit_mit_den_dateien()
            }
            #[test]
            fn mehrere_auszuege_ein_commit() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::mehrere_auszuege_ein_commit()
            }
            #[test]
            fn ustva_buchen_ergibt_commit() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::ustva_buchen_ergibt_commit()
            }
            #[test]
            fn verweigert_bei_geaenderter_zieldatei() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::verweigert_bei_geaenderter_zieldatei()
            }
            #[test]
            fn kein_commit_schreibt_nur() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::kein_commit_schreibt_nur()
            }
            #[test]
            fn auto_push_und_push_fehler() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::auto_push_und_push_fehler()
            }
            #[test]
            fn deploy_key_wird_fuer_netzwerk_genutzt() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::deploy_key_wird_fuer_netzwerk_genutzt()
            }
            #[test]
            fn falscher_branch_wird_verweigert() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::falscher_branch_wird_verweigert()
            }
            #[test]
            fn sync_fast_forward_und_pruefung() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::sync_fast_forward_und_pruefung()
            }
            #[test]
            fn sync_meldet_fehler_im_geholten_journal() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::sync_meldet_fehler_im_geholten_journal()
            }
            #[test]
            fn sync_pusht_wenn_nur_lokal_neu() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::sync_pusht_wenn_nur_lokal_neu()
            }
            #[test]
            fn sync_rebase_bei_abweichung() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::sync_rebase_bei_abweichung()
            }
            #[test]
            fn sync_konflikt_wird_abgebrochen_und_gemeldet() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::sync_konflikt_wird_abgebrochen_und_gemeldet()
            }
            #[test]
            fn status_und_verlauf() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::status_und_verlauf()
            }
            #[test]
            fn autor_aus_konfig() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::autor_aus_konfig()
            }
            #[test]
            fn ohne_repository() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::ohne_repository()
            }
            #[test]
            fn abgeschaltet_trotz_repository() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::abgeschaltet_trotz_repository()
            }
            #[tokio::test]
            async fn rest_endpunkte() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::rest_endpunkte().await
            }
            #[tokio::test]
            async fn rest_ohne_git() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::rest_ohne_git().await
            }
        }
    };
}

fuer_beide!(cli, "cli");
fuer_beide!(libgit2, "libgit2");
