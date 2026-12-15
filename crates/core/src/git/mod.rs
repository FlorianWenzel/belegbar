//! Versionierung des Datenverzeichnisses mit git.
//!
//! Alles läuft über die kleine API dieses Moduls ([`Git`], [`klonen`]); dahinter stehen zwei
//! austauschbare Umsetzungen (`[git] backend`):
//!
//! - **`cli`** (Standard auf dem Desktop): ruft das `git`-Programm des Systems auf. So gelten die
//!   Einstellungen des Nutzers – insbesondere signierte Commits (`commit.gpgsign`,
//!   `gpg.format ssh`) für die Nachvollziehbarkeit nach GoBD – und jeder Git-Host über SSH
//!   funktioniert. Das Programm lässt sich mit `BELEGBAR_GIT` ersetzen (Standard: `git`).
//! - **`libgit2`** (Standard auf Android, wo es kein `git` gibt): eingebaute Bibliothek
//!   (libgit2 + libssh2 + OpenSSL, mitkompiliert). Commits signiert sie auf Wunsch selbst im
//!   SSH-Format (`sshsig`, Namensraum „git"), siehe [`ssh`].
//!
//! Beide verhalten sich gleich (dieselben Integrationstests laufen gegen beide). Unterschied
//! beim Abgleich (`sync`) mit libgit2: statt `git rebase` werden die lokalen Commits per
//! 3-Wege-Cherry-Pick im Speicher auf den Remote-Stand übertragen; bei einem Konflikt bleibt
//! alles unverändert und die Dateien werden gemeldet – wie beim abgebrochenen Rebase.
//!
//! Neben `[git]` in `belegbar.toml` (versioniert, gilt für alle Rechner) gibt es lokale
//! Einstellungen je Arbeitskopie in `<git-dir>/belegbar-lokal.toml` (nie versioniert), z. B. den
//! Pfad zum Deploy-Key auf diesem Gerät. Sie überschreiben `[git]`, siehe [`GitLokal`].

mod cli;
#[cfg(feature = "libgit2")]
mod lg2;
#[cfg(feature = "libgit2")]
pub use lg2::zeitlimits_setzen;
pub mod ssh;

use crate::sprache::{Text, anzahl};
use crate::t;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use cli::PROGRAMM_UMGEBUNG;

/// Trailer in jeder Commit-Nachricht von Belegbar
pub const TRAILER: &str = "Belegbar-Version";
/// Lokale, nicht versionierte Einstellungen im git-Verzeichnis der Arbeitskopie
pub const LOKAL_DATEI: &str = "belegbar-lokal.toml";

/// Umsetzung der git-Zugriffe
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// `git`-Programm des Systems
    Cli,
    /// eingebaute libgit2
    Libgit2,
}

impl Backend {
    /// Standard der Plattform: libgit2 auf Android, sonst das `git`-Programm.
    pub fn standard() -> Backend {
        if cfg!(target_os = "android") { Backend::Libgit2 } else { Backend::Cli }
    }
}

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Backend::Cli => "cli",
            Backend::Libgit2 => "libgit2",
        })
    }
}

/// Abschnitt `[git]` in `belegbar.toml`; alle Einträge sind optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitKonfig {
    /// Änderungen committen; Standard: ja, wenn das Datenverzeichnis in einem git-Repository liegt
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aktiv: Option<bool>,
    /// Umsetzung: `cli` oder `libgit2`; Standard: libgit2 auf Android, sonst cli
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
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
    /// known_hosts-Datei für SSH; unbekannte Hosts werden beim ersten Kontakt eingetragen
    /// (trust on first use), geänderte Host-Schlüssel abgelehnt. Standard: die von ssh/libssh2
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_hosts: Option<String>,
    /// Commits signieren. libgit2: SSH-Signatur mit `signatur_key` (sonst `deploy_key`);
    /// cli: `commit.gpgsign` (mit `signatur_key`/`deploy_key` als SSH-Schlüssel, falls gesetzt).
    /// Standard: libgit2 nicht signieren, cli wie in der git-Konfiguration
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signieren: Option<bool>,
    /// Privater SSH-Schlüssel zum Signieren; Standard: `deploy_key`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signatur_key: Option<String>,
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

