//! Umsetzung mit der eingebauten libgit2 (Standard auf Android, wo es kein `git` gibt).
//!
//! - SSH über libssh2 mit dem Deploy-Key (`[git] deploy_key`), sonst ssh-agent bzw.
//!   `~/.ssh/id_ed25519`; Host-Schlüssel gegen `[git] known_hosts` (trust on first use).
//! - Commits optional signiert (`[git] signieren`) im SSH-Format, siehe [`super::ssh`].
//! - `sync` bei Abweichung: die lokalen Commits werden der Reihe nach per 3-Wege-Cherry-Pick
//!   im Speicher auf den Remote-Stand übertragen (wie `git rebase`, Merge-Commits entfallen,
//!   leer gewordene Commits auch). Erst wenn alle konfliktfrei sind, werden Arbeitskopie und
//!   Branch umgestellt; bei einem Konflikt bleibt alles unverändert und die Dateien werden
//!   gemeldet.

use super::ssh;
use crate::sprache::Text;
use crate::t;
use super::{CommitInfo, GitErgebnis, GitFehler, GitKonfig, Umsetzung};
use chrono::{FixedOffset, TimeZone};
use git2::build::{CheckoutBuilder, RepoBuilder};
use git2::{
    CertificateCheckStatus, Cred, CredentialType, FetchOptions, FetchPrune, Index, ObjectType, Oid, PushOptions,
    RemoteCallbacks, Repository, Signature, Sort, StatusOptions,
};
#[cfg(windows)]
use libssh2_sys as _; // nur für das Feature openssl-on-win32, siehe Cargo.toml
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn fehler(befehl: &str) -> impl Fn(git2::Error) -> GitFehler + '_ {
    move |e| GitFehler::befehl(befehl, Text::auspacken(e.message()))
}

/// Eigene Meldung als Fehler von libgit2 (aus einem Callback); [`fehler`] packt beide Sprachen wieder aus.
fn eigener_fehler(m: &Text) -> git2::Error {
    git2::Error::from_str(&m.packen())
}

/// Zeitlimits für libgit2: 10 s bis zur Verbindung, 30 s ohne Daten. Ohne sie wartet ein Abgleich bei
/// schlechtem Empfang minutenlang. Beim Programmstart aufrufen, bevor git benutzt wird.
pub fn zeitlimits_setzen() {
    static EINMAL: std::sync::Once = std::sync::Once::new();
    // SAFETY: libgit2 schreibt hier nur zwei globale Ganzzahlen; `Once` schließt gleichzeitiges Schreiben
    // aus, und vor dem ersten git-Aufruf liest sie niemand.
    EINMAL.call_once(|| unsafe {
        let _ = git2::opts::set_server_connect_timeout_in_milliseconds(10_000);
        let _ = git2::opts::set_server_timeout_in_milliseconds(30_000);
    });
}

/// Liest den privaten Schlüssel selbst und übergibt ihn aus dem Speicher. `Cred::ssh_key` (libssh2 öffnet
/// die Datei) scheitert auf Android immer mit „Unable to open private key file": OpenSSL wird dort mit
/// `no-stdio` gebaut.
fn schluessel_aus_datei(user: &str, pfad: &Path) -> Result<Cred, git2::Error> {
    let schluessel = std::fs::read_to_string(pfad)
        .map_err(|e| eigener_fehler(&t!("SSH-Schlüssel {} nicht lesbar: {e}", "can’t read the SSH key {}: {e}", pfad.display())))?;
    Cred::ssh_key_from_memory(user, None, &schluessel, None)
}

