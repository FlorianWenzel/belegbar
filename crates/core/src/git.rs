//! Versionierung des Datenverzeichnisses mit git.
//!
//! Belegbar ruft bewusst das `git`-Programm des Systems auf (keine eingebaute git-Bibliothek):
//! So gelten die Einstellungen des Nutzers – insbesondere signierte Commits
//! (`commit.gpgsign`, `gpg.format ssh`) für die Nachvollziehbarkeit nach GoBD – und jeder
//! Git-Host über SSH funktioniert. Alles läuft über die kleine API dieses Moduls
//! ([`Git`]), damit sich die Umsetzung später austauschen lässt.
//!
//! Das Programm lässt sich mit der Umgebungsvariablen `BELEGBAR_GIT` ersetzen (Standard: `git`).

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Umgebungsvariable mit dem git-Programm (Standard: `git` aus dem PATH)
pub const PROGRAMM_UMGEBUNG: &str = "BELEGBAR_GIT";
/// Trailer in jeder Commit-Nachricht von Belegbar
pub const TRAILER: &str = "Belegbar-Version";

/// Abschnitt `[git]` in `belegbar.toml`; alle Einträge sind optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitKonfig {
    /// Änderungen committen; Standard: ja, wenn das Datenverzeichnis in einem git-Repository liegt
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aktiv: Option<bool>,
    /// Remote für sync und Push; Standard: `origin`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Branch; Standard: der aktuell ausgecheckte. Ist er gesetzt, verweigert Belegbar
    /// Schreiben und sync auf einem anderen Branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Privater SSH-Schlüssel für Netzwerkzugriffe (fetch/push); `~` wird ersetzt,
    /// relative Pfade gelten ab dem Datenverzeichnis
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy_key: Option<String>,
    /// nach jedem Commit von Belegbar sofort pushen
    #[serde(default)]
    pub auto_push: bool,
    /// Autor der Commits; Standard: `user.name` aus der git-Konfiguration
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autor_name: Option<String>,
    /// E-Mail des Autors; Standard: `user.email` aus der git-Konfiguration
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autor_email: Option<String>,
}

impl GitKonfig {
    pub fn remote(&self) -> &str {
        self.remote.as_deref().filter(|r| !r.is_empty()).unwrap_or("origin")
    }
}

// ---------------------------------------------------------------- Fehler

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitFehler {
    /// `git` ist nicht installiert oder nicht im PATH
    NichtInstalliert(String),
    /// `[git] aktiv = true`, aber das Datenverzeichnis liegt in keinem Repository
    KeinRepo(PathBuf),
    /// Ausgecheckt ist ein anderer Branch als `[git] branch`
    FalscherBranch { aktuell: Option<String>, erwartet: String },
    /// Diese Dateien haben nicht committete Änderungen
    Unsauber(Vec<String>),
    /// Rebase mit Konflikten in diesen Dateien (wurde abgebrochen)
    Konflikt(Vec<String>),
    /// Remote existiert nicht
    KeinRemote(String),
    /// git-Befehl fehlgeschlagen
    Befehl { befehl: String, meldung: String },
}

impl GitFehler {
    /// Fehler, die am Zustand des Repositories liegen (HTTP 409), nicht an Belegbar.
    pub fn ist_konflikt(&self) -> bool {
        matches!(self, GitFehler::FalscherBranch { .. } | GitFehler::Unsauber(_) | GitFehler::Konflikt(_))
    }
}