/// Lokale Einstellungen einer Arbeitskopie (`<git-dir>/belegbar-lokal.toml`, Abschnitt `[git]`).
/// Gesetzte Werte überschreiben die aus `belegbar.toml`. Gedacht für alles, was nur auf diesem
/// Gerät gilt – die App trägt hier z. B. ihren Deploy-Key und ihre known_hosts-Datei ein.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitLokal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_hosts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signieren: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signatur_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_push: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autor_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autor_email: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LokalDatei {
    #[serde(default)]
    git: GitLokal,
}

impl GitLokal {
    /// Liest `<git-dir>/belegbar-lokal.toml` des Repositories, in dem `daten` liegt.
    /// `Ok(None)`: kein Repository oder keine Datei.
    pub fn laden(daten: &Path) -> Result<Option<GitLokal>, Text> {
        let Some(pfad) = git_verzeichnis(daten).map(|g| g.join(LOKAL_DATEI)) else {
            return Ok(None);
        };
        match std::fs::read_to_string(&pfad) {
            Ok(t) => Text::toml_lesen::<LokalDatei>(&t).map(|d| Some(d.git)).map_err(|e| Text::beide(|| format!("{}: {e}", pfad.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Text::roh(format!("{}: {e}", pfad.display()))),
        }
    }

    /// Schreibt die Datei ins git-Verzeichnis des Repositories von `daten`.
    pub fn speichern(&self, daten: &Path) -> Result<(), Text> {
        let g = git_verzeichnis(daten).ok_or_else(|| t!("{} ist kein git-Repository", "{} is not a git repository", daten.display()))?;
        let text = toml::to_string(&LokalDatei { git: self.clone() }).map_err(Text::roh)?;
        let kopf = "# Lokale Belegbar-Einstellungen dieser Arbeitskopie (nicht versioniert).\n\
                    # Überschreiben [git] aus belegbar.toml.\n\n";
        std::fs::write(g.join(LOKAL_DATEI), format!("{kopf}{text}")).map_err(Text::roh)
    }
}

impl GitKonfig {
    pub fn remote(&self) -> &str {
        self.remote.as_deref().filter(|r| !r.is_empty()).unwrap_or("origin")
    }

    /// Gewählte Umsetzung (Standard der Plattform, wenn nicht gesetzt)
    pub fn backend(&self) -> Backend {
        self.backend.unwrap_or_else(|| {
            let standard = Backend::standard();
            // ohne installiertes git (unter Windows üblich) die eingebaute Umsetzung
            if standard == Backend::Cli && cfg!(feature = "libgit2") && !cli::installiert() { Backend::Libgit2 } else { standard }
        })
    }

    /// Überschreibt mit den gesetzten lokalen Einstellungen.
    pub fn lokal_anwenden(&mut self, l: &GitLokal) {
        fn setzen<T: Clone>(ziel: &mut Option<T>, wert: &Option<T>) {
            if wert.is_some() {
                *ziel = wert.clone();
            }
        }
        setzen(&mut self.backend, &l.backend);
        setzen(&mut self.deploy_key, &l.deploy_key);
        setzen(&mut self.known_hosts, &l.known_hosts);
        setzen(&mut self.signieren, &l.signieren);
        setzen(&mut self.signatur_key, &l.signatur_key);
        setzen(&mut self.autor_name, &l.autor_name);
        setzen(&mut self.autor_email, &l.autor_email);
        if let Some(a) = l.auto_push {
            self.auto_push = a;
        }
    }

    fn pfad(wert: &Option<String>, basis: &Path) -> Option<PathBuf> {
        wert.as_deref().filter(|k| !k.trim().is_empty()).map(|k| pfad_aufloesen(k, basis))
    }

    /// Aufgelöster Pfad des Deploy-Keys
    pub fn deploy_key_pfad(&self, basis: &Path) -> Option<PathBuf> {
        Self::pfad(&self.deploy_key, basis)
    }

    /// Aufgelöster Pfad der known_hosts-Datei
    pub fn known_hosts_pfad(&self, basis: &Path) -> Option<PathBuf> {
        Self::pfad(&self.known_hosts, basis)
    }

    /// Schlüssel zum Signieren: `signatur_key`, sonst `deploy_key`
    pub fn signatur_key_pfad(&self, basis: &Path) -> Option<PathBuf> {
        Self::pfad(&self.signatur_key, basis).or_else(|| self.deploy_key_pfad(basis))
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
    /// Kein Branch ausgecheckt (detached HEAD)
    KeinBranch,
    /// Diese Dateien haben nicht committete Änderungen
    Unsauber(Vec<String>),
    /// Rebase mit Konflikten in diesen Dateien (wurde abgebrochen)
    Konflikt(Vec<String>),
    /// Remote existiert nicht
    KeinRemote(String),
    /// git-Befehl fehlgeschlagen
    Befehl { befehl: String, meldung: Text },
}

impl GitFehler {
    /// Fehler, die am Zustand des Repositories liegen (HTTP 409), nicht an Belegbar.
    pub fn ist_konflikt(&self) -> bool {
        matches!(
            self,
            GitFehler::FalscherBranch { .. } | GitFehler::KeinBranch | GitFehler::Unsauber(_) | GitFehler::Konflikt(_)
        )
    }

    pub(crate) fn befehl(befehl: impl Into<String>, meldung: Text) -> GitFehler {
        GitFehler::Befehl { befehl: befehl.into(), meldung }
    }

    pub fn text(&self) -> Text {
        match self {
            GitFehler::NichtInstalliert(p) => t!(
                "git nicht gefunden ({p}) – bitte git installieren, `[git] backend = \"libgit2\"` setzen oder mit \
                 `[git] aktiv = false` in belegbar.toml abschalten",
                "git was not found ({p}) – please install git, set `[git] backend = \"libgit2\"`, or turn git off with \
                 `[git] aktiv = false` in belegbar.toml"
            ),
            GitFehler::KeinRepo(p) => t!(
                "{} ist kein git-Repository – `git init` ausführen oder `[git] aktiv = false` setzen",
                "{} is not a git repository – run `git init` or set `[git] aktiv = false`",
                p.display()
            ),
            GitFehler::FalscherBranch { aktuell, erwartet } => {
                let ist = match aktuell {
                    Some(a) => t!("Branch „{a}\"", "branch “{a}”"),
                    None => t!("kein Branch (detached HEAD)", "no branch (detached HEAD)"),
                };
                t!(
                    "ausgecheckt ist {ist}, laut belegbar.toml soll auf Branch „{erwartet}\" gearbeitet werden",
                    "{ist} is checked out, but belegbar.toml says to work on branch “{erwartet}”"
                )
            }
            GitFehler::KeinBranch => t!(
                "kein Branch ausgecheckt (detached HEAD) – Belegbar schreibt und synchronisiert nur auf einem Branch; \
                 erst `git switch <branch>` ausführen",
                "no branch is checked out (detached HEAD) – Belegbar only writes and syncs on a branch; \
                 run `git switch <branch>` first"
            ),
            GitFehler::Unsauber(d) => t!(
                "nicht committete Änderungen an {} – Belegbar überschreibt keine manuellen Änderungen; erst committen oder verwerfen",
                "uncommitted changes in {} – Belegbar doesn’t overwrite manual changes; commit or discard them first",
                d.join(", ")
            ),
            GitFehler::Konflikt(d) => t!(
                "Konflikt beim Rebase in {} – Rebase abgebrochen, lokal ist alles wie vorher. Bitte von Hand zusammenführen \
                 (z. B. `git pull --rebase`)",
                "conflict while rebasing in {} – the rebase was cancelled and your local files are as before. Please merge by hand \
                 (e.g. `git pull --rebase`)",
                d.join(", ")
            ),
            GitFehler::KeinRemote(r) => {
                t!("git-Remote „{r}\" ist nicht eingerichtet (`git remote add {r} <url>`)", "the git remote “{r}” is not set up (`git remote add {r} <url>`)")
            }
            GitFehler::Befehl { befehl, meldung } => t!("`{befehl}` fehlgeschlagen: {meldung}", "`{befehl}` failed: {meldung}"),
        }
    }
}

impl fmt::Display for GitFehler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.text().fmt(f)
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

impl CommitInfo {
    pub(crate) fn signatur_setzen(&mut self, sig: String) {
        self.signiert = !sig.is_empty() && sig != "N";
        self.signatur_gueltig = sig == "G" || sig == "U";
        self.signatur = sig;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitStatus {
    pub aktiv: bool,
    /// Grund, warum git nicht aktiv ist
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grund: Option<Text>,
    /// Umsetzung (`cli` oder `libgit2`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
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
    /// Warnung zum Zustand, z. B. detached HEAD oder falscher Branch (Belegbar verweigert dann Schreiben)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnung: Option<Text>,
}

impl GitStatus {
    pub fn inaktiv(grund: Text) -> Self {
        GitStatus {
            aktiv: false,
            grund: Some(grund),
            backend: None,
            branch: None,
            remote: None,
            remote_url: None,
            ahead: None,
            behind: None,
            letzter_fetch: None,
            geaendert: None,
            letzter_commit: None,
            auto_push: None,
            warnung: None,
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
    /// Zusammenfassung
    pub meldung: Text,
}

// ---------------------------------------------------------------- Hilfen

/// Liegt `daten` in einem git-Repository (`.git` in diesem oder einem übergeordneten Verzeichnis)?
pub fn ist_repo(daten: &Path) -> bool {
    git_verzeichnis(daten).is_some()
}

/// git-Verzeichnis des Repositories, in dem `daten` liegt (`.git` bzw. bei `.git`-Datei das
/// dort genannte Verzeichnis).
pub fn git_verzeichnis(daten: &Path) -> Option<PathBuf> {
    let p = daten.canonicalize().unwrap_or_else(|_| daten.to_path_buf());
    let d = p.ancestors().map(|d| d.join(".git")).find(|g| g.exists())?;
    if d.is_dir() {
        return Some(d);
    }
    let text = std::fs::read_to_string(&d).ok()?;
    let ziel = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let ziel = Path::new(ziel);
    Some(if ziel.is_absolute() { ziel.to_path_buf() } else { d.parent()?.join(ziel) })
}

/// `~` bzw. `~/…` durch das Home-Verzeichnis ersetzen; relative Pfade ab `basis`.
pub fn pfad_aufloesen(pfad: &str, basis: &Path) -> PathBuf {
    let home = crate::system::home();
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

fn zeit_text(z: SystemTime) -> String {
    DateTime::<Local>::from(z).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

// ---------------------------------------------------------------- Umsetzungen

/// Elementare Operationen einer Umsetzung. Pfade in Argumenten sind relativ zum
/// Datenverzeichnis, in Ergebnissen relativ zum Repository (wie `git status --porcelain`).
pub(crate) trait Umsetzung: fmt::Debug {
    /// Aktuell ausgecheckter Branch; `None` bei detached HEAD.
    fn aktueller_branch(&self) -> GitErgebnis<Option<String>>;
    /// Dateien mit nicht committeten Änderungen; `unversioniert`: auch nicht verfolgte.
    fn geaenderte(&self, pfade: &[&str], unversioniert: bool) -> GitErgebnis<Vec<String>>;
    /// Committet genau diese Pfade (Nachricht aus Absätzen); `None` ohne Änderung.
    fn commit(&self, pfade: &[&str], absaetze: &[&str]) -> GitErgebnis<Option<String>>;
    /// Index für diese Pfade auf den Stand von HEAD (bzw. leer ohne Commits) zurücksetzen
    fn index_zuruecksetzen(&self, pfade: &[&str]) -> GitErgebnis<()>;
    fn remote_url(&self, remote: &str) -> GitErgebnis<Option<String>>;
    /// Schiebt `refs/heads/<branch>` zum Remote.
    fn push(&self, remote: &str, branch: &str) -> GitErgebnis<()>;
    fn fetch(&self, remote: &str) -> GitErgebnis<()>;
    fn hat_commits(&self) -> GitErgebnis<bool>;
    /// Gibt es diese Referenz (z. B. `refs/remotes/origin/main`)?
    fn ref_vorhanden(&self, name: &str) -> GitErgebnis<bool>;
    fn anzahl_commits(&self) -> GitErgebnis<u32>;
    /// (ahead, behind) gegenüber `upstream`; `None`, wenn es den nicht gibt.
    fn abstand(&self, upstream: &str) -> GitErgebnis<Option<(u32, u32)>>;
    fn letzter_fetch(&self) -> GitErgebnis<Option<SystemTime>>;
    fn verlauf(&self, n: usize) -> GitErgebnis<Vec<CommitInfo>>;
    /// fast-forward auf `upstream` (Arbeitskopie und Branch)
    fn vorspulen(&self, upstream: &str) -> GitErgebnis<()>;
    /// lokale Commits auf `upstream` neu anwenden; bei Konflikt unverändert lassen und
    /// [`GitFehler::Konflikt`] melden
    fn rebase(&self, upstream: &str) -> GitErgebnis<()>;
}

/// Klont `url` nach `ziel` (mit `deploy_key`/`known_hosts` aus `k`, Pfade ab `ziel`).
pub fn klonen(url: &str, ziel: &Path, k: &GitKonfig) -> GitErgebnis<()> {
    match k.backend() {
        Backend::Cli => cli::klonen(url, ziel, k),
        #[cfg(feature = "libgit2")]
        Backend::Libgit2 => lg2::klonen(url, ziel, k),
        #[cfg(not(feature = "libgit2"))]
        Backend::Libgit2 => Err(GitFehler::befehl("git clone", t!("ohne libgit2 gebaut", "built without libgit2"))),
    }
}

// ---------------------------------------------------------------- Git

/// Zugriff auf das git-Repository eines Datenverzeichnisses.
#[derive(Debug)]
pub struct Git {
    /// Datenverzeichnis; Pfade sind relativ dazu
    verzeichnis: PathBuf,
    konfig: GitKonfig,
    u: Box<dyn Umsetzung>,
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
        let u: Box<dyn Umsetzung> = match k.backend() {
            Backend::Cli => Box::new(cli::CliGit::oeffnen(daten, k)?),
            #[cfg(feature = "libgit2")]
            Backend::Libgit2 => Box::new(lg2::Lg2Git::oeffnen(daten, k)?),
            #[cfg(not(feature = "libgit2"))]
            Backend::Libgit2 => return Err(GitFehler::befehl("git", t!("Belegbar wurde ohne libgit2 gebaut", "Belegbar was built without libgit2"))),
        };
        Ok(Some(Git { verzeichnis: daten.to_path_buf(), konfig: k.clone(), u }))
    }

    pub fn konfig(&self) -> &GitKonfig {
        &self.konfig
    }

    /// Umgebungsvariablen des `git`-Programms für Netzwerkzugriffe: mit `deploy_key` (und
    /// `known_hosts`) ein passendes `GIT_SSH_COMMAND`.
    pub fn netz_umgebung(&self) -> Vec<(String, String)> {
        cli::netz_umgebung(&self.konfig, &self.verzeichnis)
    }

    /// Aktuell ausgecheckter Branch; `None` bei detached HEAD.
    pub fn aktueller_branch(&self) -> GitErgebnis<Option<String>> {
        self.u.aktueller_branch()
    }

    /// Branch, auf dem gearbeitet wird: aktueller Branch, der zu `[git] branch` passen muss.
    fn arbeits_branch(&self) -> GitErgebnis<String> {
        let aktuell = self.aktueller_branch()?;
        match (&self.konfig.branch, aktuell) {
            (Some(soll), Some(ist)) if soll.is_empty() || *soll == ist => Ok(ist),
            (Some(soll), ist) if !soll.is_empty() => Err(GitFehler::FalscherBranch { aktuell: ist, erwartet: soll.clone() }),
            (_, Some(ist)) => Ok(ist),
            (_, None) => Err(GitFehler::KeinBranch),
        }
    }

    /// Vor einem Schreibvorgang: richtiger Branch und keine nicht committeten Änderungen an
    /// den Dateien, die geschrieben werden (Pfade relativ zum Datenverzeichnis). Andere
    /// geänderte Dateien stören nicht.
    pub fn vor_schreiben_pruefen(&self, pfade: &[String]) -> GitErgebnis<()> {
        // auch ohne `[git] branch`: nie auf einem detached HEAD committen
        self.arbeits_branch()?;
        if pfade.is_empty() {
            return Ok(());
        }
        let p: Vec<&str> = pfade.iter().map(String::as_str).collect();
        let d = self.u.geaenderte(&p, true)?;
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
        let trailer = format!("{TRAILER}: {}", env!("CARGO_PKG_VERSION"));
        let mut absaetze = vec![betreff];
        if !text.trim().is_empty() {
            absaetze.push(text.trim());
        }
        absaetze.push(&trailer);
        Ok(self.u.commit(&p, &absaetze)?.map(|hash| Commit { hash, nachricht: betreff.to_string() }))
    }

    /// Nimmt die Pfade wieder aus dem Index (Stand von HEAD), z. B. nach einem fehlgeschlagenen
    /// Commit. Die Dateien selbst bleiben unverändert.
    pub fn index_zuruecksetzen(&self, pfade: &[String]) -> GitErgebnis<()> {
        if pfade.is_empty() {
            return Ok(());
        }
        let p: Vec<&str> = pfade.iter().map(String::as_str).collect();
        self.u.index_zuruecksetzen(&p)
    }

    /// Schiebt den Arbeits-Branch zum Remote.
    pub fn push(&self) -> GitErgebnis<()> {
        let branch = self.arbeits_branch()?;
        let remote = self.konfig.remote();
        if self.u.remote_url(remote)?.is_none() {
            return Err(GitFehler::KeinRemote(remote.into()));
        }
        self.u.push(remote, &branch)
    }

    /// Branch, Remote, ahead/behind (Stand des letzten fetch – es wird nicht gefetcht),
    /// geänderte Dateien und letzter Commit.
    pub fn status(&self) -> GitErgebnis<GitStatus> {
        let branch = self.aktueller_branch()?;
        let remote = self.konfig.remote().to_string();
        let remote_url = self.u.remote_url(&remote)?.map(|u| url_ohne_zugangsdaten(&u));
        let abstand = match (&branch, &remote_url) {
            (Some(b), Some(_)) => {
                let b = self.konfig.branch.as_deref().filter(|s| !s.is_empty()).unwrap_or(b);
                self.u.abstand(&format!("refs/remotes/{remote}/{b}"))?
            }
            _ => None,
        };
        Ok(GitStatus {
            aktiv: true,
            grund: None,
            backend: Some(self.konfig.backend()),
            branch,
            remote: remote_url.is_some().then_some(remote),
            remote_url,
            ahead: abstand.map(|a| a.0),
            behind: abstand.map(|a| a.1),
            letzter_fetch: self.u.letzter_fetch()?.map(zeit_text),
            geaendert: Some(self.u.geaenderte(&[], true)?),
            letzter_commit: self.verlauf(1)?.into_iter().next(),
            auto_push: Some(self.konfig.auto_push),
            warnung: self.arbeits_branch().err().map(|e| t!("{e} – Belegbar verweigert Schreibvorgänge und sync", "{e} – Belegbar refuses to write or sync")),
        })
    }

    /// Die letzten `n` Commits mit Signaturstatus und geänderten Dateien.
    pub fn verlauf(&self, n: usize) -> GitErgebnis<Vec<CommitInfo>> {
        if n == 0 || !self.u.hat_commits()? {
            return Ok(Vec::new());
        }
        self.u.verlauf(n)
    }

    /// Abgleich mit dem Remote: fetch; nur hinten → fast-forward; nur vorne → push;
    /// beides → rebase auf den Remote-Stand und push. Konflikte werden nie automatisch
    /// gelöst: der Rebase wird abgebrochen und die Dateien gemeldet.
    pub fn sync(&self) -> GitErgebnis<SyncErgebnis> {
        let branch = self.arbeits_branch()?;
        let remote = self.konfig.remote().to_string();
        if self.u.remote_url(&remote)?.is_none() {
            return Err(GitFehler::KeinRemote(remote));
        }
        self.u.fetch(&remote)?;
        let upstream = format!("refs/remotes/{remote}/{branch}");
        let ergebnis = |aktion, geholt, gepusht, meldung: Text| SyncErgebnis {
            aktion,
            branch: branch.clone(),
            remote: remote.clone(),
            geholt,
            gepusht,
            meldung,
        };

        let commits = |n: u32| anzahl(n, "commit", "commits");
        let geholt_text = |n: u32| {
            Text::neu(
                || format!("{n} Commit(s) von {remote}/{branch} übernommen."),
                || format!("Got {} from {remote}/{branch}.", commits(n)),
            )
        };

        if !self.u.hat_commits()? {
            // frisch geklontes oder angelegtes Repository ohne Commits
            if !self.u.ref_vorhanden(&upstream)? {
                return Ok(ergebnis(SyncAktion::Aktuell, 0, 0, t!("Noch keine Commits – nichts zu tun.", "No commits yet – nothing to do.")));
            }
            self.u.vorspulen(&upstream)?;
            let n = self.u.anzahl_commits()?;
            return Ok(ergebnis(SyncAktion::Vorgespult, n, 0, geholt_text(n)));
        }
        let Some((ahead, behind)) = self.u.abstand(&upstream)? else {
            // Branch gibt es auf dem Remote noch nicht
            let n = self.u.anzahl_commits()?;
            self.push()?;
            return Ok(ergebnis(SyncAktion::Gepusht, 0, n, Text::neu(
                || format!("Branch {branch} neu auf {remote} angelegt ({n} Commits)."),
                || format!("Created branch {branch} on {remote} ({}).", commits(n)),
            )));
        };

        match (ahead, behind) {
            (0, 0) => Ok(ergebnis(SyncAktion::Aktuell, 0, 0, t!("Bereits aktuell mit {remote}/{branch}.", "Already up to date with {remote}/{branch}."))),
            (0, b) => {
                self.u.vorspulen(&upstream)?;
                Ok(ergebnis(SyncAktion::Vorgespult, b, 0, geholt_text(b)))
            }
            (a, 0) => {
                self.push()?;
                let meldung = Text::neu(
                    || format!("{a} Commit(s) nach {remote}/{branch} gepusht."),
                    || format!("Pushed {} to {remote}/{branch}.", commits(a)),
                );
                Ok(ergebnis(SyncAktion::Gepusht, 0, a, meldung))
            }
            (a, b) => {
                // Rebase braucht eine saubere Arbeitskopie (nicht verfolgte Dateien stören nicht)
                let unsauber = self.u.geaenderte(&[], false)?;
                if !unsauber.is_empty() {
                    return Err(GitFehler::Unsauber(unsauber));
                }
                self.u.rebase(&upstream)?;
                self.push()?;
                Ok(ergebnis(
                    SyncAktion::Rebase,
                    b,
                    a,
                    Text::neu(
                        || format!("{b} Commit(s) von {remote}/{branch} übernommen, {a} lokale Commit(s) darauf neu angewandt und gepusht."),
                        || format!("Got {} from {remote}/{branch}, then put {} on top and pushed.", commits(b), anzahl(a, "local commit", "local commits")),
                    ),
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
    fn tilde_und_relativ() {
        let home = crate::system::home().unwrap();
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
        assert_eq!(k.backend(), if cfg!(target_os = "android") { Backend::Libgit2 } else { Backend::Cli });
    }

    #[test]
    fn lokale_einstellungen_ueberschreiben() {
        let mut k = GitKonfig { deploy_key: Some("a".into()), autor_name: Some("X".into()), ..Default::default() };
        k.lokal_anwenden(&GitLokal {
            backend: Some(Backend::Libgit2),
            deploy_key: Some("/app/key".into()),
            auto_push: Some(true),
            ..Default::default()
        });
        assert_eq!(k.backend(), Backend::Libgit2);
        assert_eq!(k.deploy_key.as_deref(), Some("/app/key"));
        assert_eq!(k.autor_name.as_deref(), Some("X"));
        assert!(k.auto_push);
        assert_eq!(k.signatur_key_pfad(Path::new("/d")), Some(PathBuf::from("/app/key")));

        let tmp = std::env::temp_dir().join(format!("belegbar-lokal-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join(".git")).unwrap();
        assert_eq!(GitLokal::laden(&tmp).unwrap(), None);
        let l = GitLokal { signieren: Some(true), known_hosts: Some("/app/kh".into()), ..Default::default() };
        l.speichern(&tmp).unwrap();
        assert_eq!(GitLokal::laden(&tmp).unwrap(), Some(l));
        std::fs::write(tmp.join(".git").join(LOKAL_DATEI), "[git]\nunbekannt = 1\n").unwrap();
        assert!(GitLokal::laden(&tmp).is_err());
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