/// Callbacks für Netzwerkzugriffe: Anmeldung und Host-Schlüssel.
fn callbacks<'a>(k: &GitKonfig, basis: &Path) -> RemoteCallbacks<'a> {
    let mut cb = RemoteCallbacks::new();
    let schluessel = k.deploy_key_pfad(basis);
    let known_hosts = k.known_hosts_pfad(basis);
    let mut versuche = 0;
    cb.credentials(move |_url, user, erlaubt| {
        versuche += 1;
        let user = user.unwrap_or("git");
        if erlaubt.contains(CredentialType::USERNAME) {
            return Cred::username(user);
        }
        if !erlaubt.contains(CredentialType::SSH_KEY) {
            return Err(eigener_fehler(&t!("nur SSH-Zugriff wird unterstützt", "only SSH access is supported")));
        }
        if versuche > 3 {
            return Err(eigener_fehler(&t!(
                "SSH-Anmeldung fehlgeschlagen – ist der Deploy-Key beim Git-Host (mit Schreibzugriff) eingetragen?",
                "SSH login failed – did you add the deploy key at your git host (with write access)?"
            )));
        }
        match &schluessel {
            Some(s) => schluessel_aus_datei(user, s),
            None if versuche == 1 => Cred::ssh_key_from_agent(user),
            None => {
                let home = crate::system::home().unwrap_or_default();
                schluessel_aus_datei(user, &home.join(".ssh/id_ed25519"))
            }
        }
    });
    cb.certificate_check(move |cert, host| {
        let (Some(kh), Some(hk)) = (&known_hosts, cert.as_hostkey()) else {
            return Ok(CertificateCheckStatus::CertificatePassthrough);
        };
        let Some(roh) = hk.hostkey() else {
            return Ok(CertificateCheckStatus::CertificatePassthrough);
        };
        match ssh::known_host_pruefen(kh, host, roh) {
            Ok(ssh::HostPruefung::Geaendert) => Err(eigener_fehler(&t!(
                "Host-Schlüssel von {host} hat sich geändert – Verbindung abgelehnt (known_hosts: {})",
                "the host key of {host} has changed – connection refused (known_hosts: {})",
                kh.display()
            ))),
            Ok(_) => Ok(CertificateCheckStatus::CertificateOk),
            Err(e) => Err(eigener_fehler(&e)),
        }
    });
    cb
}

pub(crate) fn klonen(url: &str, ziel: &Path, k: &GitKonfig) -> GitErgebnis<()> {
    let basis = ziel.parent().unwrap_or(Path::new("."));
    let mut fo = FetchOptions::new();
    fo.remote_callbacks(callbacks(k, basis));
    let repo = RepoBuilder::new().fetch_options(fo).clone(url, ziel).map_err(fehler("git clone"))?;
    if repo.head().is_err() {
        // leeres Remote: lokalen Branch wie git nach dem Standard-Branch des Remotes benennen
        let mut r = repo.find_remote("origin").map_err(fehler("git clone"))?;
        let vom_remote = r
            .connect_auth(git2::Direction::Fetch, Some(callbacks(k, basis)), None)
            .ok()
            .and_then(|v| v.default_branch().ok().and_then(|b| b.as_str().ok().map(String::from)));
        // ein leeres Repository nennt seinen Standard-Branch nicht immer: dann init.defaultBranch,
        // sonst „main" (Standard von GitHub, GitLab und Gitea)
        let name = vom_remote.unwrap_or_else(|| {
            let b = repo.config().ok().and_then(|c| c.get_string("init.defaultBranch").ok()).filter(|b| !b.is_empty());
            format!("refs/heads/{}", b.as_deref().unwrap_or("main"))
        });
        repo.set_head(&name).map_err(fehler("git clone"))?;
    }
    Ok(())
}

pub(crate) struct Lg2Git {
    repo: Repository,
    /// Datenverzeichnis relativ zur Arbeitskopie (meist leer)
    praefix: PathBuf,
    /// Datenverzeichnis (Basis relativer Schlüsselpfade)
    daten: PathBuf,
    konfig: GitKonfig,
}

impl std::fmt::Debug for Lg2Git {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lg2Git").field("repo", &self.repo.path()).field("praefix", &self.praefix).finish()
    }
}

impl Lg2Git {
    pub(crate) fn oeffnen(daten: &Path, k: &GitKonfig) -> GitErgebnis<Lg2Git> {
        let kein = || GitFehler::KeinRepo(daten.to_path_buf());
        let repo = Repository::discover(daten).map_err(|_| kein())?;
        let wd = repo.workdir().ok_or_else(kein)?.canonicalize().map_err(|_| kein())?;
        let d = daten.canonicalize().map_err(|_| kein())?;
        let praefix = d.strip_prefix(&wd).map_err(|_| kein())?.to_path_buf();
        Ok(Lg2Git { repo, praefix, daten: daten.to_path_buf(), konfig: k.clone() })
    }

