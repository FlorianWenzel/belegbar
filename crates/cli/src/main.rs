//! `belegbar` – kleine Buchhaltung im Beancount-Format für eine Firma

use anyhow::{Context, Result, anyhow, bail};
use belegbar_core::konfig::{self, Konfig};
use belegbar_core::git::CommitInfo;
use belegbar_core::{Direktive, Ledger, ustva};
use belegbar_import::Optionen;
use belegbar_import::bankdatei::Format;
use belegbar_server::{belege, klaeren};
use belegbar_server::dienste::{self, DienstFehler, Versioniert};
use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use rust_decimal::Decimal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "belegbar", version, about = "Belegbar – Buchhaltung im Beancount-Format: Kontoauszüge importieren, prüfen, UStVA")]
struct Cli {
    /// Datenverzeichnis (mit main.beancount und belegbar.toml). Sonst $BELEGBAR_DATEN, sonst
    /// Suche ab dem aktuellen Verzeichnis aufwärts nach belegbar.toml bzw. main.beancount.
    #[arg(long, global = true, value_name = "VERZEICHNIS")]
    daten: Option<PathBuf>,
    /// Änderungen nicht automatisch committen (auch für serve und mcp), wenn das
    /// Datenverzeichnis ein git-Repository ist
    #[arg(long, global = true)]
    kein_commit: bool,
    #[command(subcommand)]
    befehl: Befehl,
}

/// Datenverzeichnis und dessen Konfiguration
struct Daten {
    root: PathBuf,
    konfig: Konfig,
    /// Schreibvorgänge committen (nicht bei `--kein-commit`)
    commit: bool,
}

#[derive(Subcommand)]
enum Befehl {
    /// Kontoauszüge einlesen → journal/<jahr>/<jahr>-<monat>.beancount
    ///
    /// FYRST als PDF, andere Banken als CAMT.053 (XML oder ZIP), MT940 oder CSV (experimentell). Das Format wird am Inhalt
    /// erkannt. Ein weiterer Auszug desselben Monats → <jahr>-<monat>-b.beancount; schon gebuchte Umsätze werden ausgelassen.
    Import(ImportArgumente),
    /// Journal prüfen: Soll = Haben, Salden laut Auszug, ungeklärte Buchungen
    Pruefen,
    /// „Wofür war das?" – ungeklärte Buchungen auflisten und klären (auch schon geklärte ändern)
    ///
    /// Ohne Schlüssel: Liste der ungeklärten Buchungen. Nur mit Schlüssel: Konten und Vorschläge zu dieser Buchung.
    Klaeren(KlaerenArgumente),
    /// Kontensalden zu Beginn eines Tages (Standard: heute)
    Saldo {
        /// z. B. 2027-01-01 für den Stand zum 31.12.2026
        datum: Option<NaiveDate>,
    },
    /// Zahlen für die Umsatzsteuer-Voranmeldung, z. B. 2026-Q4
    Ustva {
        quartal: String,
        /// Vorsteuer des Quartals als Erstattungsanspruch verbuchen
        #[arg(long)]
        buchen: bool,
    },
    /// git: Stand des Datenverzeichnisses
    Git {
        #[command(subcommand)]
        befehl: GitBefehl,
    },
    /// Mit dem git-Remote abgleichen: fetch, dann fast-forward, push oder rebase + push
    Sync,
    /// Die letzten Commits (Änderungsverlauf) mit Signaturstatus und Dateien
    Verlauf {
        /// Anzahl Commits
        #[arg(short = 'n', default_value_t = 20)]
        n: usize,
    },
    /// MCP-Server über stdio (für Claude Code & Co.): JSON-RPC auf stdin/stdout, Meldungen auf stderr
    Mcp,
    /// Web-Oberfläche, REST-API und MCP-Endpunkt (/mcp) auf 127.0.0.1 starten
    Serve {
        #[arg(long, default_value_t = 7337)]
        port: u16,
        /// Verzeichnis der gebauten Web-Oberfläche. Sonst $BELEGBAR_WEB, sonst web/ neben dem Programm, sonst web/dist im Quellbaum.
        #[arg(long, value_name = "VERZEICHNIS")]
        web: Option<PathBuf>,
        /// Zugriffstoken für /api und /mcp verlangen (Authorization: Bearer …; die Oberfläche bekommt
        /// es automatisch). `auto` erzeugt eins und gibt es aus. Sonst $BELEGBAR_TOKEN; ohne: kein Token.
        #[arg(long, value_name = "TOKEN")]
        token: Option<String>,
    },
}

