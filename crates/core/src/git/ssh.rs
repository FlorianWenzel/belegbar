//! SSH-Schlüssel für Deploy-Keys und Commit-Signaturen (reines Rust, `ssh-key`).
//!
//! - [`schluessel_erzeugen`]: ed25519-Schlüsselpaar im OpenSSH-Format (privat mit Rechten 0600,
//!   öffentlich als `<datei>.pub`).
//! - [`signieren`]/[`pruefen`]: Signaturen im `sshsig`-Format mit Namensraum „git" – genau das,
//!   was `git` mit `gpg.format = ssh` erzeugt und prüft. GitHub/GitLab zeigen so signierte Commits
//!   als „Verified", sobald der öffentliche Schlüssel dort als *Signing Key* eingetragen ist.
//! - [`known_host_pruefen`]: Host-Schlüssel gegen eine known_hosts-Datei (trust on first use).

use crate::sprache::Text;
use crate::t;
use ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey, PublicKey, SshSig};
use std::path::Path;

/// Namensraum der git-Signaturen
pub const NAMENSRAUM: &str = "git";

/// Öffentlicher Schlüssel und Fingerabdruck
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Oeffentlich {
    /// eine Zeile im OpenSSH-Format, z. B. `ssh-ed25519 AAAA… belegbar@gerät`
    pub schluessel: String,
    /// `SHA256:…`
    pub fingerabdruck: String,
}

impl Oeffentlich {
    fn aus(k: &PublicKey) -> Result<Oeffentlich, Text> {
        Ok(Oeffentlich {
            schluessel: k.to_openssh().map_err(Text::roh)?,
            fingerabdruck: k.fingerprint(HashAlg::Sha256).to_string(),
        })
    }
}

/// Erzeugt ein neues ed25519-Schlüsselpaar unter `pfad` (privat) und `pfad.pub`.
pub fn schluessel_erzeugen(pfad: &Path, kommentar: &str) -> Result<Oeffentlich, Text> {
    let mut k = PrivateKey::random(&mut ssh_key::rand_core::OsRng, Algorithm::Ed25519).map_err(Text::roh)?;
    k.set_comment(kommentar);
    if let Some(d) = pfad.parent() {
        std::fs::create_dir_all(d).map_err(|e| Text::roh(format!("{}: {e}", d.display())))?;
    }
    let privat = k.to_openssh(LineEnding::LF).map_err(Text::roh)?;
    privat_schreiben(pfad, privat.as_bytes()).map_err(|e| Text::roh(format!("{}: {e}", pfad.display())))?;
    let o = Oeffentlich::aus(k.public_key())?;
    let pub_pfad = pfad.with_extension("pub");
    std::fs::write(&pub_pfad, format!("{}\n", o.schluessel)).map_err(|e| Text::roh(format!("{}: {e}", pub_pfad.display())))?;
    Ok(o)
}

#[cfg(unix)]
fn privat_schreiben(pfad: &Path, inhalt: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(pfad);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(pfad)?;
    f.write_all(inhalt)
}

#[cfg(not(unix))]
fn privat_schreiben(pfad: &Path, inhalt: &[u8]) -> std::io::Result<()> {
    std::fs::write(pfad, inhalt)
}

fn privat_lesen(pfad: &Path) -> Result<PrivateKey, Text> {
    let k = PrivateKey::read_openssh_file(pfad).map_err(|e| Text::roh(format!("{}: {e}", pfad.display())))?;
    if k.is_encrypted() {
        return Err(t!(
            "{}: Schlüssel ist passwortgeschützt – dafür ist ein Schlüssel ohne Passwort nötig",
            "{}: the key is protected with a password – Belegbar needs a key without a password",
            pfad.display()
        ));
    }
    Ok(k)
}

/// Öffentlicher Schlüssel und Fingerabdruck zu einem privaten Schlüssel (oder einer `.pub`-Datei).
pub fn oeffentlich(pfad: &Path) -> Result<Oeffentlich, Text> {
    if let Ok(t) = std::fs::read_to_string(pfad.with_extension("pub"))
        && let Ok(k) = PublicKey::from_openssh(t.trim())
    {
        return Oeffentlich::aus(&k);
    }
    Oeffentlich::aus(privat_lesen(pfad)?.public_key())
}

/// Signiert `daten` (Commit ohne `gpgsig`-Kopf) mit dem Schlüssel unter `pfad`; Ergebnis im
/// PEM-Format (`-----BEGIN SSH SIGNATURE-----`).
pub fn signieren(pfad: &Path, daten: &[u8]) -> Result<String, Text> {
    let k = privat_lesen(pfad)?;
    let sig = k.sign(NAMENSRAUM, HashAlg::Sha512, daten).map_err(Text::roh)?;
    sig.to_pem(LineEnding::LF).map_err(Text::roh)
}

/// Prüft eine SSH-Signatur und liefert den Status wie `git log --format=%G?`: `G` gültig und
/// Schlüssel vertraut, `U` gültig aber Schlüssel unbekannt, `B` ungültig, `E` nicht prüfbar.
pub fn pruefen(pem: &str, daten: &[u8], vertraut: &[PublicKey]) -> &'static str {
    let Ok(sig) = SshSig::from_pem(pem.trim()) else {
        return "E";
    };
    if sig.namespace() != NAMENSRAUM {
        return "B";
    }
    let schluessel = PublicKey::from(sig.public_key().clone());
    if schluessel.verify(NAMENSRAUM, daten, &sig).is_err() {
        return "B";
    }
    if vertraut.iter().any(|v| v.key_data() == schluessel.key_data()) { "G" } else { "U" }
}

