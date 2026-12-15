//! SSH mit einem echten Server und der eingebauten libgit2. Läuft nur mit gesetzten Variablen (CI):
//! `BELEGBAR_TEST_SSH_URL` und `BELEGBAR_TEST_SSH_KEY` (Inhalt eines ed25519-Schlüssels mit Lesezugriff).
//!
//! Lokale Test-Remotes decken das nicht ab: Auf Android und Windows scheiterte die Anmeldung schon an der
//! Krypto-Bibliothek, obwohl alle anderen Tests grün waren.
#![cfg(feature = "libgit2")]

use belegbar_core::git::{Backend, Git, GitKonfig, klonen};

#[test]
fn klonen_und_abgleichen_ueber_ssh() {
    let (Ok(url), Ok(key)) = (std::env::var("BELEGBAR_TEST_SSH_URL"), std::env::var("BELEGBAR_TEST_SSH_KEY")) else {
        eprintln!("übersprungen: BELEGBAR_TEST_SSH_URL/KEY nicht gesetzt");
        return;
    };
    if url.is_empty() || key.is_empty() {
        eprintln!("übersprungen: keine Zugangsdaten (z. B. Pull Request aus einem Fork)");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let schluessel = tmp.path().join("deploy");
    std::fs::write(&schluessel, format!("{}\n", key.replace("\r\n", "\n").trim_end())).unwrap();
    let k = GitKonfig {
        backend: Some(Backend::Libgit2),
        deploy_key: Some(schluessel.to_str().unwrap().into()),
        known_hosts: Some(tmp.path().join("known_hosts").to_str().unwrap().into()),
        ..Default::default()
    };
    let ziel = tmp.path().join("klon");
    klonen(&url, &ziel, &k).unwrap();
    assert!(ziel.join("main.beancount").is_file());
    // der Host-Schlüssel ist jetzt bekannt; erneuter Zugriff mit derselben Datei
    assert!(std::fs::read_to_string(tmp.path().join("known_hosts")).unwrap().contains("github.com"));
    Git::oeffnen(&ziel, &k).unwrap().unwrap().sync().unwrap();
}
