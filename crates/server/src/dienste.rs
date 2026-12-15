//! Gemeinsame Logik für REST-API und MCP-Werkzeuge. Jeder Aufruf lädt das Journal neu
//! von der Platte (die Daten sind klein), damit Änderungen im Editor sofort sichtbar sind.

use chrono::{Datelike, NaiveDate};
use belegbar_core::{Flag, Konfig, Konten, Ledger, Meta, geld, ustva};
use belegbar_import::Importiert;
use rust_decimal::Decimal;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Fehler mit HTTP-Status; im MCP-Werkzeug wird daraus ein Ergebnis mit `isError: true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DienstFehler {
    pub status: u16,
    pub meldung: String,
}

impl DienstFehler {
    pub fn ungueltig(m: impl Into<String>) -> Self {
        DienstFehler { status: 400, meldung: m.into() }
    }
    pub fn konflikt(m: impl Into<String>) -> Self {
        DienstFehler { status: 409, meldung: m.into() }
    }
    pub fn intern(m: impl Into<String>) -> Self {
        DienstFehler { status: 500, meldung: m.into() }
    }
}

pub type Ergebnis<T> = Result<T, DienstFehler>;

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
    pub offen: Vec<OffenDto>,
}

#[derive(Debug, Serialize)]
pub struct FehlerDto {
    pub datei: String,
    pub zeile: usize,
    pub meldung: String,
}

#[derive(Debug, Serialize)]
pub struct OffenDto {
    pub datum: NaiveDate,
    pub payee: String,
    pub text: String,
}

pub fn status(root: &Path) -> Ergebnis<Status> {
    let k = konfig(root)?;
    let l = laden(root);
    let ungeklaert = &k.konten.ungeklaert;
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
        offen: l
            .buchungen()
            .filter(|b| b.flag == Flag::Pruefen || b.postings.iter().any(|p| &p.konto == ungeklaert))
            .map(|b| OffenDto { datum: b.datum, payee: b.payee.clone(), text: b.text.clone() })
            .collect(),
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
    pub payee: String,
    pub text: String,
    pub meta: Meta,
    pub postings: Vec<PostingDto>,
    pub beleg_url: Option<String>,
    pub datei: String,
    pub zeile: usize,
}

#[derive(Debug, Serialize)]
pub struct PostingDto {
    pub konto: String,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
}

/// `belege/bank/2026/x.pdf` → `/belege/bank/2026/x.pdf` (URL-kodiert); andere Pfade → `None`.
fn beleg_url(beleg: &str) -> Option<String> {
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

pub fn buchungen(root: &Path, f: &Filter) -> Vec<BuchungDto> {
    let l = laden(root);
    let suche = f.suche.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let mut out: Vec<BuchungDto> = l
        .buchungen()
        .filter(|b| f.jahr.is_none_or(|j| b.datum.year() == j))
        .filter(|b| f.monat.is_none_or(|m| b.datum.month() == m))
        .filter(|b| {
            suche.as_ref().is_none_or(|s| {
                b.payee.to_lowercase().contains(s)
                    || b.text.to_lowercase().contains(s)
                    || b.meta.values().any(|v| v.to_lowercase().contains(s))
            })
        })
        .map(|b| BuchungDto {
            datum: b.datum,
            flag: b.flag,
            payee: b.payee.clone(),
            text: b.text.clone(),
            meta: b.meta.clone(),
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
    if (1..=4).contains(&quartal) { Ok(()) } else { Err(DienstFehler::ungueltig("Quartal muss 1–4 sein")) }
}

pub fn ustva(root: &Path, jahr: i32, quartal: u32) -> Ergebnis<ustva::Ustva> {
    quartal_pruefen(quartal)?;
    let k = konfig(root)?;
    let l = laden(root);
    ustva::berechnen(&l, &k, jahr, quartal).ok_or_else(|| DienstFehler::ungueltig("ungültiges Quartal"))
}

/// Verbucht die Vorsteuer des Quartals als Erstattungsanspruch (schreibt ins Journal).
pub fn ustva_buchen(root: &Path, jahr: i32, quartal: u32) -> Ergebnis<ustva::Ustva> {
    quartal_pruefen(quartal)?;
    let k = konfig(root)?;
    let l = laden(root);
    if !l.fehler.is_empty() {
        return Err(DienstFehler::konflikt(format!(
            "Journal hat {} Fehler – erst prüfen und beheben",
            l.fehler.len()
        )));
    }
    let u = ustva::berechnen(&l, &k, jahr, quartal).ok_or_else(|| DienstFehler::ungueltig("ungültiges Quartal"))?;
    if u.gebucht {
        return Err(DienstFehler::konflikt(format!("UStVA {} ist schon verbucht", u.kennung())));
    }
    ustva::buchen(root, &u, &k).map_err(|e| DienstFehler::intern(format!("Schreiben fehlgeschlagen: {e}")))?;
    let l = laden(root);
    ustva::berechnen(&l, &k, jahr, quartal).ok_or_else(|| DienstFehler::intern("Neuberechnung fehlgeschlagen"))
}

// ---------------------------------------------------------------- Import

/// Importiert Kontoauszüge. Alle PDFs werden zuerst gelesen und geprüft (Saldenabgleich);
/// erst wenn alle in Ordnung sind, wird geschrieben. `namen` dient nur den Fehlermeldungen.
pub fn importieren(root: &Path, pdfs: &[(PathBuf, String)], force: bool) -> Ergebnis<Vec<Importiert>> {
    if pdfs.is_empty() {
        return Err(DienstFehler::ungueltig("kein PDF angegeben"));
    }
    let k = konfig(root)?;
    belegbar_import::regeln::Regelwerk::neu(&k).map_err(|e| DienstFehler::intern(format!("belegbar.toml: {e}")))?;
    for (pfad, name) in pdfs {
        belegbar_import::fyrst::lesen(pfad).map_err(|e| DienstFehler::ungueltig(ohne_tmp(pfad, name, &e)))?;
    }
    pdfs.iter()
        .map(|(pfad, name)| {
            belegbar_import::importieren(root, pfad, force, &k).map_err(|e| DienstFehler::intern(ohne_tmp(pfad, name, &e)))
        })
        .collect()
}

/// Fehlermeldung mit dem Namen des Uploads statt des Temporärpfads.
fn ohne_tmp(pfad: &Path, name: &str, e: &anyhow::Error) -> String {
    let mut m = format!("{e:#}").replace(&pfad.display().to_string(), name);
    if let Some(datei) = pfad.file_name().and_then(|f| f.to_str()) {
        m = m.replace(datei, name);
    }
    if m.starts_with(name) { m } else { format!("{name}: {m}") }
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