#[derive(clap::Args)]
struct ImportArgumente {
    #[arg(value_name = "DATEI")]
    dateien: Vec<PathBuf>,
    /// schon importierte Datei (Monatsdateien und abgelegte Datei) ersetzen
    #[arg(long)]
    force: bool,
    /// Kontostand nach dem letzten Umsatz, wenn eine CSV-Datei keinen nennt, z. B. 1234,56
    #[arg(long, value_name = "BETRAG", allow_hyphen_values = true, conflicts_with = "ohne_saldo")]
    schlusssaldo: Option<String>,
    /// CSV ohne Kontostand importieren: keine Saldenprüfung
    #[arg(long)]
    ohne_saldo: bool,
    /// PDF-Auszug, der zu einer CAMT-, MT940- oder CSV-Datei dazugelegt wird
    #[arg(long, value_name = "PDF")]
    auszug_pdf: Option<PathBuf>,
    /// nichts schreiben: zeigen, wie die Datei gelesen würde (bei CSV mit Zuordnung der Spalten)
    #[arg(long)]
    vorschau: bool,
    /// vorgeschlagene Zuordnung einer unbekannten CSV übernehmen und in belegbar.toml speichern (vorher --vorschau ansehen)
    #[arg(long)]
    csv_merken: bool,
}

#[derive(clap::Args)]
struct KlaerenArgumente {
    /// Schlüssel der Buchung, z. B. 2026-02-10/-3.00/1a2b3c4d
    buchung: Option<String>,
    /// Wofür: Kontoname, SKR04-Nummer oder Name laut Kontenplan
    #[arg(long, conflicts_with_all = ["neues_konto", "passt", "zuruecksetzen"])]
    konto: Option<String>,
    /// Neues Aufwandskonto mit diesem Namen anlegen
    #[arg(long, value_name = "NAME", conflicts_with_all = ["passt", "zuruecksetzen"])]
    neues_konto: Option<String>,
    /// SKR04-Nummer des neuen Kontos
    #[arg(long, value_name = "NUMMER", requires = "neues_konto")]
    skr04: Option<String>,
    /// enthaltene Umsatzsteuer: 19, 7 oder 0 (keine)
    #[arg(long, value_name = "SATZ", default_value = "0")]
    ust: Decimal,
    /// kurze Beschreibung (Buchungstext)
    #[arg(long)]
    text: Option<String>,
    /// Beleg aus dem Eingang im selben Schritt zuordnen (belege/eingang/…)
    #[arg(long, value_name = "DATEI")]
    beleg: Option<String>,
    /// bei diesem Empfänger künftig immer so (Eintrag in belegbar.toml)
    #[arg(long)]
    immer: bool,
    /// auch alle anderen ungeklärten Buchungen desselben Empfängers so klären
    #[arg(long)]
    auch_gleiche: bool,
    /// Konto stimmt schon: nur als geklärt markieren
    #[arg(long, conflicts_with = "zuruecksetzen")]
    passt: bool,
    /// wieder auf ungeklärt setzen
    #[arg(long)]
    zuruecksetzen: bool,
    /// Steueränderung in einem schon verbuchten UStVA-Quartal zulassen
    #[arg(long)]
    nachtrag: bool,
    /// nichts schreiben, nur zeigen
    #[arg(long)]
    nur_pruefen: bool,
}

#[derive(Subcommand)]
enum GitBefehl {
    /// Branch, Remote, ahead/behind (Stand des letzten fetch), geänderte Dateien, letzter Commit
    Status,
}

fn daten(explizit: Option<&Path>, commit: bool) -> Result<Daten> {
    let umgebung = std::env::var(konfig::UMGEBUNG).ok();
    let (root, _) = konfig::daten_finden(explizit, umgebung.as_deref(), &std::env::current_dir()?).map_err(|e| anyhow!(e))?;
    let root = root.canonicalize().unwrap_or(root);
    let konfig = Konfig::laden(&root).map_err(|e| anyhow!(e))?;
    Ok(Daten { root, konfig, commit })
}