impl fmt::Display for GitFehler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitFehler::NichtInstalliert(p) => write!(
                f,
                "git nicht gefunden ({p}) – bitte git installieren oder mit `[git] aktiv = false` in belegbar.toml abschalten"
            ),
            GitFehler::KeinRepo(p) => write!(
                f,
                "{} ist kein git-Repository – `git init` ausführen oder `[git] aktiv = false` setzen",
                p.display()
            ),
            GitFehler::FalscherBranch { aktuell, erwartet } => write!(
                f,
                "ausgecheckt ist {}, laut belegbar.toml soll auf Branch „{erwartet}\" gearbeitet werden",
                aktuell.as_deref().map(|a| format!("Branch „{a}\"")).unwrap_or_else(|| "kein Branch (detached HEAD)".into())
            ),
            GitFehler::Unsauber(d) => write!(
                f,
                "nicht committete Änderungen an {} – Belegbar überschreibt keine manuellen Änderungen; erst committen oder verwerfen",
                d.join(", ")
            ),
            GitFehler::Konflikt(d) => write!(
                f,
                "Konflikt beim Rebase in {} – Rebase abgebrochen, lokal ist alles wie vorher. Bitte von Hand zusammenführen \
                 (z. B. `git pull --rebase`)",
                d.join(", ")
            ),
            GitFehler::KeinRemote(r) => write!(f, "git-Remote „{r}\" ist nicht eingerichtet (`git remote add {r} <url>`)"),
            GitFehler::Befehl { befehl, meldung } => write!(f, "`{befehl}` fehlgeschlagen: {meldung}"),
        }
    }
}

impl std::error::Error for GitFehler {}

pub type GitErgebnis<T> = Result<T, GitFehler>;

// ---------------------------------------------------------------- Datentypen

/// Ergebnis eines Commits von Belegbar
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Commit {
    pub hash: String,
    /// erste Zeile der Commit-Nachricht
    pub nachricht: String,
}