    /// Pfad relativ zum Datenverzeichnis → relativ zum Repository, mit `/`
    fn repo_pfad(&self, p: &str) -> String {
        let r = self.praefix.join(p);
        r.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
    }

    fn workdir(&self) -> &Path {
        self.repo.workdir().expect("Arbeitskopie geprüft")
    }

    fn head_commit(&self) -> Option<git2::Commit<'_>> {
        self.repo.head().ok().and_then(|h| h.peel_to_commit().ok())
    }

    /// Referenz, auf die HEAD zeigt (`refs/heads/…`); `None` bei detached HEAD.
    fn head_ziel(&self) -> GitErgebnis<Option<String>> {
        let r = self.repo.find_reference("HEAD").map_err(fehler("git symbolic-ref HEAD"))?;
        Ok(r.symbolic_target().map_err(fehler("git symbolic-ref HEAD"))?.map(String::from))
    }

    /// Setzt den Branch (bzw. detached HEAD) auf `oid`.
    fn head_setzen(&self, oid: Oid, log: &str) -> GitErgebnis<()> {
        match self.head_ziel()? {
            Some(ziel) => self.repo.reference(&ziel, oid, true, log).map(|_| ()),
            None => self.repo.set_head_detached(oid),
        }
        .map_err(fehler("git update-ref HEAD"))
    }

    /// Autor/Committer: `[git] autor_*`, sonst user.name/user.email der git-Konfiguration,
    /// sonst „Belegbar".
    fn person(&self) -> GitErgebnis<Signature<'static>> {
        let cfg = self.repo.config().ok();
        let lesen = |s: &str| cfg.as_ref().and_then(|c| c.get_string(s).ok()).filter(|v| !v.is_empty());
        let name = self.konfig.autor_name.clone().filter(|n| !n.is_empty()).or_else(|| lesen("user.name")).unwrap_or("Belegbar".into());
        let email =
            self.konfig.autor_email.clone().filter(|m| !m.is_empty()).or_else(|| lesen("user.email")).unwrap_or("belegbar@localhost".into());
        Signature::now(&name, &email).map_err(fehler("git commit"))
    }

    /// Legt einen Commit an (signiert, wenn konfiguriert), ohne Referenzen zu ändern.
    fn commit_anlegen(
        &self,
        autor: &Signature<'_>,
        nachricht: &str,
        baum: &git2::Tree<'_>,
        eltern: &[&git2::Commit<'_>],
    ) -> GitErgebnis<Oid> {
        let committer = self.person()?;
        let puffer = self.repo.commit_create_buffer(autor, &committer, nachricht, baum, eltern).map_err(fehler("git commit"))?;
        let text = std::str::from_utf8(&puffer).map_err(|e| GitFehler::befehl("git commit", Text::roh(e)))?;
        if self.konfig.signieren == Some(true) {
            let schluessel = self.konfig.signatur_key_pfad(&self.daten).ok_or_else(|| {
                GitFehler::befehl(
                    "git commit -S",
                    t!("signieren = true, aber weder signatur_key noch deploy_key gesetzt", "signieren = true, but neither signatur_key nor deploy_key is set"),
                )
            })?;
            let sig = ssh::signieren(&schluessel, text.as_bytes()).map_err(|e| GitFehler::befehl("git commit -S", e))?;
            self.repo.commit_signed(text, &sig, Some("gpgsig")).map_err(fehler("git commit -S"))
        } else {
            let odb = self.repo.odb().map_err(fehler("git commit"))?;
            odb.write(ObjectType::Commit, text.as_bytes()).map_err(fehler("git commit"))
        }
    }

    /// Vertraute Signaturschlüssel: eigener Signaturschlüssel und `gpg.ssh.allowedSignersFile`.
    fn vertraute_schluessel(&self) -> Vec<ssh_key::PublicKey> {
        let mut v = Vec::new();
        if let Some(s) = self.konfig.signatur_key_pfad(&self.daten) {
            v.extend(ssh::schluessel_lesen(&s.with_extension("pub")));
        }
        if let Ok(cfg) = self.repo.config()
            && let Ok(p) = cfg.get_path("gpg.ssh.allowedSignersFile")
        {
            v.extend(ssh::schluessel_lesen(&p));
        }
        v
    }

    fn signatur_status(&self, oid: Oid, vertraut: &[ssh_key::PublicKey]) -> String {
        match self.repo.extract_signature(&oid, None) {
            Err(_) => "N".into(),
            Ok((sig, daten)) => match sig.as_str() {
                Ok(s) if s.trim_start().starts_with("-----BEGIN SSH SIGNATURE-----") => ssh::pruefen(s, &daten, vertraut).into(),
                _ => "E".into(), // z. B. OpenPGP: ohne gpg nicht prüfbar
            },
        }
    }

    fn dateien(&self, c: &git2::Commit<'_>) -> Vec<String> {
        let baum = c.tree().ok();
        let eltern_baum = match c.parent_count() {
            0 => None,
            1 => c.parent(0).ok().and_then(|p| p.tree().ok()),
            _ => return Vec::new(), // wie `git log --name-only`: keine Dateien bei Merges
        };
        let Ok(mut diff) = self.repo.diff_tree_to_tree(eltern_baum.as_ref(), baum.as_ref(), None) else {
            return Vec::new();
        };
        let _ = diff.find_similar(None);
        diff.deltas()
            .filter_map(|d| d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().replace('\\', "/")))
            .collect()
    }

    fn netz(&self) -> RemoteCallbacks<'static> {
        callbacks(&self.konfig, &self.daten)
    }
}