fn dienst<T>(r: Result<T, DienstFehler>) -> Result<T> {
    r.map_err(|e| anyhow!(e.meldung))
}

/// Meldung zu Commit und Push eines Schreibvorgangs
fn versioniert_melden(d: &Daten, v: &Versioniert) {
    match &v.commit {
        Some(c) => println!("Commit {}: {}", &c.hash[..c.hash.len().min(7)], c.nachricht),
        None if !d.commit => println!("nicht committet (--kein-commit)"),
        None => {}
    }
    if let Some(f) = &v.push_fehler {
        println!("Achtung: Push fehlgeschlagen – der Commit ist lokal gespeichert, später `belegbar sync`: {f}");
    }
}

fn signatur(c: &CommitInfo) -> &'static str {
    match c.signatur.as_str() {
        "G" => "signiert ✓",
        "U" => "signiert (Schlüssel unbekannt)",
        "N" | "" => "unsigniert",
        "B" => "Signatur UNGÜLTIG",
        "E" => "signiert (nicht prüfbar)",
        _ => "signiert (abgelaufen/widerrufen)",
    }
}

fn git_status(d: &Daten) -> Result<bool> {
    let s = dienst(dienste::git_status(&d.root))?;
    if !s.aktiv {
        println!("git nicht aktiv: {}", s.grund.as_deref().unwrap_or_default());
        return Ok(true);
    }
    println!("Branch:   {}", s.branch.as_deref().unwrap_or("(detached HEAD)"));
    match (&s.remote, &s.remote_url) {
        (Some(r), Some(u)) => println!("Remote:   {r} {u}"),
        _ => println!("Remote:   keins eingerichtet"),
    }
    if let (Some(a), Some(b)) = (s.ahead, s.behind) {
        let stand = s.letzter_fetch.as_deref().map(|f| format!("Stand des letzten fetch {f}")).unwrap_or_else(|| "noch nie gefetcht".into());
        println!("Abstand:  ↑{a} ↓{b}  ({stand}; `belegbar sync` gleicht ab)");
    } else if s.remote.is_some() {
        println!("Abstand:  unbekannt (Branch auf dem Remote noch nicht bekannt)");
    }
    let geaendert = s.geaendert.unwrap_or_default();
    if geaendert.is_empty() {
        println!("Geändert: nichts");
    } else {
        println!("Geändert: {} Datei(en)", geaendert.len());
        for g in &geaendert {
            println!("  {g}");
        }
    }
    if let Some(c) = &s.letzter_commit {
        println!("Letzter:  {} {} {} [{}]", c.kurz, &c.datum[..c.datum.len().min(10)], c.betreff, signatur(c));
    }
    if s.auto_push == Some(true) {
        println!("auto_push ist an");
    }
    if let Some(w) = &s.warnung {
        println!("WARNUNG:  {w}");
    }
    Ok(true)
}

fn verlauf(d: &Daten, n: usize) -> Result<bool> {
    let v = dienst(dienste::verlauf(&d.root, n))?;
    if v.is_empty() {
        println!("Noch keine Commits.");
    }
    for c in &v {
        println!("{}  {}  {}  [{}]  {}", c.kurz, &c.datum[..c.datum.len().min(10)], c.autor, signatur(c), c.betreff);
        let zeigen = if c.dateien.len() > 8 { 6 } else { c.dateien.len() };
        for f in &c.dateien[..zeigen] {
            println!("           {f}");
        }
        if zeigen < c.dateien.len() {
            println!("           … und {} weitere Dateien", c.dateien.len() - zeigen);
        }
    }
    Ok(true)
}

fn sync(d: &Daten) -> Result<bool> {
    let s = dienst(dienste::sync(&d.root))?;
    println!("{}", s.sync.meldung);
    if let Some(p) = &s.pruefung {
        for f in &p.fehler {
            println!("FEHLER {}:{}  {}", f.datei, f.zeile, f.meldung);
        }
        println!("Prüfung nach dem Abgleich: {} Buchungen, {} Fehler", p.buchungen, p.fehler.len());
        return Ok(p.fehler.is_empty());
    }
    Ok(true)
}