/// Ein Commit im Verlauf
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitInfo {
    pub hash: String,
    pub kurz: String,
    /// Autor-Datum, ISO 8601
    pub datum: String,
    pub autor: String,
    pub email: String,
    pub betreff: String,
    /// Ergebnis von `%G?`: G gültig, U gültig (Vertrauen unbekannt), X/Y abgelaufen,
    /// R widerrufen, E nicht prüfbar, B ungültig, N keine Signatur
    pub signatur: String,
    /// Commit ist signiert (alles außer N)
    pub signiert: bool,
    /// Signatur ist gültig (G oder U)
    pub signatur_gueltig: bool,
    /// geänderte Dateien (relativ zum Repository)
    pub dateien: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitStatus {
    pub aktiv: bool,
    /// Grund, warum git nicht aktiv ist
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grund: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// URL des Remotes ohne Zugangsdaten
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    /// lokale Commits, die das Remote noch nicht hat – Stand des letzten fetch
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u32>,
    /// Commits des Remotes, die lokal fehlen – Stand des letzten fetch
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<u32>,
    /// Zeitpunkt des letzten fetch (ahead/behind beziehen sich darauf)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letzter_fetch: Option<String>,
    /// Dateien mit nicht committeten Änderungen (`git status --porcelain`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geaendert: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letzter_commit: Option<CommitInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_push: Option<bool>,
}

impl GitStatus {
    pub fn inaktiv(grund: impl Into<String>) -> Self {
        GitStatus {
            aktiv: false,
            grund: Some(grund.into()),
            branch: None,
            remote: None,
            remote_url: None,
            ahead: None,
            behind: None,
            letzter_fetch: None,
            geaendert: None,
            letzter_commit: None,
            auto_push: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncAktion {
    /// lokal und Remote gleich
    Aktuell,
    /// nur Remote hatte neue Commits → fast-forward
    Vorgespult,
    /// nur lokal neue Commits → push
    Gepusht,
    /// beide hatten neue Commits → rebase, dann push
    Rebase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyncErgebnis {
    pub aktion: SyncAktion,
    pub branch: String,
    pub remote: String,
    /// vom Remote übernommene Commits
    pub geholt: u32,
    /// zum Remote geschobene Commits
    pub gepusht: u32,
    /// Zusammenfassung auf Deutsch
    pub meldung: String,
}

// ---------------------------------------------------------------- Hilfen

/// Liegt `daten` in einem git-Repository (`.git` in diesem oder einem übergeordneten Verzeichnis)?
pub fn ist_repo(daten: &Path) -> bool {
    let p = daten.canonicalize().unwrap_or_else(|_| daten.to_path_buf());
    p.ancestors().any(|d| d.join(".git").exists())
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

/// `~` bzw. `~/…` durch das Home-Verzeichnis ersetzen; relative Pfade ab `basis`.
pub fn pfad_aufloesen(pfad: &str, basis: &Path) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let p = match (pfad.strip_prefix('~'), home) {
        (Some(""), Some(h)) => h,
        (Some(rest), Some(h)) if rest.starts_with('/') => h.join(&rest[1..]),
        _ => PathBuf::from(pfad),
    };
    if p.is_absolute() { p } else { basis.join(p) }
}

/// Entfernt Zugangsdaten aus einer Remote-URL: `https://user:token@host/x` → `https://host/x`,
/// `ssh://git:pw@host/x` → `ssh://git@host/x`. scp-artige Adressen (`git@host:x`) bleiben.
pub fn url_ohne_zugangsdaten(url: &str) -> String {
    let Some((schema, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let ende = rest.find('/').unwrap_or(rest.len());
    let Some(at) = rest[..ende].rfind('@') else {
        return url.to_string();
    };
    let (info, host) = (&rest[..at], &rest[at + 1..]);
    let http = matches!(schema.to_ascii_lowercase().as_str(), "http" | "https");
    match info.split_once(':') {
        _ if http => format!("{schema}://{host}"),
        Some((user, _)) => format!("{schema}://{user}@{host}"),
        None => url.to_string(),
    }
}

fn ausgabe_text(o: &Output) -> String {
    let fehler = String::from_utf8_lossy(&o.stderr).trim().to_string();
    if fehler.is_empty() { String::from_utf8_lossy(&o.stdout).trim().to_string() } else { fehler }
}

// ---------------------------------------------------------------- Git

/// Zugriff auf das git-Repository eines Datenverzeichnisses.
#[derive(Debug, Clone)]
pub struct Git {
    /// Datenverzeichnis; alle Befehle laufen hier, Pfade sind relativ dazu
    verzeichnis: PathBuf,
    konfig: GitKonfig,
}

impl Git {
    /// Öffnet das Repository des Datenverzeichnisses. `Ok(None)`: git ist für dieses
    /// Datenverzeichnis nicht aktiv (abgeschaltet oder kein Repository und nicht verlangt).
    pub fn oeffnen(daten: &Path, k: &GitKonfig) -> GitErgebnis<Option<Git>> {
        let repo = ist_repo(daten);
        match (k.aktiv, repo) {
            (Some(false), _) | (None, false) => return Ok(None),
            (Some(true), false) => return Err(GitFehler::KeinRepo(daten.to_path_buf())),
            _ => {}
        }
        let git = Git { verzeichnis: daten.to_path_buf(), konfig: k.clone() };
        git.lauf(&["rev-parse", "--show-toplevel"]).map_err(|e| match e {
            GitFehler::Befehl { .. } => GitFehler::KeinRepo(daten.to_path_buf()),
            e => e,
        })?;
        Ok(Some(git))
    }

    pub fn konfig(&self) -> &GitKonfig {
        &self.konfig
    }

    /// Umgebungsvariablen für Netzwerkzugriffe: mit `deploy_key` ein passendes
    /// `GIT_SSH_COMMAND`, damit nur dieser Schlüssel benutzt wird.
    pub fn netz_umgebung(&self) -> Vec<(String, String)> {
        match self.konfig.deploy_key.as_deref().filter(|k| !k.trim().is_empty()) {
            Some(k) => {
                let pfad = pfad_aufloesen(k, &self.verzeichnis);
                vec![(
                    "GIT_SSH_COMMAND".into(),
                    format!("ssh -i {} -o IdentitiesOnly=yes", shell_zitat(&pfad.to_string_lossy())),
                )]
            }
            None => Vec::new(),
        }
    }

    fn befehl(&self, args: &[&str], netz: bool) -> Command {
        let mut c = Command::new(programm());
        c.current_dir(&self.verzeichnis)
            .stdin(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .args(["-c", "core.quotepath=off"]);
        if let Some(n) = self.konfig.autor_name.as_deref().filter(|n| !n.is_empty()) {
            c.arg("-c").arg(format!("user.name={n}"));
        }
        if let Some(m) = self.konfig.autor_email.as_deref().filter(|m| !m.is_empty()) {
            c.arg("-c").arg(format!("user.email={m}"));
        }
        if netz {
            c.envs(self.netz_umgebung());
        }
        c.args(args);
        c
    }

    fn ausfuehren(&self, args: &[&str], netz: bool) -> GitErgebnis<Output> {
        self.befehl(args, netz).output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GitFehler::NichtInstalliert(programm())
            } else {
                GitFehler::Befehl { befehl: format!("git {}", args.join(" ")), meldung: e.to_string() }
            }
        })
    }

    /// Führt git aus; Fehler bei Exit-Code ≠ 0. Liefert stdout.
    fn lauf_mit(&self, args: &[&str], netz: bool) -> GitErgebnis<String> {
        let o = self.ausfuehren(args, netz)?;
        if !o.status.success() {
            return Err(GitFehler::Befehl { befehl: format!("git {}", args.join(" ")), meldung: ausgabe_text(&o) });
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

    /// Aktuell ausgecheckter Branch; `None` bei detached HEAD.
    pub fn aktueller_branch(&self) -> GitErgebnis<Option<String>> {
        Ok(self.versuch(&["symbolic-ref", "--short", "-q", "HEAD"])?.filter(|b| !b.is_empty()))
    }

    /// Branch, auf dem gearbeitet wird: aktueller Branch, der zu `[git] branch` passen muss.
    fn arbeits_branch(&self) -> GitErgebnis<String> {
        let aktuell = self.aktueller_branch()?;
        match (&self.konfig.branch, aktuell) {
            (Some(soll), Some(ist)) if soll.is_empty() || *soll == ist => Ok(ist),
            (Some(soll), ist) if !soll.is_empty() => Err(GitFehler::FalscherBranch { aktuell: ist, erwartet: soll.clone() }),
            (_, Some(ist)) => Ok(ist),
            (_, None) => Err(GitFehler::Befehl {
                befehl: "git symbolic-ref HEAD".into(),
                meldung: "kein Branch ausgecheckt (detached HEAD)".into(),
            }),
        }
    }

    /// Dateien mit nicht committeten Änderungen (auch neue, nicht verfolgte), relativ zum Repository.
    fn geaenderte(&self, pfade: &[&str]) -> GitErgebnis<Vec<String>> {
        let mut args = vec!["status", "--porcelain=v1", "-z"];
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

    /// Vor einem Schreibvorgang: richtiger Branch und keine nicht committeten Änderungen an
    /// den Dateien, die geschrieben werden (Pfade relativ zum Datenverzeichnis). Andere
    /// geänderte Dateien stören nicht.
    pub fn vor_schreiben_pruefen(&self, pfade: &[String]) -> GitErgebnis<()> {
        if self.konfig.branch.as_deref().is_some_and(|b| !b.is_empty()) {
            self.arbeits_branch()?;
        }
        if pfade.is_empty() {
            return Ok(());
        }
        let p: Vec<&str> = pfade.iter().map(String::as_str).collect();
        let d = self.geaenderte(&p)?;
        if d.is_empty() { Ok(()) } else { Err(GitFehler::Unsauber(d)) }
    }

    /// Committet genau diese Dateien (Pfade relativ zum Datenverzeichnis) mit `betreff`, optional
    /// `text` und dem Trailer `Belegbar-Version`. Anderes im Index bleibt unberührt.
    /// `Ok(None)`, wenn sich an den Dateien nichts geändert hat.
    pub fn commit(&self, pfade: &[String], betreff: &str, text: &str) -> GitErgebnis<Option<Commit>> {
        if pfade.is_empty() {
            return Ok(None);
        }
        let p: Vec<&str> = pfade.iter().map(String::as_str).collect();
        let mut args = vec!["add", "--"];
        args.extend_from_slice(&p);
        self.lauf(&args)?;
        let mut args = vec!["diff", "--cached", "--quiet", "--"];
        args.extend_from_slice(&p);
        if self.versuch(&args)?.is_some() {
            return Ok(None); // keine Änderung
        }
        let trailer = format!("{TRAILER}: {}", env!("CARGO_PKG_VERSION"));
        let mut args = vec!["commit", "--quiet", "-m", betreff];
        if !text.trim().is_empty() {
            args.extend_from_slice(&["-m", text.trim()]);
        }
        args.extend_from_slice(&["-m", &trailer, "--only", "--"]);
        args.extend_from_slice(&p);
        self.lauf(&args)?;
        let hash = self.lauf(&["rev-parse", "HEAD"])?.trim().to_string();
        Ok(Some(Commit { hash, nachricht: betreff.to_string() }))
    }

    fn remote_url(&self) -> GitErgebnis<Option<String>> {
        self.versuch(&["remote", "get-url", self.konfig.remote()])
    }

    /// Schiebt den Arbeits-Branch zum Remote.
    pub fn push(&self) -> GitErgebnis<()> {
        let branch = self.arbeits_branch()?;
        let remote = self.konfig.remote();
        if self.remote_url()?.is_none() {
            return Err(GitFehler::KeinRemote(remote.into()));
        }
        self.lauf_mit(&["push", "--quiet", remote, &format!("HEAD:refs/heads/{branch}")], true)?;
        Ok(())
    }

    /// (ahead, behind) gegenüber `refs/remotes/<remote>/<branch>`; `None`, wenn es den nicht gibt.
    fn abstand(&self, remote: &str, branch: &str) -> GitErgebnis<Option<(u32, u32)>> {
        let upstream = format!("refs/remotes/{remote}/{branch}");
        if self.versuch(&["rev-parse", "--verify", "-q", &upstream])?.is_none() || !self.hat_commits()? {
            return Ok(None);
        }
        let aus = self.lauf(&["rev-list", "--left-right", "--count", &format!("HEAD...{upstream}")])?;
        let mut z = aus.split_whitespace().map(|t| t.parse::<u32>().unwrap_or(0));
        Ok(Some((z.next().unwrap_or(0), z.next().unwrap_or(0))))
    }

    fn hat_commits(&self) -> GitErgebnis<bool> {
        Ok(self.versuch(&["rev-parse", "--verify", "-q", "HEAD"])?.is_some())
    }

    fn letzter_fetch(&self) -> GitErgebnis<Option<String>> {
        let git_dir = self.lauf(&["rev-parse", "--absolute-git-dir"])?;
        let zeit = std::fs::metadata(Path::new(git_dir.trim()).join("FETCH_HEAD")).and_then(|m| m.modified()).ok();
        Ok(zeit.map(|z| DateTime::<Local>::from(z).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)))
    }

    /// Branch, Remote, ahead/behind (Stand des letzten fetch – es wird nicht gefetcht),
    /// geänderte Dateien und letzter Commit.
    pub fn status(&self) -> GitErgebnis<GitStatus> {
        let branch = self.aktueller_branch()?;
        let remote = self.konfig.remote().to_string();
        let remote_url = self.remote_url()?.map(|u| url_ohne_zugangsdaten(&u));
        let abstand = match (&branch, &remote_url) {
            (Some(b), Some(_)) => self.abstand(&remote, self.konfig.branch.as_deref().filter(|s| !s.is_empty()).unwrap_or(b))?,
            _ => None,
        };
        Ok(GitStatus {
            aktiv: true,
            grund: None,
            branch,
            remote: remote_url.is_some().then_some(remote),
            remote_url,
            ahead: abstand.map(|a| a.0),
            behind: abstand.map(|a| a.1),
            letzter_fetch: self.letzter_fetch()?,
            geaendert: Some(self.geaenderte(&[])?),
            letzter_commit: self.verlauf(1)?.into_iter().next(),
            auto_push: Some(self.konfig.auto_push),
        })
    }

    /// Die letzten `n` Commits mit Signaturstatus und geänderten Dateien.
    pub fn verlauf(&self, n: usize) -> GitErgebnis<Vec<CommitInfo>> {
        if n == 0 || !self.hat_commits()? {
            return Ok(Vec::new());
        }
        let anzahl = format!("-n{n}");
        let aus = self.lauf(&[
            "log",
            &anzahl,
            "--no-color",
            "--name-only",
            "--format=%x1e%H%x1f%h%x1f%aI%x1f%an%x1f%ae%x1f%G?%x1f%s",
        ])?;
        Ok(aus
            .split('\x1e')
            .filter(|t| !t.trim().is_empty())
            .filter_map(|block| {
                let mut zeilen = block.lines();
                let f: Vec<&str> = zeilen.next()?.split('\x1f').collect();
                if f.len() < 7 {
                    return None;
                }
                let sig = f[5].to_string();
                Some(CommitInfo {
                    hash: f[0].into(),
                    kurz: f[1].into(),
                    datum: f[2].into(),
                    autor: f[3].into(),
                    email: f[4].into(),
                    betreff: f[6..].join("\x1f"),
                    signiert: !sig.is_empty() && sig != "N",
                    signatur_gueltig: sig == "G" || sig == "U",
                    signatur: sig,
                    dateien: zeilen.map(str::trim).filter(|z| !z.is_empty()).map(String::from).collect(),
                })
            })
            .collect())
    }

    /// Abgleich mit dem Remote: fetch; nur hinten → fast-forward; nur vorne → push;
    /// beides → rebase auf den Remote-Stand und push. Konflikte werden nie automatisch
    /// gelöst: der Rebase wird abgebrochen und die Dateien gemeldet.
    pub fn sync(&self) -> GitErgebnis<SyncErgebnis> {
        let branch = self.arbeits_branch()?;
        let remote = self.konfig.remote().to_string();
        if self.remote_url()?.is_none() {
            return Err(GitFehler::KeinRemote(remote));
        }
        self.lauf_mit(&["fetch", "--quiet", "--prune", &remote], true)?;
        let upstream = format!("refs/remotes/{remote}/{branch}");
        let ergebnis = |aktion, geholt, gepusht, meldung: String| SyncErgebnis {
            aktion,
            branch: branch.clone(),
            remote: remote.clone(),
            geholt,
            gepusht,
            meldung,
        };

        let Some((ahead, behind)) = self.abstand(&remote, &branch)? else {
            // Branch gibt es auf dem Remote noch nicht
            if !self.hat_commits()? {
                return Ok(ergebnis(SyncAktion::Aktuell, 0, 0, "Noch keine Commits – nichts zu tun.".into()));
            }
            let n: u32 = self.lauf(&["rev-list", "--count", "HEAD"])?.trim().parse().unwrap_or(0);
            self.push()?;
            return Ok(ergebnis(SyncAktion::Gepusht, 0, n, format!("Branch {branch} neu auf {remote} angelegt ({n} Commits).")));
        };

        match (ahead, behind) {
            (0, 0) => Ok(ergebnis(SyncAktion::Aktuell, 0, 0, format!("Bereits aktuell mit {remote}/{branch}."))),
            (0, b) => {
                self.lauf(&["merge", "--ff-only", "--quiet", &upstream])?;
                Ok(ergebnis(SyncAktion::Vorgespult, b, 0, format!("{b} Commit(s) von {remote}/{branch} übernommen.")))
            }
            (a, 0) => {
                self.push()?;
                Ok(ergebnis(SyncAktion::Gepusht, 0, a, format!("{a} Commit(s) nach {remote}/{branch} gepusht.")))
            }
            (a, b) => {
                // Rebase braucht eine saubere Arbeitskopie (nicht verfolgte Dateien stören nicht)
                let unsauber: Vec<String> = self
                    .lauf(&["status", "--porcelain=v1", "-z", "--untracked-files=no"])?
                    .split('\0')
                    .filter(|t| t.len() > 3)
                    .map(|t| t[3..].to_string())
                    .collect();
                if !unsauber.is_empty() {
                    return Err(GitFehler::Unsauber(unsauber));
                }
                let o = self.ausfuehren(&["rebase", "--quiet", &upstream], false)?;
                if !o.status.success() {
                    let konflikte: Vec<String> = self
                        .lauf(&["diff", "--name-only", "--diff-filter=U"])
                        .unwrap_or_default()
                        .lines()
                        .filter(|z| !z.is_empty())
                        .map(String::from)
                        .collect();
                    let _ = self.ausfuehren(&["rebase", "--abort"], false);
                    return Err(if konflikte.is_empty() {
                        GitFehler::Befehl { befehl: format!("git rebase {upstream}"), meldung: ausgabe_text(&o) }
                    } else {
                        GitFehler::Konflikt(konflikte)
                    });
                }
                self.push()?;
                Ok(ergebnis(
                    SyncAktion::Rebase,
                    b,
                    a,
                    format!("{b} Commit(s) von {remote}/{branch} übernommen, {a} lokale Commit(s) darauf neu angewandt und gepusht."),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zugangsdaten_entfernen() {
        assert_eq!(url_ohne_zugangsdaten("https://user:ghp_geheim@github.com/a/b.git"), "https://github.com/a/b.git");
        assert_eq!(url_ohne_zugangsdaten("https://token@github.com/a/b.git"), "https://github.com/a/b.git");
        assert_eq!(url_ohne_zugangsdaten("ssh://git:pw@host:22/a.git"), "ssh://git@host:22/a.git");
        assert_eq!(url_ohne_zugangsdaten("ssh://git@host/a.git"), "ssh://git@host/a.git");
        assert_eq!(url_ohne_zugangsdaten("git@github.com:a/b.git"), "git@github.com:a/b.git");
        assert_eq!(url_ohne_zugangsdaten("/srv/git/b.git"), "/srv/git/b.git");
        assert_eq!(url_ohne_zugangsdaten("https://example.com/a@b"), "https://example.com/a@b");
    }

    #[test]
    fn deploy_key_setzt_ssh_befehl() {
        let home = std::env::var("HOME").unwrap();
        let mut k = GitKonfig { deploy_key: Some("~/.ssh/deploy_buchhaltung".into()), ..Default::default() };
        let g = Git { verzeichnis: PathBuf::from("/daten"), konfig: k.clone() };
        assert_eq!(
            g.netz_umgebung(),
            vec![("GIT_SSH_COMMAND".to_string(), format!("ssh -i {} -o IdentitiesOnly=yes", shell_zitat(&format!("{home}/.ssh/deploy_buchhaltung"))))]
        );
        k.deploy_key = Some("schluessel/mit leer'zeichen".into());
        let g = Git { verzeichnis: PathBuf::from("/daten"), konfig: k.clone() };
        assert_eq!(g.netz_umgebung()[0].1, r"ssh -i '/daten/schluessel/mit leer'\''zeichen' -o IdentitiesOnly=yes");
        k.deploy_key = Some("/abs/key".into());
        let g = Git { verzeichnis: PathBuf::from("/daten"), konfig: k.clone() };
        assert_eq!(g.netz_umgebung()[0].1, "ssh -i /abs/key -o IdentitiesOnly=yes");
        // auch im tatsächlich gebauten Befehl, aber nur für Netzwerkzugriffe
        let c = g.befehl(&["fetch"], true);
        assert!(c.get_envs().any(|(n, v)| n == "GIT_SSH_COMMAND" && v == Some("ssh -i /abs/key -o IdentitiesOnly=yes".as_ref())));
        let c = g.befehl(&["status"], false);
        assert!(!c.get_envs().any(|(n, _)| n == "GIT_SSH_COMMAND"));
        k.deploy_key = None;
        let g = Git { verzeichnis: PathBuf::from("/daten"), konfig: k };
        assert!(g.netz_umgebung().is_empty());
    }

    #[test]
    fn tilde_und_relativ() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        assert_eq!(pfad_aufloesen("~", Path::new("/d")), home);
        assert_eq!(pfad_aufloesen("~/k", Path::new("/d")), home.join("k"));
        assert_eq!(pfad_aufloesen("k", Path::new("/d")), PathBuf::from("/d/k"));
        assert_eq!(pfad_aufloesen("~anders/k", Path::new("/d")), PathBuf::from("/d/~anders/k"));
    }

    #[test]
    fn konfig_standardwerte() {
        let k = GitKonfig::default();
        assert_eq!(k.remote(), "origin");
        assert!(!k.auto_push);
        assert_eq!(k.aktiv, None);
    }
}
