//! Umsetzung über das `git`-Programm des Systems (Standard auf dem Desktop).

use crate::sprache::{Text, programm_umgebung};
use crate::system::befehl;
use super::{CommitInfo, GitErgebnis, GitFehler, GitKonfig, Umsetzung};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::SystemTime;

/// Umgebungsvariable mit dem git-Programm (Standard: `git` aus dem PATH)
pub const PROGRAMM_UMGEBUNG: &str = "BELEGBAR_GIT";

/// Lässt sich git starten? Wird einmal je Prozess geprüft; ein ausdrücklich gesetztes `BELEGBAR_GIT` gilt
/// immer als vorhanden, damit ein falscher Pfad gemeldet und nicht übergangen wird.
pub(crate) fn installiert() -> bool {
    static DA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    std::env::var_os(PROGRAMM_UMGEBUNG).is_some()
        || *DA.get_or_init(|| befehl("git").arg("--version").stdin(Stdio::null()).output().is_ok())
}

fn programm() -> String {
    std::env::var(PROGRAMM_UMGEBUNG).ok().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| "git".into())
}

/// Text in einfachen Anführungszeichen für die Shell (GIT_SSH_COMMAND wird von einer Shell gelesen).
fn shell_zitat(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+@%=:,".contains(&b)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Ausgabe von git, in der Sprache des Systems oder der Anfrage (siehe [`crate::sprache::mit_programmen_in`])
fn ausgabe_text(o: &Output) -> Text {
    let fehler = String::from_utf8_lossy(&o.stderr).trim().to_string();
    Text::roh(if fehler.is_empty() { String::from_utf8_lossy(&o.stdout).trim().to_string() } else { fehler })
}

/// Pfad für ssh: unter Windows mit `/`, das versteht ssh dort ebenso und die Shell deutet es nicht um.
pub(crate) fn ssh_pfad(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() }
}

/// Umgebungsvariablen für Netzwerkzugriffe: mit `deploy_key` ein passendes `GIT_SSH_COMMAND`,
/// damit nur dieser Schlüssel benutzt wird; mit `known_hosts` diese Datei (neue Hosts werden
/// eingetragen, geänderte Schlüssel abgelehnt).
pub(crate) fn netz_umgebung(k: &GitKonfig, basis: &Path) -> Vec<(String, String)> {
    let mut ssh = Vec::new();
    if let Some(p) = k.deploy_key_pfad(basis) {
        ssh.push(format!("-i {} -o IdentitiesOnly=yes", shell_zitat(&ssh_pfad(&p))));
    }
    if let Some(p) = k.known_hosts_pfad(basis) {
        ssh.push(format!(
            "-o UserKnownHostsFile={} -o StrictHostKeyChecking=accept-new",
            shell_zitat(&ssh_pfad(&p))
        ));
    }
    if ssh.is_empty() { Vec::new() } else { vec![("GIT_SSH_COMMAND".into(), format!("ssh {}", ssh.join(" ")))] }
}

/// `-c`-Optionen für git: Autor und Signatur laut Konfiguration.
fn konfig_optionen(k: &GitKonfig, basis: &Path) -> Vec<String> {
    let mut o = Vec::new();
    if let Some(n) = k.autor_name.as_deref().filter(|n| !n.is_empty()) {
        o.push(format!("user.name={n}"));
    }
    if let Some(m) = k.autor_email.as_deref().filter(|m| !m.is_empty()) {
        o.push(format!("user.email={m}"));
    }
    match k.signieren {
        Some(true) => {
            o.push("commit.gpgsign=true".into());
            if let Some(s) = k.signatur_key_pfad(basis) {
                o.push("gpg.format=ssh".into());
                o.push(format!("user.signingkey={}", s.display()));
            }
        }
        Some(false) => o.push("commit.gpgsign=false".into()),
        None => {}
    }
    o
}