fn import_vorschau(d: &Daten, pfad: &Path, o: &Optionen) -> Result<bool> {
    let v = dienst(dienste::import_vorschau(&d.root, (pfad, &pfad.display().to_string()), &Default::default(), o))?;
    println!("{}: {}{}", pfad.display(), v.format.kuerzel(), if v.experimentell { " (experimentell)" } else { "" });
    if v.format == Format::Pdf {
        println!("Für PDF-Auszüge gibt es keine Vorschau.");
        return Ok(true);
    }
    if let Some(c) = &v.csv {
        println!("{}", if c.bekannt { "CSV-Format bekannt:" } else { "CSV-Format unbekannt, Vorschlag für belegbar.toml (mit --csv-merken übernehmen oder angepasst eintragen):" });
        println!("\n[[import.csv]]\n{}", c.vorschlag.format.als_toml());
    }
    if let (Some(von), Some(bis)) = (v.von, v.bis) {
        println!("{} Umsätze {} – {}, Eingänge {} €, Ausgänge {} €", v.anzahl, von.format("%d.%m.%Y"), bis.format("%d.%m.%Y"), de(v.eingaenge), de(v.ausgaenge));
    }
    if let (Some(a), Some(n)) = (&v.alter_saldo, &v.neuer_saldo) {
        println!("Alter Saldo {a}, neuer Saldo {n}");
    }
    for u in &v.umsaetze {
        println!("  {} {:>12} €  {} — {}", u.datum, de(u.betrag), u.gegenpartei, u.text);
    }
    if v.anzahl > v.umsaetze.len() {
        println!("  … und {} weitere", v.anzahl - v.umsaetze.len());
    }
    if v.doppelt > 0 {
        println!("{} davon schon gebucht", v.doppelt);
    }
    for h in &v.hinweise {
        println!("Hinweis: {h}");
    }
    if v.saldo_fehlt && v.neuer_saldo.is_none() {
        println!("Die Datei nennt keinen Kontostand: beim Import --schlusssaldo <betrag> oder --ohne-saldo angeben.");
    }
    if let Some(f) = &v.fehler {
        println!("FEHLER {f}");
    }
    Ok(v.fehler.is_none())
}

fn import(d: &Daten, a: ImportArgumente) -> Result<bool> {
    if a.dateien.is_empty() {
        bail!("keine Datei angegeben");
    }
    let mut o = Optionen {
        force: a.force,
        csv: None,
        schlusssaldo: a.schlusssaldo.as_deref().map(belegbar_import::csv::eingabe).transpose().map_err(|e| anyhow!(e))?,
        ohne_saldo: a.ohne_saldo,
        auszug_pdf: a.auszug_pdf.map(|p| std::fs::read(&p).with_context(|| p.display().to_string())).transpose()?,
    };
    if a.vorschau {
        return a.dateien.iter().try_fold(true, |ok, p| Ok(import_vorschau(d, p, &o)? && ok));
    }
    if a.csv_merken {
        let [p] = a.dateien.as_slice() else { bail!("--csv-merken gilt für genau eine Datei") };
        let v = dienst(dienste::import_vorschau(&d.root, (p, &p.display().to_string()), &Default::default(), &o))?;
        if let Some(f) = v.fehler {
            bail!("{}: {f}", p.display());
        }
        o.csv = v.csv.filter(|c| !c.bekannt).map(|c| c.vorschlag.format);
    }
    let liste: Vec<(PathBuf, String)> = a.dateien.iter().map(|p| (p.clone(), p.display().to_string())).collect();
    let e = dienst(dienste::importieren_mit(&d.root, &liste, &o, d.commit))?;
    for i in &e.importiert {
        if i.uebersprungen {
            println!("übersprungen (existiert schon): {}", i.datei);
        } else {
            let mut hinweis = if i.offen > 0 { format!(", {} ungeklärt", i.offen) } else { String::new() };
            if i.doppelt > 0 {
                hinweis.push_str(&format!(", {} waren schon gebucht", i.doppelt));
            }
            if i.format.experimentell() {
                hinweis.push_str(&format!(", {}: experimentell", i.format.kuerzel()));
            }
            println!("importiert: {} ({} Buchungen{hinweis})", i.datei, i.buchungen);
        }
        for h in &i.hinweise {
            println!("Hinweis: {h}");
        }
    }
    if e.importiert.iter().any(|i| i.ohne_saldo && !i.uebersprungen) {
        println!("Achtung: ohne Kontostand importiert – diese Umsätze sind nicht gegen einen Saldo geprüft.");
    }
    versioniert_melden(d, &e.versioniert);
    Ok(true)
}