/// Liest öffentliche Schlüssel aus einer `.pub`-Datei oder einer allowed_signers-Datei
/// (`<principals> [optionen] <typ> <base64> …`).
pub fn schluessel_lesen(pfad: &Path) -> Vec<PublicKey> {
    let Ok(text) = std::fs::read_to_string(pfad) else {
        return Vec::new();
    };
    let mut aus = Vec::new();
    for zeile in text.lines().map(str::trim).filter(|z| !z.is_empty() && !z.starts_with('#')) {
        let teile: Vec<&str> = zeile.split_whitespace().collect();
        // ab dem ersten Feld, das wie ein Schlüsseltyp aussieht
        if let Some(i) = teile.iter().position(|t| t.starts_with("ssh-") || t.starts_with("ecdsa-") || t.starts_with("sk-"))
            && let Some(b64) = teile.get(i + 1)
            && let Ok(k) = PublicKey::from_openssh(&format!("{} {b64}", teile[i]))
        {
            aus.push(k);
        }
    }
    aus
}

/// Ergebnis der Host-Schlüssel-Prüfung
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostPruefung {
    /// bekannt und gleich
    Bekannt,
    /// war unbekannt, wurde eingetragen
    Eingetragen,
    /// anderer Schlüssel als eingetragen – Verbindung ablehnen
    Geaendert,
}

/// Prüft den Host-Schlüssel (`schluessel` im SSH-Wire-Format) von `host` gegen `known_hosts`.
/// Unbekannte Hosts werden eingetragen (trust on first use), bei einem anderen Schlüssel
/// desselben Typs wird abgelehnt.
pub fn known_host_pruefen(known_hosts: &Path, host: &str, schluessel: &[u8]) -> Result<HostPruefung, Text> {
    let k = PublicKey::from_bytes(schluessel).map_err(|e| t!("Host-Schlüssel unlesbar: {e}", "can’t read the host key: {e}"))?;
    let text = std::fs::read_to_string(known_hosts).unwrap_or_default();
    let mut gleicher_typ_anders = false;
    for zeile in text.lines().map(str::trim).filter(|z| !z.is_empty() && !z.starts_with('#')) {
        let mut t = zeile.split_whitespace();
        let (Some(hosts), Some(typ), Some(b64)) = (t.next(), t.next(), t.next()) else { continue };
        if !hosts.split(',').any(|h| h == host) {
            continue;
        }
        let Ok(e) = PublicKey::from_openssh(&format!("{typ} {b64}")) else { continue };
        if e.key_data() == k.key_data() {
            return Ok(HostPruefung::Bekannt);
        }
        if e.algorithm() == k.algorithm() {
            gleicher_typ_anders = true;
        }
    }
    if gleicher_typ_anders {
        return Ok(HostPruefung::Geaendert);
    }
    let zeile = format!("{host} {}\n", k.to_openssh().map_err(Text::roh)?);
    if let Some(d) = known_hosts.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut neu = text;
    if !neu.is_empty() && !neu.ends_with('\n') {
        neu.push('\n');
    }
    neu.push_str(&zeile);
    std::fs::write(known_hosts, neu).map_err(|e| Text::roh(format!("{}: {e}", known_hosts.display())))?;
    Ok(HostPruefung::Eingetragen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erzeugen_signieren_pruefen() {
        let tmp = std::env::temp_dir().join(format!("belegbar-ssh-{}", std::process::id()));
        let pfad = tmp.join("id_ed25519");
        let o = schluessel_erzeugen(&pfad, "belegbar@test").unwrap();
        assert!(o.schluessel.starts_with("ssh-ed25519 ") && o.schluessel.ends_with(" belegbar@test"));
        assert!(o.fingerabdruck.starts_with("SHA256:"));
        assert_eq!(oeffentlich(&pfad).unwrap(), o);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&pfad).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let pem = signieren(&pfad, b"tree 123\n\nNachricht\n").unwrap();
        assert!(pem.starts_with("-----BEGIN SSH SIGNATURE-----"));
        let eigen = schluessel_lesen(&pfad.with_extension("pub"));
        assert_eq!(eigen.len(), 1);
        assert_eq!(pruefen(&pem, b"tree 123\n\nNachricht\n", &eigen), "G");
        assert_eq!(pruefen(&pem, b"tree 123\n\nNachricht\n", &[]), "U");
        assert_eq!(pruefen(&pem, b"tree 124\n\nNachricht\n", &eigen), "B");
        assert_eq!(pruefen("kaputt", b"", &eigen), "E");

        // known_hosts: erst eintragen, dann bekannt, anderer Schlüssel abgelehnt
        let kh = tmp.join("known_hosts");
        let wire = |k: &PublicKey| k.to_bytes().unwrap();
        let host_a = PrivateKey::random(&mut ssh_key::rand_core::OsRng, Algorithm::Ed25519).unwrap();
        let host_b = PrivateKey::random(&mut ssh_key::rand_core::OsRng, Algorithm::Ed25519).unwrap();
        assert_eq!(known_host_pruefen(&kh, "git.example.org", &wire(host_a.public_key())).unwrap(), HostPruefung::Eingetragen);
        assert_eq!(known_host_pruefen(&kh, "git.example.org", &wire(host_a.public_key())).unwrap(), HostPruefung::Bekannt);
        assert_eq!(known_host_pruefen(&kh, "git.example.org", &wire(host_b.public_key())).unwrap(), HostPruefung::Geaendert);
        assert_eq!(known_host_pruefen(&kh, "anderer.example.org", &wire(host_b.public_key())).unwrap(), HostPruefung::Eingetragen);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