impl Umsetzung for Lg2Git {
    fn aktueller_branch(&self) -> GitErgebnis<Option<String>> {
        Ok(self.head_ziel()?.and_then(|z| z.strip_prefix("refs/heads/").map(String::from)))
    }

    fn geaenderte(&self, pfade: &[&str], unversioniert: bool) -> GitErgebnis<Vec<String>> {
        let mut o = StatusOptions::new();
        o.include_untracked(unversioniert).include_ignored(false).renames_head_to_index(false);
        // ohne Pfade wie `git status`: nicht verfolgte Verzeichnisse als `dir/`
        o.recurse_untracked_dirs(!pfade.is_empty());
        if !pfade.is_empty() {
            o.disable_pathspec_match(true);
            for p in pfade {
                o.pathspec(self.repo_pfad(p));
            }
        }
        let st = self.repo.statuses(Some(&mut o)).map_err(fehler("git status"))?;
        let mut d: Vec<String> = st
            .iter()
            .filter(|e| !e.status().is_ignored() && e.status() != git2::Status::CURRENT)
            .filter_map(|e| e.path().ok().map(String::from))
            .collect();
        d.dedup();
        Ok(d)
    }

    fn index_zuruecksetzen(&self, pfade: &[&str]) -> GitErgebnis<()> {
        let rel: Vec<String> = pfade.iter().map(|p| self.repo_pfad(p)).collect();
        match self.head_commit() {
            Some(h) => self.repo.reset_default(Some(h.as_object()), rel.iter()).map_err(fehler("git reset")),
            None => {
                let mut index = self.repo.index().map_err(fehler("git reset"))?;
                for p in &rel {
                    let _ = index.remove_path(Path::new(p));
                }
                index.write().map_err(fehler("git reset"))
            }
        }
    }

    fn commit(&self, pfade: &[&str], absaetze: &[&str]) -> GitErgebnis<Option<String>> {
        let rel: Vec<String> = pfade.iter().map(|p| self.repo_pfad(p)).collect();
        // 1. wie `git add -- <pfade>`: Index für genau diese Pfade aktualisieren
        let mut index = self.repo.index().map_err(fehler("git add"))?;
        for p in &rel {
            let r = if self.workdir().join(p).is_file() { index.add_path(Path::new(p)) } else { index.remove_path(Path::new(p)) };
            r.map_err(fehler("git add"))?;
        }
        index.write().map_err(fehler("git add"))?;
        // 2. wie `git commit --only -- <pfade>`: Baum = HEAD + genau diese Pfade
        let head = self.head_commit();
        let mut neu = Index::new().map_err(fehler("git commit"))?;
        if let Some(h) = &head {
            neu.read_tree(&h.tree().map_err(fehler("git commit"))?).map_err(fehler("git commit"))?;
        }
        for p in &rel {
            match index.get_path(Path::new(p), 0) {
                Some(e) => neu.add(&e).map_err(fehler("git commit"))?,
                None => {
                    let _ = neu.remove_path(Path::new(p));
                }
            }
        }
        let baum_id = neu.write_tree_to(&self.repo).map_err(fehler("git commit"))?;
        let unveraendert = match &head {
            Some(h) => h.tree_id() == baum_id,
            None => neu.is_empty(),
        };
        if unveraendert {
            return Ok(None);
        }
        let baum = self.repo.find_tree(baum_id).map_err(fehler("git commit"))?;
        let nachricht = format!("{}\n", absaetze.join("\n\n"));
        let autor = self.person()?;
        let eltern: Vec<&git2::Commit<'_>> = head.iter().collect();
        let oid = self.commit_anlegen(&autor, &nachricht, &baum, &eltern)?;
        self.head_setzen(oid, &format!("commit: {}", absaetze.first().unwrap_or(&"")))?;
        Ok(Some(oid.to_string()))
    }