fn pruefen(d: &Daten) -> Result<bool> {
    let root = &d.root;
    belegbar_import::regeln::Regelwerk::neu(&d.konfig).map_err(|e| anyhow!("belegbar.toml: {e}"))?;
    let l = Ledger::load(&root.join(konfig::HAUPTDATEI));
    for f in &l.fehler {
        let q = f.quelle.datei.strip_prefix(root).unwrap_or(&f.quelle.datei);
        println!("FEHLER {}:{}  {}", q.display(), f.quelle.zeile, f.meldung);
    }
    let n = l.buchungen().count();
    let salden = l.direktiven.iter().filter(|d| matches!(d, Direktive::Saldo { .. })).count();
    let offen = klaeren::offene(&l, &d.konfig);
    println!("{n} Buchungen, {salden} Saldenprüfungen gegen Kontoauszüge, {} Fehler", l.fehler.len());
    for b in &offen {
        println!("  ungeklärt: {} {} — {}", b.datum, b.payee, b.text);
    }
    if !offen.is_empty() {
        println!("  → `belegbar klaeren` oder in der Oberfläche „Klären\"");
    }
    for w in dienste::warnungen(&l, &d.konfig) {
        println!("WARNUNG {w}");
    }
    let ohne = dienst(belege::ohne_beleg(root, &l, &d.konfig))?;
    if !ohne.is_empty() {
        println!("WARNUNG {} Buchung(en) ohne Beleg (Liste in der Oberfläche unter „Belege\")", ohne.len());
    }
    let eingang = dienste::belege_offen(root);
    if eingang > 0 {
        println!("WARNUNG {eingang} Beleg(e) ohne Buchung im Eingang");
    }
    if let Ok(s) = dienste::git_status(root)
        && let Some(w) = s.warnung
    {
        println!("WARNUNG git: {w}");
    }
    Ok(l.fehler.is_empty() && offen.is_empty())
}