pub(crate) fn klonen(url: &str, ziel: &Path, k: &GitKonfig) -> GitErgebnis<()> {
    let basis = ziel.parent().unwrap_or(Path::new("."));
    let o = befehl(&programm())
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(programm_umgebung())
        .envs(netz_umgebung(k, basis))
        .args(["clone", "--quiet", "--", url])
        .arg(ziel)
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GitFehler::NichtInstalliert(programm())
            } else {
                GitFehler::befehl("git clone", Text::roh(e))
            }
        })?;
    if !o.status.success() {
        return Err(GitFehler::befehl("git clone", ausgabe_text(&o)));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct CliGit {
    /// Datenverzeichnis; alle Befehle laufen hier
    verzeichnis: PathBuf,
    konfig: GitKonfig,
}

impl CliGit {
    pub(crate) fn oeffnen(daten: &Path, k: &GitKonfig) -> GitErgebnis<CliGit> {
        let git = CliGit { verzeichnis: daten.to_path_buf(), konfig: k.clone() };
        git.lauf(&["rev-parse", "--show-toplevel"]).map_err(|e| match e {
            GitFehler::Befehl { .. } => GitFehler::KeinRepo(daten.to_path_buf()),
            e => e,
        })?;
        Ok(git)
    }

    fn befehl(&self, args: &[&str], netz: bool) -> Command {
        let mut c = befehl(&programm());
        c.current_dir(&self.verzeichnis)
            .stdin(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .envs(programm_umgebung())
            .args(["-c", "core.quotepath=off"]);
        for o in konfig_optionen(&self.konfig, &self.verzeichnis) {
            c.arg("-c").arg(o);
        }
        if netz {
            c.envs(netz_umgebung(&self.konfig, &self.verzeichnis));
        }
        c.args(args);
        c
    }

    fn ausfuehren(&self, args: &[&str], netz: bool) -> GitErgebnis<Output> {
        self.befehl(args, netz).output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GitFehler::NichtInstalliert(programm())
            } else {
                GitFehler::befehl(format!("git {}", args.join(" ")), Text::roh(e))
            }
        })
    }

    /// Führt git aus; Fehler bei Exit-Code ≠ 0. Liefert stdout.
    fn lauf_mit(&self, args: &[&str], netz: bool) -> GitErgebnis<String> {
        let o = self.ausfuehren(args, netz)?;
        if !o.status.success() {
            return Err(GitFehler::befehl(format!("git {}", args.join(" ")), ausgabe_text(&o)));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    fn lauf(&self, args: &[&str]) -> GitErgebnis<String> {
        self.lauf_mit(args, false)
    }

    /// Wie `lauf`, aber Exit-Code ≠ 0 ergibt `None` (für Abfragen wie `rev-parse --verify`).
    fn versuch(&self, args: &[&str]) -> GitErgebnis<Option<String>> {
        let o = self.ausfuehren(args, false)?;
        Ok(o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string()))
    }
}

impl Umsetzung for CliGit {
    fn aktueller_branch(&self) -> GitErgebnis<Option<String>> {
        Ok(self.versuch(&["symbolic-ref", "--short", "-q", "HEAD"])?.filter(|b| !b.is_empty()))
    }

    fn geaenderte(&self, pfade: &[&str], unversioniert: bool) -> GitErgebnis<Vec<String>> {
        let mut args = vec!["status", "--porcelain=v1", "-z"];
        if !unversioniert {
            args.push("--untracked-files=no");
        }
        if !pfade.is_empty() {
            args.push("--");
            args.extend_from_slice(pfade);
        }
        let aus = self.lauf(&args)?;
        let mut dateien = Vec::new();
        let mut teile = aus.split('\0').filter(|t| !t.is_empty());
        while let Some(eintrag) = teile.next() {
            let (xy, pfad) = eintrag.split_at(eintrag.len().min(3));
            dateien.push(pfad.to_string());
            // Umbenennung/Kopie: danach folgt der alte Pfad
            if xy.starts_with('R') || xy.starts_with('C') {
                teile.next();
            }
        }
        Ok(dateien)
    }

