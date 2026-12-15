//! Gemeinsame Logik für REST-API und MCP-Werkzeuge. Jeder Aufruf lädt das Journal neu
//! von der Platte (die Daten sind klein), damit Änderungen im Editor sofort sichtbar sind.

use chrono::{Datelike, NaiveDate};
use belegbar_core::git::{Commit, CommitInfo, Git, GitFehler, GitStatus, SyncErgebnis};
use belegbar_core::belege as ablage;
use belegbar_core::fristen::{self, Frist};
use belegbar_core::sprache::{Eur, Tag, anzahl};
use belegbar_core::{Direktive, Flag, Konfig, Konten, Ledger, Meta, Text, geld, klaerung, t, ustva};
use crate::{belege, klaeren};
use belegbar_core::konfig::{CsvFormat, DATEINAME};
use belegbar_import::bankdatei::{self, Art, Format};
use belegbar_import::{Importiert, Optionen, Vorhaben, csv};
use rust_decimal::Decimal;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Fehler mit HTTP-Status; im MCP-Werkzeug wird daraus ein Ergebnis mit `isError: true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DienstFehler {
    pub status: u16,
    pub meldung: Text,
}

impl DienstFehler {
    pub fn ungueltig(meldung: Text) -> Self {
        DienstFehler { status: 400, meldung }
    }
    pub fn unbekannt(meldung: Text) -> Self {
        DienstFehler { status: 404, meldung }
    }
    pub fn konflikt(meldung: Text) -> Self {
        DienstFehler { status: 409, meldung }
    }
    pub fn intern(meldung: Text) -> Self {
        DienstFehler { status: 500, meldung }
    }
}

pub type Ergebnis<T> = Result<T, DienstFehler>;

impl From<GitFehler> for DienstFehler {
    fn from(e: GitFehler) -> Self {
        DienstFehler { status: if e.ist_konflikt() { 409 } else { 500 }, meldung: e.text() }
    }
}

pub fn laden(root: &Path) -> Ledger {
    Ledger::load(&root.join(belegbar_core::konfig::HAUPTDATEI))
}

/// Liest `belegbar.toml` (bei jedem Aufruf neu, wie das Journal).
pub fn konfig(root: &Path) -> Ergebnis<Konfig> {
    Konfig::laden(root).map_err(DienstFehler::intern)
}

/// Pfad relativ zum Datenverzeichnis, immer mit `/`.
fn relativ(root: &Path, p: &Path) -> String {
    let r = p.strip_prefix(root).unwrap_or(p);
    r.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

// ---------------------------------------------------------------- Konfiguration

/// Firmendaten und Kontenrollen für Oberfläche und MCP-Clients (ohne Regeln).
#[derive(Debug, Serialize)]
pub struct KonfigInfo {
    pub firma: FirmaDto,
    pub konten: Konten,
    /// Anzahl Buchungsregeln für den Import
    pub regeln: usize,
}

#[derive(Debug, Serialize)]
pub struct FirmaDto {
    pub name: String,
    /// Kurzname, sonst `name`
    pub kurzname: String,
    pub rechtsform: Option<String>,
    pub finanzamt: String,
}

impl FirmaDto {
    fn aus(k: &Konfig) -> Self {
        FirmaDto {
            name: k.firma.name.clone(),
            kurzname: k.firma.anzeigename().to_string(),
            rechtsform: k.firma.rechtsform.clone(),
            finanzamt: k.firma.finanzamt.clone(),
        }
    }
}

pub fn konfig_info(root: &Path) -> Ergebnis<KonfigInfo> {
    let k = konfig(root)?;
    Ok(KonfigInfo { firma: FirmaDto::aus(&k), konten: k.konten.clone(), regeln: k.regeln.len() })
}

// ---------------------------------------------------------------- Status

#[derive(Debug, Serialize)]
pub struct Status {
    /// Firma laut `belegbar.toml`
    pub firma: FirmaDto,
    /// Kontenrollen laut `belegbar.toml` (Bank, Vorsteuer, …)
    pub konten: Konten,
    pub buchungen: usize,
    pub saldenpruefungen: usize,
    pub fehler: Vec<FehlerDto>,
    /// ungeklärte Buchungen: Flag `!` oder auf dem Sammelkonto
    pub offen: Vec<klaeren::Offen>,
    /// Warnungen, die kein Fehler im Journal sind (z. B. UStVA-Nachtrag nach dem Abschluss)
    pub warnungen: Vec<Text>,
    /// Aufwandsbuchungen ohne verknüpften Beleg (Hinweis, kein Fehler)
    pub ohne_beleg: usize,
    /// offene Belege im Eingang
    pub belege_offen: usize,
    /// kommende und gerade verstrichene Fristen
    pub fristen: Vec<Frist>,
}

/// Ohne Kontostand importierte Zeiträume, die auch keine spätere Saldenprüfung abdeckt
fn ungeprueft(l: &Ledger) -> impl Iterator<Item = Text> {
    l.direktiven.iter().filter_map(|d| match d {
        Direktive::Dokument { datum, konto, meta, quelle, .. } if meta.get("saldo").is_some_and(|s| s == "ungeprueft") => {
            let spaeter = l.direktiven.iter().any(|s| matches!(s, Direktive::Saldo { datum: d, konto: k, .. } if d > datum && k == konto));
            let datei = quelle.datei.file_name().unwrap_or_default().to_string_lossy().into_owned();
            (!spaeter).then(|| {
                t!(
                    "Die Umsätze in {datei} (bis {}) sind ohne Kontostand importiert und nicht gegen einen Saldo geprüft. Der nächste Auszug mit Saldo holt das nach.",
                    "The transactions in {datei} (until {}) were imported without a balance and are not checked against one. The next statement with a balance will do that.",
                    Tag(*datum)
                )
            })
        }
        _ => None,
    })
}

/// Warnungen zum Journal: Umsätze ohne Saldenprüfung und abgeschlossene Quartale, deren Steuerkonten wieder einen Rest haben.
pub fn warnungen(l: &Ledger, k: &Konfig) -> Vec<Text> {
    let nachtraege = ustva::offene_nachtraege(l, k)
        .into_iter()
        .map(|(q, n)| {
            t!(
                "UStVA {q} ist verbucht, aber die Steuerkonten des Quartals sind nicht mehr ausgeglichen (Nachtrag Kz 83: {}) – \
                 Korrektur mit `belegbar ustva {q} --buchen` bzw. „Verbuchen\" auf der UStVA-Seite",
                "The VAT return (UStVA) {q} is posted, but the VAT accounts of that quarter no longer balance (box 83 changes by {}) – \
                 post the correction on the VAT return page or with `belegbar ustva {q} --buchen`",
                Eur(n)
            )
        });
    ungeprueft(l).chain(nachtraege).collect()
}

#[derive(Debug, Serialize)]
pub struct FehlerDto {
    pub datei: String,
    pub zeile: usize,
    pub meldung: Text,
}

/// Anzahl offener Belege im Eingang
pub fn belege_offen(root: &Path) -> usize {
    ablage::alle(root).iter().filter(|b| b.datei.starts_with(ablage::EINGANG) && b.daten.status != ablage::BelegStatus::Ignoriert).count()
}

pub fn status(root: &Path) -> Ergebnis<Status> {
    let k = konfig(root)?;
    let l = laden(root);
    Ok(Status {
        firma: FirmaDto::aus(&k),
        konten: k.konten.clone(),
        buchungen: l.buchungen().count(),
        saldenpruefungen: l.direktiven.iter().filter(|d| matches!(d, belegbar_core::Direktive::Saldo { .. })).count(),
        fehler: l
            .fehler
            .iter()
            .map(|f| FehlerDto { datei: relativ(root, &f.quelle.datei), zeile: f.quelle.zeile, meldung: f.meldung.clone() })
            .collect(),
        offen: klaeren::offene(&l, &k),
        warnungen: warnungen(&l, &k),
        ohne_beleg: belege::ohne_beleg(root, &l, &k)?.len(),
        belege_offen: belege_offen(root),
        fristen: fristen::fristen(&k, &l, chrono::Local::now().date_naive()),
    })
}

// ---------------------------------------------------------------- Buchungen

#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub jahr: Option<i32>,
    pub monat: Option<u32>,
    /// ohne Beachtung der Groß-/Kleinschreibung in Payee, Text und Metadaten-Werten
    pub suche: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BuchungDto {
    pub datum: NaiveDate,
    pub flag: Flag,
    /// Flag `!` oder auf dem Sammelkonto: noch zu klären
    pub ungeklaert: bool,
    /// steht trotz `!` schon auf einem richtigen Konto („Passt so" genügt)
    pub bestaetigbar: bool,
    /// lässt sich mit „Wofür war das?" klären bzw. ändern
    pub klaerbar: bool,
    pub payee: String,
    pub text: String,
    pub meta: Meta,
    pub postings: Vec<PostingDto>,
    /// Kontoauszug
    pub beleg_url: Option<String>,
    /// stabiler Schlüssel der Buchung (für die Zuordnung von Belegen)
    pub schluessel: String,
    /// verknüpfte Rechnungen/Quittungen
    pub belege: Vec<BelegLink>,
    pub datei: String,
    pub zeile: usize,
}

#[derive(Debug, Serialize)]
pub struct BelegLink {
    pub datei: String,
    pub url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PostingDto {
    pub konto: String,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
}

/// `belege/bank/2026/x.pdf` → `/belege/bank/2026/x.pdf` (URL-kodiert); andere Pfade → `None`.
pub(crate) fn beleg_url(beleg: &str) -> Option<String> {
    let rel = beleg.trim_start_matches("./").trim_start_matches('/');
    if !rel.starts_with("belege/") || rel.split('/').any(|t| t == "..") {
        return None;
    }
    let mut url = String::new();
    for teil in rel.split('/') {
        url.push('/');
        for b in teil.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                url.push(b as char);
            } else {
                url.push_str(&format!("%{b:02X}"));
            }
        }
    }
    Some(url)
}

/// Buchungen nach Datum. Verknüpfte Belege erscheinen in `belege` und – wie bei Buchungen, die den Beleg
/// selbst nennen – als Metadatum `beleg_datei`, auch wenn die Verknüpfung in `belege.beancount` steht.
pub fn buchungen(root: &Path, f: &Filter) -> Vec<BuchungDto> {
    let l = laden(root);
    let k = konfig(root).unwrap_or_default();
    let bank = k.konten.bank.clone();
    let links = ablage::zuordnung(root, &l, &bank).belege;
    let suche = f.suche.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let mut out: Vec<BuchungDto> = ablage::schluessel_alle(&l, &bank)
        .into_iter()
        .filter(|(_, b)| f.jahr.is_none_or(|j| b.datum.year() == j))
        .filter(|(_, b)| f.monat.is_none_or(|m| b.datum.month() == m))
        .filter(|(_, b)| {
            suche.as_ref().is_none_or(|s| {
                b.payee.to_lowercase().contains(s)
                    || b.text.to_lowercase().contains(s)
                    || b.meta.values().any(|v| v.to_lowercase().contains(s))
            })
        })
        .map(|(schluessel, b)| BuchungDto {
            datum: b.datum,
            flag: b.flag,
            ungeklaert: klaerung::ist_ungeklaert(b, &k),
            bestaetigbar: b.flag == Flag::Pruefen && !klaerung::auf_sammelkonto(b, &k),
            klaerbar: klaeren::aenderbar(b, &k),
            payee: b.payee.clone(),
            text: b.text.clone(),
            meta: {
                let mut m = b.meta.clone();
                if let Some(d) = links.get(&schluessel).and_then(|d| d.first()) {
                    m.entry("beleg_datei".into()).or_insert_with(|| d.clone());
                }
                m
            },
            belege: links.get(&schluessel).into_iter().flatten().map(|d| BelegLink { datei: d.clone(), url: beleg_url(d) }).collect(),
            schluessel,
            postings: b
                .postings
                .iter()
                .map(|p| PostingDto { konto: p.konto.clone(), betrag: p.betrag.unwrap_or_default() })
                .collect(),
            beleg_url: b.meta.get("beleg").and_then(|s| beleg_url(s)),
            datei: relativ(root, &b.quelle.datei),
            zeile: b.quelle.zeile,
        })
        .collect();
    out.sort_by_key(|b| b.datum);
    out
}

// ---------------------------------------------------------------- Salden

#[derive(Debug, Serialize)]
pub struct Salden {
    /// Salden zu Beginn dieses Tages
    pub datum: NaiveDate,
    pub konten: Vec<KontoSaldo>,
    /// Summe aller Salden – muss 0 sein
    #[serde(serialize_with = "geld")]
    pub summe: Decimal,
}

#[derive(Debug, Serialize)]
pub struct KontoSaldo {
    pub konto: String,
    pub skr04: Option<String>,
    pub name: Option<String>,
    #[serde(serialize_with = "geld")]
    pub saldo: Decimal,
}

pub fn morgen() -> NaiveDate {
    chrono::Local::now().date_naive().succ_opt().unwrap()
}

pub fn salden(root: &Path, datum: Option<NaiveDate>) -> Salden {
    let l = laden(root);
    let datum = datum.unwrap_or_else(morgen);
    let mut summe = Decimal::ZERO;
    let mut konten = Vec::new();
    for (konto, (_, meta)) in &l.konten {
        let saldo = l.saldo(konto, datum);
        if saldo.is_zero() {
            continue;
        }
        summe += saldo;
        konten.push(KontoSaldo {
            konto: konto.clone(),
            skr04: meta.get("skr04").cloned(),
            name: meta.get("name").cloned(),
            saldo,
        });
    }
    Salden { datum, konten, summe }
}

// ---------------------------------------------------------------- UStVA

fn quartal_pruefen(quartal: u32) -> Ergebnis<()> {
    if (1..=4).contains(&quartal) { Ok(()) } else { Err(DienstFehler::ungueltig(t!("Quartal muss 1–4 sein", "the quarter must be 1–4"))) }
}

pub fn ustva(root: &Path, jahr: i32, quartal: u32) -> Ergebnis<ustva::Ustva> {
    quartal_pruefen(quartal)?;
    let k = konfig(root)?;
    let l = laden(root);
    ustva::berechnen(&l, &k, jahr, quartal).map_err(DienstFehler::konflikt)
}

/// Ergebnis der UStVA-Buchung: die Zahlen und der Commit
#[derive(Debug, Serialize)]
pub struct UstvaGebucht {
    #[serde(flatten)]
    pub ustva: ustva::Ustva,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

/// Verbucht den Abschluss des Quartals (alle Umsatzsteuer- und Vorsteuerkonten gegen die Forderung
/// bzw. Verbindlichkeit gegenüber dem Finanzamt) oder – wenn nach dem Abschluss noch Buchungen des
/// Quartals hinzugekommen sind – eine Korrekturbuchung über den Nachtrag. Schreibt ins Journal und
/// committet die Datei, wenn git aktiv ist und `commit` gilt.
pub fn ustva_buchen(root: &Path, jahr: i32, quartal: u32, commit: bool) -> Ergebnis<UstvaGebucht> {
    quartal_pruefen(quartal)?;
    let k = konfig(root)?;
    let l = laden(root);
    if !l.fehler.is_empty() {
        return Err(DienstFehler::konflikt(Text::neu(
            || format!("Journal hat {} Fehler – erst prüfen und beheben", l.fehler.len()),
            || format!("the journal has {} – check and fix it first", anzahl(l.fehler.len(), "error", "errors")),
        )));
    }
    let u = ustva::berechnen(&l, &k, jahr, quartal).map_err(DienstFehler::konflikt)?;
    if !u.zu_buchen() {
        return Err(DienstFehler::konflikt(t!(
            "UStVA {} ist schon verbucht (kein Nachtrag offen)",
            "the VAT return (UStVA) {} is already posted (no late changes)",
            u.kennung()
        )));
    }
    let gegen = ustva::gegenkonto(&u, &k);
    if !l.konten.contains_key(gegen) {
        return Err(DienstFehler::konflikt(t!(
            "Konto {gegen} ist nicht eröffnet – erst im Kontenplan anlegen (open-Direktive)",
            "account {gegen} is not opened – add it to the chart of accounts first (open directive)"
        )));
    }
    let git = git_zum_schreiben(root, &k, commit)?;
    let dateien = vec![ustva::datei_rel(jahr)];
    if let Some(g) = &git {
        g.vor_schreiben_pruefen(&dateien)?;
    }
    let sicherung = Sicherung::anlegen(root, &dateien)?;
    if let Err(e) = ustva::buchen(root, &u, &k) {
        sicherung.wiederherstellen();
        return Err(DienstFehler::intern(t!("Schreiben fehlgeschlagen: {e}", "writing failed: {e}")));
    }
    let (betreff, text) = if u.gebucht {
        (
            format!("UStVA Q{quartal}/{jahr} Korrektur verbucht (Nachtrag Kz 83: {} €)", komma(u.nachtrag)),
            format!("Korrektur {} nach dem Abschluss, gegen {gegen}", u.korrekturen + 1),
        )
    } else {
        (
            format!("UStVA Q{quartal}/{jahr} verbucht (Kz 66: {} €)", komma(u.kz66)),
            format!("Steuerkonten des Quartals gegen {gegen} ({}); Kz 83: {} €", k.firma.finanzamt, komma(u.kz83)),
        )
    };
    let versioniert = festhalten(git.as_ref(), &dateien, &betreff, &text, &sicherung)?;
    let l = laden(root);
    let ustva = ustva::berechnen(&l, &k, jahr, quartal).map_err(DienstFehler::intern)?;
    Ok(UstvaGebucht { ustva, versioniert })
}

/// `12.48` → `12,48`
pub(crate) fn komma(b: Decimal) -> String {
    format!("{b:.2}").replace('.', ",")
}

// ---------------------------------------------------------------- Import

/// Ergebnis eines Imports: je Kontoauszug eine Zeile und der Commit
#[derive(Debug, Serialize)]
pub struct ImportErgebnis {
    pub importiert: Vec<Importiert>,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

/// Importiert Kontoauszüge (PDF, CAMT.053, MT940, CSV mit gespeicherter Zuordnung) ohne weitere Angaben, siehe [`importieren_mit`].
pub fn importieren(root: &Path, dateien: &[(PathBuf, String)], force: bool, commit: bool) -> Ergebnis<ImportErgebnis> {
    importieren_mit(root, dateien, &Optionen { force, ..Default::default() }, commit)
}

/// Importiert Kontoauszüge. Alle Dateien werden zuerst gelesen und geprüft (Saldenabgleich);
/// erst wenn alle in Ordnung sind und keine der Zieldateien nicht committete Änderungen hat,
/// wird geschrieben – und bei aktivem git (und `commit`) genau ein Commit mit genau diesen
/// Dateien angelegt. Der Name neben dem Pfad dient nur den Fehlermeldungen. Eine Zuordnung in `o.csv` kommt im selben
/// Commit nach `belegbar.toml`.
pub fn importieren_mit(root: &Path, quellen: &[(PathBuf, String)], o: &Optionen, commit: bool) -> Ergebnis<ImportErgebnis> {
    if quellen.is_empty() {
        return Err(DienstFehler::ungueltig(t!("keine Datei angegeben", "no file given")));
    }
    if quellen.len() > 1 && (o.csv.is_some() || o.schlusssaldo.is_some() || o.auszug_pdf.is_some()) {
        return Err(DienstFehler::ungueltig(t!(
            "Zuordnung, Schlusssaldo und zusätzliches PDF gelten nur für eine einzelne Datei",
            "column mapping, closing balance and an extra PDF only work with a single file"
        )));
    }
    let k = konfig(root)?;
    belegbar_import::regeln::Regelwerk::neu(&k).map_err(|e| DienstFehler::intern(Text::beide(|| format!("belegbar.toml: {e}"))))?;
    let mut plaene: Vec<Vorhaben> = Vec::new();
    let mut aus: Vec<usize> = Vec::new();
    for (i, (pfad, name)) in quellen.iter().enumerate() {
        // dieselbe Datei mehrfach im selben Import: nur die erste zählt
        let v = belegbar_import::planen_datei(root, pfad, o, &k, &plaene).map_err(|e| DienstFehler::ungueltig(ohne_tmp(pfad, name, &e)))?;
        aus.extend(v.iter().map(|_| i));
        plaene.extend(v);
    }
    let toml = match &o.csv {
        Some(f) if !k.import.csv.contains(f) => Some(csv_merken(root, f)?),
        _ => None,
    };
    let mut dateien: Vec<String> = Vec::new();
    for d in plaene.iter().flat_map(Vorhaben::dateien).chain(toml.iter().map(|_| DATEINAME.to_string())) {
        if !dateien.contains(&d) {
            dateien.push(d);
        }
    }
    let git = git_zum_schreiben(root, &k, commit)?;
    if let Some(g) = &git {
        g.vor_schreiben_pruefen(&dateien)?;
    }
    let sicherung = Sicherung::anlegen(root, &dateien)?;
    let mut importiert = Vec::new();
    for (v, i) in plaene.iter().zip(&aus) {
        match v.ausfuehren(root) {
            Ok(e) => importiert.push(e),
            Err(e) => {
                sicherung.wiederherstellen();
                return Err(DienstFehler::intern(ohne_tmp(&quellen[*i].0, &quellen[*i].1, &e)));
            }
        }
    }
    if let Some(t) = &toml
        && let Err(e) = std::fs::write(root.join(DATEINAME), t)
    {
        sicherung.wiederherstellen();
        return Err(DienstFehler::intern(Text::roh(format!("{DATEINAME}: {e}"))));
    }
    let (mut betreff, mut text) = import_nachricht(&plaene, &importiert);
    if let (Some(f), true) = (&o.csv, toml.is_some()) {
        let zeile = format!("CSV-Format „{}\" in {DATEINAME} gespeichert", f.name);
        if betreff.is_empty() {
            betreff = zeile;
        } else {
            text = format!("{text}\n- {zeile}").trim().to_string();
        }
    }
    let versioniert = festhalten(git.as_ref(), &dateien, &betreff, &text, &sicherung)?;
    Ok(ImportErgebnis { importiert, versioniert })
}

/// `belegbar.toml` mit der Zuordnung `f`; eine ältere mit derselben Kopfzeile wird ersetzt, alles andere (auch
/// Kommentare) bleibt.
fn csv_merken(root: &Path, f: &CsvFormat) -> Ergebnis<String> {
    use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};
    let kaputt = |e: Text| DienstFehler::konflikt(Text::beide(|| format!("{DATEINAME}: {e}")));
    let alt = match std::fs::read_to_string(root.join(DATEINAME)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(DienstFehler::intern(Text::roh(format!("{DATEINAME}: {e}")))),
    };
    let mut doc: DocumentMut = alt.parse().map_err(|e: toml_edit::TomlError| kaputt(Text::roh(e)))?;
    let neu: DocumentMut = f.als_toml().parse().map_err(|e: toml_edit::TomlError| kaputt(Text::roh(e)))?;
    let mut neu: Table = neu.as_table().clone();
    neu.set_position(None);
    let ende = doc.trailing().as_str().unwrap_or_default().to_string();
    let anders = || kaputt(t!("`import.csv` steht nicht als [[import.csv]] in der Datei", "`import.csv` is not written as [[import.csv]] in the file"));
    let import = doc.entry("import").or_insert_with(|| {
        let mut t = Table::new();
        t.set_implicit(true);
        Item::Table(t)
    });
    let liste = import
        .as_table_mut()
        .ok_or_else(anders)?
        .entry("csv")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or_else(anders)?;
    let kopf = |t: &Table| t.get("kopf").and_then(Item::as_array).map(|a| a.iter().filter_map(|w| w.as_str().map(str::to_string)).collect::<Vec<_>>());
    match (0..liste.len()).find(|i| liste.get(*i).and_then(kopf).as_ref() == Some(&f.kopf)) {
        Some(i) => {
            let t = liste.get_mut(i).expect("gerade gefunden");
            let weg: Vec<String> = t.iter().map(|(k, _)| k.to_string()).filter(|k| !neu.contains_key(k)).collect();
            for k in weg {
                t.remove(&k);
            }
            for (k, v) in neu.iter() {
                match (t.get_mut(k).and_then(Item::as_value_mut), v.as_value()) {
                    // Kommentare hinter dem Wert behalten
                    (Some(a), Some(v)) => {
                        let mut v = v.clone();
                        *v.decor_mut() = a.decor().clone();
                        *a = v;
                    }
                    _ => {
                        t.insert(k, v.clone());
                    }
                }
            }
        }
        None => {
            // Kommentare am Dateiende bleiben über dem neuen Eintrag
            neu.decor_mut().set_prefix(if alt.trim().is_empty() { String::new() } else { format!("{ende}\n") });
            liste.push(neu);
            doc.set_trailing("");
        }
    }
    let text = doc.to_string();
    Konfig::aus_text(&text).map_err(kaputt)?;
    Ok(text)
}

// ---------------------------------------------------------------- Vorschau

/// Was ein Import täte, ohne etwas zu schreiben. `fehler` sagt, was noch fehlt oder nicht passt.
#[derive(Debug, Serialize)]
pub struct ImportVorschau {
    pub format: Format,
    pub experimentell: bool,
    /// nur bei CSV
    pub csv: Option<CsvVorschau>,
    /// die Datei nennt keinen Kontostand: Schlusssaldo angeben oder ausdrücklich ohne
    pub saldo_fehlt: bool,
    pub konto: Option<String>,
    pub von: Option<NaiveDate>,
    pub bis: Option<NaiveDate>,
    pub anzahl: usize,
    #[serde(serialize_with = "geld")]
    pub eingaenge: Decimal,
    #[serde(serialize_with = "geld")]
    pub ausgaenge: Decimal,
    pub alter_saldo: Option<String>,
    pub neuer_saldo: Option<String>,
    /// die ersten Umsätze
    pub umsaetze: Vec<UmsatzDto>,
    /// davon schon im Journal
    pub doppelt: usize,
    pub fehler: Option<Text>,
    pub hinweise: Vec<Text>,
}

#[derive(Debug, Serialize)]
pub struct CsvVorschau {
    #[serde(flatten)]
    pub vorschlag: csv::Vorschlag,
    /// Zuordnung ist schon gespeichert
    pub bekannt: bool,
}

#[derive(Debug, Serialize)]
pub struct UmsatzDto {
    pub datum: NaiveDate,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
    pub gegenpartei: String,
    pub text: String,
}

/// Umsätze in der Vorschau
const VORSCHAU_UMSAETZE: usize = 8;

/// Liest eine Datei und zeigt, was der Import täte. Bei CSV gilt `o.csv`, sonst die gespeicherte Zuordnung, sonst ein
/// Vorschlag nach `l`.
pub fn import_vorschau(root: &Path, (pfad, name): (&Path, &str), l: &csv::Leseart, o: &Optionen) -> Ergebnis<ImportVorschau> {
    let k = konfig(root)?;
    let ungueltig = |e: anyhow::Error| DienstFehler::ungueltig(ohne_tmp(pfad, name, &e));
    let daten = std::fs::read(pfad).map_err(|e| DienstFehler::ungueltig(Text::roh(format!("{name}: {e}"))))?;
    let art = bankdatei::erkennen(&daten).map_err(ungueltig)?;
    let mut v = ImportVorschau {
        format: match art {
            Art::Pdf => Format::Pdf,
            Art::Zip | Art::Xml => Format::Camt,
            Art::Mt940 => Format::Mt940,
            Art::Text => Format::Csv,
        },
        experimentell: art != Art::Pdf,
        csv: None,
        saldo_fehlt: false,
        konto: None,
        von: None,
        bis: None,
        anzahl: 0,
        eingaenge: Decimal::ZERO,
        ausgaenge: Decimal::ZERO,
        alter_saldo: None,
        neuer_saldo: None,
        umsaetze: vec![],
        doppelt: 0,
        fehler: None,
        hinweise: vec![],
    };
    let mut o = o.clone();
    if art == Art::Text {
        let geraten = l.trennzeichen.is_some() || l.zeichensatz.is_some() || l.kopfzeile.is_some();
        let bekannt = if o.csv.is_none() && !geraten { csv::bekannt(&daten, &k.import.csv).cloned() } else { None };
        let (vorschlag, bekannt) = match o.csv.as_ref().or(bekannt.as_ref()) {
            Some(f) => (csv::beschreiben(&daten, f), bekannt.is_some()),
            None => (csv::vorschlagen(&daten, l), false),
        };
        let vorschlag = vorschlag.map_err(ungueltig)?;
        o.csv = Some(vorschlag.format.clone());
        if vorschlag.datum_mehrdeutig {
            v.fehler = Some(t!(
                "Aus den Daten geht nicht hervor, ob zuerst der Tag oder der Monat steht. Bitte das Datumsformat wählen.",
                "The dates don’t show whether the day or the month comes first. Please choose the date format."
            ));
        }
        v.csv = Some(CsvVorschau { vorschlag, bekannt });
    }
    if art == Art::Pdf {
        return Ok(v);
    }
    let fehler = |e: anyhow::Error| Text::beide(|| format!("{e:#}").replace(&pfad.display().to_string(), name));
    let ohne = Optionen { ohne_saldo: true, schlusssaldo: None, ..o.clone() };
    let a = match belegbar_import::umsaetze_lesen(&daten, art, &ohne, &k) {
        Ok(a) => a,
        Err(e) => {
            v.fehler.get_or_insert(fehler(e));
            return Ok(v);
        }
    };
    v.saldo_fehlt = a.salden.is_none();
    (v.konto, v.von, v.bis, v.anzahl) = (a.konto.clone(), Some(a.von), Some(a.bis), a.umsaetze.len());
    for u in &a.umsaetze {
        let b = u.b.betrag;
        if b > Decimal::ZERO { v.eingaenge += b } else { v.ausgaenge += b }
    }
    v.umsaetze = a
        .umsaetze
        .iter()
        .take(VORSCHAU_UMSAETZE)
        .map(|u| UmsatzDto { datum: u.b.datum, betrag: u.b.betrag, gegenpartei: u.b.gegenpartei().to_string(), text: u.b.zeilen.iter().skip(1).cloned().collect::<Vec<_>>().join(" ") })
        .collect();
    let salden = a.salden.map(|s| (s.alt, s.neu)).or_else(|| o.schlusssaldo.map(|n| (n - a.summe(), n)));
    v.alter_saldo = salden.map(|s| belegbar_core::geld_text(s.0));
    v.neuer_saldo = salden.map(|s| belegbar_core::geld_text(s.1));
    let o = if o.schlusssaldo.is_some() { o } else { ohne };
    match belegbar_import::planen_datei(root, pfad, &o, &k, &[]) {
        Ok(p) => {
            v.doppelt = p.iter().map(Vorhaben::doppelt).sum();
            v.hinweise = p.iter().flat_map(|p| p.hinweise().to_vec()).collect();
        }
        Err(e) => {
            v.hinweise = a.hinweise;
            v.fehler.get_or_insert(fehler(e));
        }
    }
    Ok(v)
}

fn buchungen_text(n: usize) -> String {
    if n == 1 { "1 Buchung".into() } else { format!("{n} Buchungen") }
}

/// Commit-Nachricht eines Imports: Betreff und Text (eine Zeile je Auszug).
fn import_nachricht(plaene: &[Vorhaben], importiert: &[Importiert]) -> (String, String) {
    let neu: Vec<&Importiert> = importiert.iter().filter(|i| !i.uebersprungen).collect();
    let summe = buchungen_text(neu.iter().map(|i| i.buchungen).sum());
    let mut monate: Vec<&str> = neu.iter().map(|i| i.monat.as_str()).collect();
    monate.sort();
    // eine Datei kann mehrere Monate ergeben
    let mut quellen: Vec<&str> = neu.iter().map(|i| i.beleg.as_str()).collect();
    quellen.sort();
    quellen.dedup();
    let betreff = match monate.as_slice() {
        [] => {
            let belege: Vec<&str> = plaene.iter().filter(|p| p.beleg_kopieren).map(|p| p.monat.as_str()).collect();
            if belege.is_empty() { String::new() } else { format!("Kontoauszug abgelegt ({})", belege.join(", ")) }
        }
        [m] => format!("Import Kontoauszug {m} ({summe})"),
        [erster, .., letzter] if quellen.len() == 1 && erster != letzter => format!("Import Kontoauszug {erster} bis {letzter} ({summe})"),
        [m, ..] if quellen.len() == 1 => format!("Import Kontoauszug {m} ({summe})"),
        [erster, .., letzter] => format!("Import {} Kontoauszüge {erster} bis {letzter} ({summe})", quellen.len()),
    };
    let text = neu
        .iter()
        .map(|i| {
            let offen = if i.offen > 0 { format!(", {} ungeklärt", i.offen) } else { String::new() };
            format!("- {}: {}{offen}", i.datei, buchungen_text(i.buchungen))
        })
        .collect::<Vec<_>>()
        .join("\n");
    (betreff, text)
}

/// Fehlermeldung mit dem Namen des Uploads statt des Temporärpfads.
fn ohne_tmp(pfad: &Path, name: &str, e: &anyhow::Error) -> Text {
    Text::beide(|| {
        let mut m = format!("{e:#}").replace(&pfad.display().to_string(), name);
        if let Some(datei) = pfad.file_name().and_then(|f| f.to_str()) {
            m = m.replace(datei, name);
        }
        if m.starts_with(name) { m } else { format!("{name}: {m}") }
    })
}

// ---------------------------------------------------------------- git

/// Commit eines Schreibvorgangs (oder `null`, wenn git nicht aktiv ist bzw. nichts zu
/// committen war) und ggf. der Fehler beim automatischen Push.
#[derive(Debug, Serialize)]
pub struct Versioniert {
    pub commit: Option<Commit>,
    /// Push nach dem Commit fehlgeschlagen (`[git] auto_push`); der Commit bleibt erhalten
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_fehler: Option<Text>,
}

/// git für einen Schreibvorgang: `None`, wenn nicht aktiv oder `commit == false` (`--kein-commit`).
pub(crate) fn git_zum_schreiben(root: &Path, k: &Konfig, commit: bool) -> Ergebnis<Option<Git>> {
    if !commit {
        return Ok(None);
    }
    Ok(Git::oeffnen(root, &k.git)?)
}

/// Inhalt der Dateien vor einem Schreibvorgang, um ihn bei einem Fehler (z. B. fehlgeschlagener
/// Commit) vollständig zurückzunehmen.
pub(crate) struct Sicherung {
    dateien: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl Sicherung {
    pub(crate) fn anlegen(root: &Path, dateien: &[String]) -> Ergebnis<Sicherung> {
        let mut v = Vec::new();
        for d in dateien {
            let pfad = root.join(d);
            let inhalt = match std::fs::read(&pfad) {
                Ok(b) => Some(b),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(DienstFehler::intern(Text::roh(format!("{d}: {e}")))),
            };
            v.push((pfad, inhalt));
        }
        Ok(Sicherung { dateien: v })
    }

    /// Stellt den vorherigen Inhalt her (bzw. löscht neu angelegte Dateien); liefert Fehler als Text.
    pub(crate) fn wiederherstellen(&self) -> Vec<String> {
        let mut fehler = Vec::new();
        for (pfad, inhalt) in &self.dateien {
            let r = match inhalt {
                Some(b) => std::fs::write(pfad, b),
                None => match std::fs::remove_file(pfad) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    r => r,
                },
            };
            if let Err(e) = r {
                fehler.push(format!("{}: {e}", pfad.display()));
            }
        }
        fehler
    }
}

/// Committet die geschriebenen Dateien und pusht bei `auto_push`. Schlägt der Commit fehl, werden
/// die Dateien auf den Stand vor dem Schreiben zurückgesetzt und aus dem Index genommen.
pub(crate) fn festhalten(git: Option<&Git>, dateien: &[String], betreff: &str, text: &str, sicherung: &Sicherung) -> Ergebnis<Versioniert> {
    let Some(g) = git else {
        return Ok(Versioniert { commit: None, push_fehler: None });
    };
    let commit = match g.commit(dateien, betreff, text) {
        Ok(c) => c,
        Err(e) => {
            let mut rest = sicherung.wiederherstellen();
            if let Err(f) = g.index_zuruecksetzen(dateien) {
                rest.push(f.to_string());
            }
            let zustand = if rest.is_empty() {
                t!("nichts geändert – die Dateien sind wieder im vorherigen Zustand", "nothing changed – the files are back to how they were")
            } else {
                t!("Zurücksetzen unvollständig: {}", "undoing the change was incomplete: {}", rest.join("; "))
            };
            return Err(DienstFehler::intern(t!("Commit fehlgeschlagen ({zustand}): {e}", "commit failed ({zustand}): {e}")));
        }
    };
    let push_fehler = match &commit {
        Some(_) if g.konfig().auto_push => g.push().err().map(|e| e.text()),
        _ => None,
    };
    Ok(Versioniert { commit, push_fehler })
}

/// Ist git für dieses Datenverzeichnis aktiv? (für die MCP-Anleitung)
pub fn git_aktiv(root: &Path) -> bool {
    konfig(root).is_ok_and(|k| k.git.aktiv.unwrap_or_else(|| belegbar_core::git::ist_repo(root)))
}

fn git_oder_inaktiv(root: &Path) -> Ergebnis<Result<Git, Text>> {
    let k = konfig(root)?;
    Ok(match Git::oeffnen(root, &k.git)? {
        Some(g) => Ok(g),
        None if k.git.aktiv == Some(false) => Err(t!("in belegbar.toml abgeschaltet ([git] aktiv = false)", "it is turned off in belegbar.toml ([git] aktiv = false)")),
        None => Err(t!("das Datenverzeichnis liegt in keinem git-Repository", "the data folder is not in a git repository")),
    })
}

/// Status des Repositories; `{aktiv: false, grund}` wenn git nicht aktiv ist.
pub fn git_status(root: &Path) -> Ergebnis<GitStatus> {
    match git_oder_inaktiv(root)? {
        Ok(g) => Ok(g.status()?),
        Err(grund) => Ok(GitStatus::inaktiv(grund)),
    }
}

/// Die letzten `n` Commits (höchstens 500).
pub fn verlauf(root: &Path, n: usize) -> Ergebnis<Vec<CommitInfo>> {
    match git_oder_inaktiv(root)? {
        Ok(g) => Ok(g.verlauf(n.min(500))?),
        Err(grund) => Err(DienstFehler::konflikt(t!("git ist nicht aktiv: {grund}", "git is not active: {grund}"))),
    }
}

#[derive(Debug, Serialize)]
pub struct SyncAntwort {
    #[serde(flatten)]
    pub sync: SyncErgebnis,
    /// Prüfung des Journals nach übernommenen Commits (sonst nicht vorhanden)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pruefung: Option<Pruefung>,
}

#[derive(Debug, Serialize)]
pub struct Pruefung {
    pub buchungen: usize,
    pub fehler: Vec<FehlerDto>,
}

/// Abgleich mit dem Remote (fetch, dann fast-forward, push oder rebase); hat er Commits
/// übernommen, wird das Journal neu geprüft.
pub fn sync(root: &Path) -> Ergebnis<SyncAntwort> {
    let g = git_oder_inaktiv(root)?.map_err(|grund| DienstFehler::konflikt(t!("git ist nicht aktiv: {grund}", "git is not active: {grund}")))?;
    let sync = g.sync()?;
    let pruefung = (sync.geholt > 0).then(|| {
        let s = status(root);
        match s {
            Ok(s) => Pruefung { buchungen: s.buchungen, fehler: s.fehler },
            Err(e) => Pruefung {
                buchungen: 0,
                fehler: vec![FehlerDto { datei: belegbar_core::konfig::DATEINAME.into(), zeile: 0, meldung: e.meldung }],
            },
        }
    });
    Ok(SyncAntwort { sync, pruefung })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beleg_urls() {
        assert_eq!(beleg_url("belege/bank/2026/K_2026-01.pdf").as_deref(), Some("/belege/bank/2026/K_2026-01.pdf"));
        assert_eq!(beleg_url("belege/a b.pdf").as_deref(), Some("/belege/a%20b.pdf"));
        assert_eq!(beleg_url("../geheim.pdf"), None);
        assert_eq!(beleg_url("belege/../x"), None);
    }
}