fn klaeren(d: &Daten, x: KlaerenArgumente) -> Result<bool> {
    let root = &d.root;
    let Some(buchung) = x.buchung else {
        let offen = klaeren::offene(&Ledger::load(&root.join(konfig::HAUPTDATEI)), &d.konfig);
        if offen.is_empty() {
            println!("Keine ungeklärten Buchungen.");
        }
        for o in &offen {
            let wie = if o.bestaetigbar { "  (Konto steht schon fest: --passt)" } else { "" };
            println!("{:<36} {:>12} €  {} — {}{wie}", o.buchung, de(o.betrag), o.payee, o.text);
        }
        return Ok(true);
    };
    let art = x.konto.is_some() || x.neues_konto.is_some() || x.passt || x.zuruecksetzen;
    let info = if !art || x.auch_gleiche { Some(dienst(klaeren::auskunft(root, &buchung, x.beleg.as_deref()))?) } else { None };
    if let (false, Some(i)) = (art, &info) {
        println!("{}  {} — {}  {} €", i.datum.format("%d.%m.%Y"), i.payee, i.text, de(i.betrag));
        for p in &i.posten {
            println!("  bisher {:<44} {:>12} €", p.name, de(p.betrag));
        }
        for v in &i.vorschlaege {
            println!("  Vorschlag: {} ({})", v.konto, v.grund);
        }
        for g in &i.gleiche {
            println!("  ebenfalls ungeklärt: {} {}", g.buchung, g.text);
        }
        println!("Wofür war das? Mit --konto (und --ust 19 oder 7) angeben:");
        for k in i.konten.iter().filter(|k| k.passend) {
            println!("  {:>4}  {:<36} {}", k.skr04.as_deref().unwrap_or(""), k.konto, k.name);
        }
        return Ok(true);
    }
    let angaben = klaeren::Angaben {
        ust_satz: (x.konto.is_some() || x.neues_konto.is_some()).then_some(x.ust),
        konto: x.konto,
        neues_konto: x.neues_konto.map(|name| klaeren::NeuesKonto { name, skr04: x.skr04 }),
        text: x.text,
        immer: x.immer,
        muster: None,
        auch: info.into_iter().flat_map(|i| i.gleiche).map(|g| g.buchung).collect(),
        nachtrag_ok: x.nachtrag,
        bestaetigen: x.passt,
        zuruecksetzen: x.zuruecksetzen,
    };
    let (vorschau, versioniert) = match (&x.beleg, x.nur_pruefen) {
        (b, true) => (dienst(klaeren::vorschau(root, &buchung, &angaben, b.as_deref()))?, None),
        (Some(b), _) => {
            let r = dienst(belege::zuordnen_und_klaeren(root, b, &buchung, Some(&angaben), d.commit))?;
            println!("Beleg: {}", r.beleg.beleg.datei);
            if let Some(h) = &r.hinweis {
                println!("Hinweis: {h}");
            }
            (r.klaerung.context("Klärung fehlt im Ergebnis")?, Some(r.versioniert))
        }
        (None, _) => {
            let r = dienst(klaeren::klaeren(root, &buchung, &angaben, d.commit))?;
            (r.vorschau, Some(r.versioniert))
        }
    };
    for b in &vorschau.buchungen {
        println!("{} {} — {}{}", b.datum, b.payee, b.text, if b.ungeklaert { "  (ungeklärt)" } else { "" });
        for p in &b.posten {
            println!("  {:<44} {:>12} €", p.konto, de(p.betrag));
        }
    }
    if let Some(m) = &vorschau.muster {
        println!("Künftig immer so, wenn der Empfänger mit „{m}\" beginnt");
    }
    for h in vorschau.hinweise.iter().chain(&vorschau.immer_fehler) {
        println!("Hinweis: {h}");
    }
    for q in &vorschau.nachtrag {
        println!("Achtung: UStVA {q} ist schon verbucht – danach die Korrektur buchen: belegbar ustva {q} --buchen");
    }
    match &versioniert {
        Some(v) => versioniert_melden(d, v),
        None => println!("nur geprüft, nichts geschrieben"),
    }
    Ok(true)
}

fn saldo(root: &Path, datum: Option<NaiveDate>) -> Result<bool> {
    let l = Ledger::load(&root.join(konfig::HAUPTDATEI));
    let vor = datum.unwrap_or_else(|| chrono::Local::now().date_naive().succ_opt().unwrap());
    println!("Salden zu Beginn des {}", vor.format("%d.%m.%Y"));
    let mut summe = Decimal::ZERO;
    for (konto, (_, meta)) in &l.konten {
        let s = l.saldo(konto, vor);
        if s.is_zero() {
            continue;
        }
        summe += s;
        let nr = meta.get("skr04").map(String::as_str).unwrap_or("");
        println!("  {nr:>4}  {konto:<36} {:>12} €", de(s));
    }
    println!("  {:>4}  {:<36} {:>12} €  (muss 0 sein)", "", "Summe", de(summe));
    if !l.fehler.is_empty() {
        println!("Achtung: Journal hat {} Fehler – `belegbar pruefen`.", l.fehler.len());
    }
    Ok(l.fehler.is_empty())
}

fn quartal(spec: &str) -> Result<(i32, u32)> {
    let (j, q) = spec.to_uppercase().split_once("-Q").map(|(a, b)| (a.to_string(), b.to_string())).context("Format: 2026-Q4")?;
    let (j, n): (i32, u32) = (j.parse()?, q.parse()?);
    if ustva::grenzen(j, n).is_none() {
        bail!("Quartal 1–4");
    }
    Ok((j, n))
}

fn de(b: Decimal) -> String {
    format!("{b:.2}").replace('.', ",")
}