    fn commit(&self, pfade: &[&str], absaetze: &[&str]) -> GitErgebnis<Option<String>> {
        let mut args = vec!["add", "--"];
        args.extend_from_slice(pfade);
        self.lauf(&args)?;
        let mut args = vec!["diff", "--cached", "--quiet", "--"];
        args.extend_from_slice(pfade);
        if self.versuch(&args)?.is_some() {
            return Ok(None); // keine Änderung
        }
        let mut args = vec!["commit", "--quiet"];
        for a in absaetze {
            args.extend_from_slice(&["-m", a]);
        }
        args.extend_from_slice(&["--only", "--"]);
        args.extend_from_slice(pfade);
        self.lauf(&args)?;
        Ok(Some(self.lauf(&["rev-parse", "HEAD"])?.trim().to_string()))
    }

    fn index_zuruecksetzen(&self, pfade: &[&str]) -> GitErgebnis<()> {
        let mut args = if self.hat_commits()? { vec!["reset", "--quiet", "--"] } else { vec!["rm", "--cached", "--quiet", "--ignore-unmatch", "--"] };
        args.extend_from_slice(pfade);
        self.lauf(&args)?;
        Ok(())
    }

    fn remote_url(&self, remote: &str) -> GitErgebnis<Option<String>> {
        self.versuch(&["remote", "get-url", remote])
    }

    fn push(&self, remote: &str, branch: &str) -> GitErgebnis<()> {
        self.lauf_mit(&["push", "--quiet", remote, &format!("HEAD:refs/heads/{branch}")], true)?;
        Ok(())
    }

    fn fetch(&self, remote: &str) -> GitErgebnis<()> {
        self.lauf_mit(&["fetch", "--quiet", "--prune", remote], true)?;
        Ok(())
    }

    fn hat_commits(&self) -> GitErgebnis<bool> {
        self.ref_vorhanden("HEAD")
    }

    fn ref_vorhanden(&self, name: &str) -> GitErgebnis<bool> {
        Ok(self.versuch(&["rev-parse", "--verify", "-q", name])?.is_some())
    }

    fn anzahl_commits(&self) -> GitErgebnis<u32> {
        Ok(self.lauf(&["rev-list", "--count", "HEAD"])?.trim().parse().unwrap_or(0))
    }

    fn abstand(&self, upstream: &str) -> GitErgebnis<Option<(u32, u32)>> {
        if !self.ref_vorhanden(upstream)? || !self.hat_commits()? {
            return Ok(None);
        }
        let aus = self.lauf(&["rev-list", "--left-right", "--count", &format!("HEAD...{upstream}")])?;
        let mut z = aus.split_whitespace().map(|t| t.parse::<u32>().unwrap_or(0));
        Ok(Some((z.next().unwrap_or(0), z.next().unwrap_or(0))))
    }

    fn letzter_fetch(&self) -> GitErgebnis<Option<SystemTime>> {
        let git_dir = self.lauf(&["rev-parse", "--absolute-git-dir"])?;
        Ok(std::fs::metadata(Path::new(git_dir.trim()).join("FETCH_HEAD")).and_then(|m| m.modified()).ok())
    }

    fn verlauf(&self, n: usize) -> GitErgebnis<Vec<CommitInfo>> {
        let anzahl = format!("-n{n}");
        // Ohne allowedSignersFile meldet git SSH-signierte Commits als unsigniert (`N`). Mit einer leeren
        // Liste prüft es die Signatur und meldet `U` (gültig, Schlüssel nicht als vertraut eingetragen).
        let liste_fehlt = !self.ausfuehren(&["config", "--get", "gpg.ssh.allowedSignersFile"], false)?.status.success();
        let leere_liste: &[&str] = if liste_fehlt { &["-c", "gpg.ssh.allowedSignersFile=/dev/null"] } else { &[] };
        let mut args = leere_liste.to_vec();
        args.extend([
            "log",
            &anzahl,
            "--no-color",
            "--name-only",
            "--format=%x1e%H%x1f%h%x1f%aI%x1f%an%x1f%ae%x1f%G?%x1f%s",
        ]);
        let aus = self.lauf(&args)?;
        Ok(aus
            .split('\x1e')
            .filter(|t| !t.trim().is_empty())
            .filter_map(|block| {
                let mut zeilen = block.lines();
                let f: Vec<&str> = zeilen.next()?.split('\x1f').collect();
                if f.len() < 7 {
                    return None;
                }
                let mut c = CommitInfo {
                    hash: f[0].into(),
                    kurz: f[1].into(),
                    datum: f[2].into(),
                    autor: f[3].into(),
                    email: f[4].into(),
                    betreff: f[6..].join("\x1f"),
                    signatur: String::new(),
                    signiert: false,
                    signatur_gueltig: false,
                    dateien: zeilen.map(str::trim).filter(|z| !z.is_empty()).map(String::from).collect(),
                };
                c.signatur_setzen(f[5].to_string());
                Some(c)
            })
            .collect())
    }