    fn remote_url(&self, remote: &str) -> GitErgebnis<Option<String>> {
        Ok(self.repo.find_remote(remote).ok().and_then(|r| r.url().ok().map(String::from)))
    }

    fn push(&self, remote: &str, branch: &str) -> GitErgebnis<()> {
        let mut r = self.repo.find_remote(remote).map_err(fehler("git push"))?;
        let abgelehnt: RefCell<Option<String>> = RefCell::new(None);
        {
            let mut cb = self.netz();
            cb.push_update_reference(|name, status| {
                if let Some(s) = status {
                    *abgelehnt.borrow_mut() = Some(format!("{name}: {s}"));
                }
                Ok(())
            });
            let mut po = PushOptions::new();
            po.remote_callbacks(cb);
            let spec = format!("refs/heads/{branch}:refs/heads/{branch}");
            r.push(&[spec.as_str()], Some(&mut po)).map_err(fehler("git push"))?;
        }
        if let Some(a) = abgelehnt.into_inner() {
            return Err(GitFehler::befehl("git push", t!("abgelehnt: {a}", "rejected: {a}")));
        }
        // Remote-Tracking-Branch nachziehen (wie git push)
        if let Some(h) = self.head_commit() {
            let _ = self.repo.reference(&format!("refs/remotes/{remote}/{branch}"), h.id(), true, "update by push");
        }
        Ok(())
    }

    fn fetch(&self, remote: &str) -> GitErgebnis<()> {
        let mut r = self.repo.find_remote(remote).map_err(fehler("git fetch"))?;
        let mut fo = FetchOptions::new();
        fo.remote_callbacks(self.netz()).prune(FetchPrune::On);
        r.fetch(&[] as &[&str], Some(&mut fo), None).map_err(fehler("git fetch"))
    }

    fn hat_commits(&self) -> GitErgebnis<bool> {
        Ok(self.head_commit().is_some())
    }

    fn ref_vorhanden(&self, name: &str) -> GitErgebnis<bool> {
        Ok(self.repo.revparse_single(name).is_ok())
    }

    fn anzahl_commits(&self) -> GitErgebnis<u32> {
        let mut w = self.repo.revwalk().map_err(fehler("git rev-list"))?;
        w.push_head().map_err(fehler("git rev-list"))?;
        Ok(w.count() as u32)
    }

    fn abstand(&self, upstream: &str) -> GitErgebnis<Option<(u32, u32)>> {
        let (Some(h), Ok(u)) = (self.head_commit(), self.repo.refname_to_id(upstream)) else {
            return Ok(None);
        };
        let (a, b) = self.repo.graph_ahead_behind(h.id(), u).map_err(fehler("git rev-list"))?;
        Ok(Some((a as u32, b as u32)))
    }

    fn letzter_fetch(&self) -> GitErgebnis<Option<SystemTime>> {
        Ok(std::fs::metadata(self.repo.path().join("FETCH_HEAD")).and_then(|m| m.modified()).ok())
    }