fn ustva(d: &Daten, spec: &str, buchen: bool) -> Result<bool> {
    let (j, n) = quartal(spec)?;
    let l = Ledger::load(&d.root.join(konfig::HAUPTDATEI));
    if !l.fehler.is_empty() {
        println!("Journal hat Fehler – erst `belegbar pruefen`.");
        return Ok(false);
    }
    let u = ustva::berechnen(&l, &d.konfig, j, n).map_err(|e| anyhow!(e))?;

    println!("Umsatzsteuer-Voranmeldung {n}. Quartal {j} ({} – {})", u.von.format("%d.%m."), u.bis.format("%d.%m.%Y"));
    println!("  Kz 81  Steuerpflichtige Umsätze 19 %            {:>10} €", de(u.kz81));
    if !u.ust81.is_zero() {
        println!("         Umsatzsteuer 19 %                        {:>10} €", de(u.ust81));
    }
    if !u.kz86.is_zero() || !u.ust86.is_zero() {
        println!("  Kz 86  Steuerpflichtige Umsätze 7 %             {:>10} €", de(u.kz86));
        println!("         Umsatzsteuer 7 %                         {:>10} €", de(u.ust86));
    }
    println!("  Kz 66  Vorsteuerbeträge aus Rechnungen          {:>10} €", de(u.kz66));
    println!("  Kz 83  Verbleibende Vorauszahlung               {:>10} €  (negativ = Erstattung)", de(u.kz83));
    for h in &u.hinweise {
        println!("Hinweis: {h}");
    }
    if u.gebucht && u.zu_buchen() {
        println!(
            "Achtung: nach der Abschlussbuchung kamen Buchungen hinzu – Nachtrag Kz 83: {} € (Korrektur mit --buchen)",
            de(u.nachtrag)
        );
    }

    if buchen {
        if !u.zu_buchen() {
            println!("Schon verbucht.");
            return Ok(true);
        }
        let g = dienst(dienste::ustva_buchen(&d.root, j, n, d.commit))?;
        println!("{} in {}", if u.gebucht { "Korrektur verbucht" } else { "verbucht" }, ustva::datei_rel(j));
        versioniert_melden(d, &g.versioniert);
    }
    Ok(true)
}

/// Startet Web-Oberfläche, REST-API und MCP-Endpunkt (nur 127.0.0.1).
fn serve(d: Daten, port: u16, web: Option<PathBuf>, token: Option<String>) -> Result<bool> {
    let web = web
        .or_else(|| std::env::var_os("BELEGBAR_WEB").map(PathBuf::from))
        // Release-Archiv: web/ liegt neben dem Programm
        .or_else(|| {
            let neben = std::env::current_exe().ok()?.parent()?.join("web");
            neben.join("index.html").exists().then_some(neben)
        })
        .unwrap_or_else(belegbar_server::standard_web);
    let token = token
        .or_else(|| std::env::var(belegbar_server::TOKEN_UMGEBUNG).ok())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let token = match token.as_deref() {
        Some("auto") => {
            let t = belegbar_server::token_erzeugen();
            println!("Zugriffstoken: {t}");
            println!("  MCP: claude mcp add --transport http belegbar http://127.0.0.1:{port}/mcp --header \"Authorization: Bearer {t}\"");
            Some(t)
        }
        _ => token,
    };
    tokio::runtime::Runtime::new()?.block_on(belegbar_server::starten(d.root, web, port, d.commit, token))?;
    Ok(true)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let ergebnis = daten(cli.daten.as_deref(), !cli.kein_commit).and_then(|d| match cli.befehl {
        Befehl::Import(a) => import(&d, a),
        Befehl::Pruefen => pruefen(&d),
        Befehl::Klaeren(x) => klaeren(&d, x),
        Befehl::Saldo { datum } => saldo(&d.root, datum),
        Befehl::Ustva { quartal, buchen } => ustva(&d, &quartal, buchen),
        Befehl::Git { befehl: GitBefehl::Status } => git_status(&d),
        Befehl::Sync => sync(&d),
        Befehl::Verlauf { n } => verlauf(&d, n),
        Befehl::Mcp => belegbar_server::stdio::starten(d.root, d.commit).map(|_| true),
        Befehl::Serve { port, web, token } => serve(d, port, web, token),
    });
    match ergebnis {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("Fehler: {e:#}");
            ExitCode::FAILURE
        }
    }
}