    fn vorspulen(&self, upstream: &str) -> GitErgebnis<()> {
        // funktioniert auch auf einem Branch ohne Commits
        self.lauf(&["merge", "--ff-only", "--quiet", upstream])?;
        Ok(())
    }

    fn rebase(&self, upstream: &str) -> GitErgebnis<()> {
        let o = self.ausfuehren(&["rebase", "--quiet", upstream], false)?;
        if o.status.success() {
            return Ok(());
        }
        let konflikte: Vec<String> = self
            .lauf(&["diff", "--name-only", "--diff-filter=U"])
            .unwrap_or_default()
            .lines()
            .filter(|z| !z.is_empty())
            .map(String::from)
            .collect();
        let _ = self.ausfuehren(&["rebase", "--abort"], false);
        Err(if konflikte.is_empty() {
            GitFehler::befehl(format!("git rebase {upstream}"), ausgabe_text(&o))
        } else {
            GitFehler::Konflikt(konflikte)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deploy_key_setzt_ssh_befehl() {
        let home = crate::system::home().unwrap();
        let basis = Path::new("/daten");
        let mut k = GitKonfig { deploy_key: Some("~/.ssh/deploy_buchhaltung".into()), ..Default::default() };
        assert_eq!(
            netz_umgebung(&k, basis),
            vec![("GIT_SSH_COMMAND".to_string(), format!("ssh -i {} -o IdentitiesOnly=yes", shell_zitat(&ssh_pfad(&home.join(".ssh/deploy_buchhaltung")))))]
        );
        k.deploy_key = Some("schluessel/mit leer'zeichen".into());
        assert_eq!(netz_umgebung(&k, basis)[0].1, r"ssh -i '/daten/schluessel/mit leer'\''zeichen' -o IdentitiesOnly=yes");
        k.deploy_key = Some("/abs/key".into());
        let g = CliGit { verzeichnis: PathBuf::from("/daten"), konfig: k.clone() };
        assert_eq!(netz_umgebung(&k, basis)[0].1, "ssh -i /abs/key -o IdentitiesOnly=yes");
        // auch im tatsächlich gebauten Befehl, aber nur für Netzwerkzugriffe
        let c = g.befehl(&["fetch"], true);
        assert!(c.get_envs().any(|(n, v)| n == "GIT_SSH_COMMAND" && v == Some("ssh -i /abs/key -o IdentitiesOnly=yes".as_ref())));
        let c = g.befehl(&["status"], false);
        assert!(!c.get_envs().any(|(n, _)| n == "GIT_SSH_COMMAND"));
        // known_hosts: trust on first use
        k.known_hosts = Some("/app/known_hosts".into());
        assert_eq!(
            netz_umgebung(&k, basis)[0].1,
            "ssh -i /abs/key -o IdentitiesOnly=yes -o UserKnownHostsFile=/app/known_hosts -o StrictHostKeyChecking=accept-new"
        );
        k.deploy_key = None;
        k.known_hosts = None;
        assert!(netz_umgebung(&k, basis).is_empty());
    }

    #[test]
    fn signieren_ueber_git_optionen() {
        let basis = Path::new("/daten");
        let mut k = GitKonfig { signieren: Some(true), deploy_key: Some("/app/id".into()), ..Default::default() };
        assert_eq!(konfig_optionen(&k, basis), ["commit.gpgsign=true", "gpg.format=ssh", "user.signingkey=/app/id"]);
        k.signieren = Some(false);
        assert_eq!(konfig_optionen(&k, basis), ["commit.gpgsign=false"]);
        k.signieren = None;
        assert!(konfig_optionen(&k, basis).is_empty());
    }
}