    fn verlauf(&self, n: usize) -> GitErgebnis<Vec<CommitInfo>> {
        let mut w = self.repo.revwalk().map_err(fehler("git log"))?;
        w.push_head().map_err(fehler("git log"))?;
        w.set_sorting(Sort::TIME).map_err(fehler("git log"))?;
        let vertraut = self.vertraute_schluessel();
        let mut aus = Vec::new();
        for oid in w.take(n) {
            let oid = oid.map_err(fehler("git log"))?;
            let c = self.repo.find_commit(oid).map_err(fehler("git log"))?;
            let a = c.author();
            let zeit = a.when();
            let datum = FixedOffset::east_opt(zeit.offset_minutes() * 60)
                .and_then(|o| o.timestamp_opt(zeit.seconds(), 0).single())
                .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
                .unwrap_or_default();
            let kurz = c.as_object().short_id().ok().and_then(|b| b.as_str().ok().map(String::from)).unwrap_or_default();
            let mut info = CommitInfo {
                hash: oid.to_string(),
                kurz,
                datum,
                autor: a.name().unwrap_or("").into(),
                email: a.email().unwrap_or("").into(),
                betreff: c.summary().ok().flatten().unwrap_or("").into(),
                signatur: String::new(),
                signiert: false,
                signatur_gueltig: false,
                dateien: self.dateien(&c),
            };
            info.signatur_setzen(self.signatur_status(oid, &vertraut));
            aus.push(info);
        }
        Ok(aus)
    }

    fn vorspulen(&self, upstream: &str) -> GitErgebnis<()> {
        let f = fehler("git merge --ff-only");
        let ziel = self.repo.revparse_single(upstream).and_then(|o| o.peel_to_commit()).map_err(&f)?;
        let mut co = CheckoutBuilder::new();
        co.safe();
        self.repo.checkout_tree(ziel.as_object(), Some(&mut co)).map_err(&f)?;
        self.head_setzen(ziel.id(), &format!("merge {upstream}: Fast-forward"))
    }

    fn rebase(&self, upstream: &str) -> GitErgebnis<()> {
        let befehl = format!("git rebase {upstream}");
        let f = fehler(&befehl);
        let onto = self.repo.revparse_single(upstream).and_then(|o| o.peel_to_commit()).map_err(&f)?;
        let head = self.head_commit().ok_or_else(|| GitFehler::befehl(&befehl, t!("keine lokalen Commits", "no local commits")))?;
        let mut w = self.repo.revwalk().map_err(&f)?;
        w.push(head.id()).map_err(&f)?;
        w.hide(onto.id()).map_err(&f)?;
        w.set_sorting(Sort::TOPOLOGICAL | Sort::REVERSE).map_err(&f)?;
        let lokal: Vec<Oid> = w.collect::<Result<_, _>>().map_err(&f)?;

        // im Speicher übertragen; Arbeitskopie und Branch bleiben bis zum Schluss unverändert
        let mut basis = onto;
        for oid in lokal {
            let c = self.repo.find_commit(oid).map_err(&f)?;
            if c.parent_count() > 1 {
                continue; // Merge-Commits entfallen wie bei git rebase
            }
            let mut idx = self.repo.cherrypick_commit(&c, &basis, 0, None).map_err(&f)?;
            if idx.has_conflicts() {
                let mut d: Vec<String> = idx
                    .conflicts()
                    .map_err(&f)?
                    .filter_map(|k| k.ok())
                    .filter_map(|k| k.our.or(k.their).or(k.ancestor))
                    .map(|e| String::from_utf8_lossy(&e.path).into_owned())
                    .collect();
                d.sort();
                d.dedup();
                return Err(GitFehler::Konflikt(d));
            }
            let baum_id = idx.write_tree_to(&self.repo).map_err(&f)?;
            if baum_id == basis.tree_id() {
                continue; // leer geworden (schon auf dem Remote)
            }
            let baum = self.repo.find_tree(baum_id).map_err(&f)?;
            let nachricht = c.message_raw().unwrap_or("").to_string();
            let neu = self.commit_anlegen(&c.author(), &nachricht, &baum, &[&basis])?;
            basis = self.repo.find_commit(neu).map_err(&f)?;
        }
        let mut co = CheckoutBuilder::new();
        co.safe();
        self.repo.checkout_tree(basis.as_object(), Some(&mut co)).map_err(&f)?;
        self.head_setzen(basis.id(), &format!("rebase onto {upstream}"))
    }
}
