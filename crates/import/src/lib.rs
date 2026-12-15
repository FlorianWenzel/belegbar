//! Import von Bankdaten → Buchungen im Beancount-Format: FYRST-Kontoauszüge (PDF, hier und in [`fyrst`]) sowie
//! CAMT.053, MT940 und CSV anderer Banken ([`bankdatei`], [`abgleich`]). [`planen_datei`] erkennt das Format am Inhalt.

pub mod abgleich;
pub mod bankdatei;
pub mod belegtext;
pub mod camt;
pub mod csv;
pub mod erechnung;
pub mod fyrst;
pub mod mt940;
pub mod pdftext;
pub mod regeln;
pub mod render;
pub mod zip;

use anyhow::{Context, Result, anyhow, bail};
use belegbar_core::klaerung::{self, Klaerung};
use belegbar_core::sprache::{Tag, Text};
use belegbar_core::konfig::CsvFormat;
use belegbar_core::{Konfig, t};
use abgleich::Eintrag;
use bankdatei::{Art, Format, Kontoauszug};
use regeln::Regelwerk;
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

/// Ergebnis des Imports eines Kontoauszugs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Importiert {
    /// Monatsdatei relativ zum Datenverzeichnis, z. B. `journal/2026/2026-11.beancount`
    /// (bei einem weiteren Auszug im selben Monat `…-b.beancount`)
    pub datei: String,
    /// abgelegtes PDF relativ zum Datenverzeichnis
    pub beleg: String,
    /// Monat des Auszugs, z. B. `2026-07`
    pub monat: String,
    /// Anzahl Bankbewegungen im Auszug
    pub buchungen: usize,
    /// davon ohne sichere Regel (Flag `!`)
    pub offen: usize,
    /// Monatsdatei existierte schon und wurde nicht überschrieben (bzw. alle Umsätze waren schon gebucht)
    pub uebersprungen: bool,
    pub format: Format,
    /// Umsätze der Datei, die schon im Journal standen und deshalb nicht noch einmal gebucht wurden
    pub doppelt: usize,
    /// ohne Kontostand importiert: keine Saldenprüfung
    pub ohne_saldo: bool,
    pub hinweise: Vec<Text>,
}

/// Geplanter Import eines Kontoauszugs bzw. eines Monats daraus: gelesen und geprüft, aber noch nichts geschrieben.
/// So lässt sich vorher feststellen, welche Dateien sich ändern werden (für git).
#[derive(Debug, Clone)]
pub struct Vorhaben {
    quelle: PathBuf,
    /// Monat des Auszugs, z. B. `2026-07`
    pub monat: String,
    /// Zeitraum des Auszugs
    pub von: NaiveDate,
    pub bis: NaiveDate,
    /// abgelegtes PDF relativ zum Datenverzeichnis
    pub beleg_rel: String,
    /// Monatsdatei relativ zum Datenverzeichnis
    pub datei_rel: String,
    /// PDF wird abgelegt (existiert noch nicht)
    pub beleg_kopieren: bool,
    /// Monatsdatei wird geschrieben (existiert noch nicht oder `force`)
    pub schreiben: bool,
    buchungen: usize,
    offen: usize,
    text: String,
    format: Format,
    doppelt: usize,
    ohne_saldo: bool,
    hinweise: Vec<Text>,
    /// Inhalt der Quelle, wenn er schon gelesen ist (alles außer FYRST-PDFs)
    inhalt: Option<Arc<Vec<u8>>>,
    /// zusätzlich abgelegte Datei (PDF-Auszug)
    anhang: Option<(String, Arc<Vec<u8>>)>,
    /// andere Monatsdateien, in denen eine Saldenprüfung auf den Vortag rückt: Datei und neuer Inhalt
    aendern: Vec<(String, String)>,
    /// dieselben Verschiebungen für folgende Dateien desselben Imports
    verschoben: Vec<abgleich::Verschoben>,
    /// Bankumsätze und Saldenprüfung der geplanten Datei, für folgende Dateien desselben Imports
    eintraege: Vec<Eintrag>,
    saldo: Option<(NaiveDate, Decimal)>,
}

impl Vorhaben {
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn buchungen(&self) -> usize {
        self.buchungen
    }
    pub fn offen(&self) -> usize {
        self.offen
    }
    pub fn doppelt(&self) -> usize {
        self.doppelt
    }
    pub fn hinweise(&self) -> &[Text] {
        &self.hinweise
    }

    /// Dateien, die [`Vorhaben::ausfuehren`] schreiben wird (relativ zum Datenverzeichnis).
    pub fn dateien(&self) -> Vec<String> {
        let mut d = Vec::new();
        if self.beleg_kopieren {
            d.push(self.beleg_rel.clone());
        }
        if self.schreiben {
            d.push(self.datei_rel.clone());
        }
        d.extend(self.anhang.iter().map(|(a, _)| a.clone()));
        d.extend(self.aendern.iter().map(|(a, _)| a.clone()));
        d
    }

    /// Monatsdatei nicht schreiben und PDF nicht ablegen (z. B. doppelt im selben Import).
    pub fn ueberspringen(&mut self) {
        self.schreiben = false;
        self.beleg_kopieren = false;
    }

    /// Legt das PDF ab und schreibt die Monatsdatei.
    pub fn ausfuehren(&self, root: &Path) -> Result<Importiert> {
        if self.beleg_kopieren {
            let ziel_pdf = root.join(&self.beleg_rel);
            std::fs::create_dir_all(ziel_pdf.parent().unwrap())?;
            // Erst vollständig lesen, dann schreiben: Ist die Quelle das bereits abgelegte PDF
            // (Neuimport mit --force), würde fs::copy die Datei auf 0 Bytes kürzen.
            let inhalt = match &self.inhalt {
                Some(i) => i.clone(),
                None => Arc::new(std::fs::read(&self.quelle).with_context(|| t!("lesen: {}", "reading {}", self.quelle.display()))?),
            };
            ablegen(&ziel_pdf, &inhalt, &self.beleg_rel)?;
        }
        if let Some((rel, inhalt)) = &self.anhang {
            ablegen(&root.join(rel), inhalt, rel)?;
        }
        if self.schreiben {
            let datei = root.join(&self.datei_rel);
            std::fs::create_dir_all(datei.parent().unwrap())?;
            std::fs::write(&datei, &self.text)?;
        }
        for (rel, text) in &self.aendern {
            std::fs::write(root.join(rel), text).with_context(|| rel.clone())?;
        }
        Ok(Importiert {
            datei: self.datei_rel.clone(),
            beleg: self.beleg_rel.clone(),
            monat: self.monat.clone(),
            buchungen: self.buchungen,
            offen: self.offen,
            uebersprungen: !self.schreiben,
            format: self.format,
            doppelt: self.doppelt,
            ohne_saldo: self.ohne_saldo,
            hinweise: self.hinweise.clone(),
        })
    }
}

/// Schreibt die Datei, außer sie liegt schon genau so da.
fn ablegen(ziel: &Path, inhalt: &[u8], rel: &str) -> Result<()> {
    if let Some(dir) = ziel.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::read(ziel).ok().as_deref() != Some(inhalt) {
        std::fs::write(ziel, inhalt).with_context(|| t!("kopieren nach {rel}", "copying to {rel}"))?;
    }
    Ok(())
}

/// Kopfzeile einer Monatsdatei mit dem Zeitraum des Auszugs, z. B.
/// `; FYRST-Kontoauszug 01.01.2026–30.01.2026`
static KOPF_ZEITRAUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^;.*Kontoauszug (\d{2})\.(\d{2})\.(\d{4})–(\d{2})\.(\d{2})\.(\d{4})").unwrap());
/// Monatsdateien aus anderen Formaten als PDF
static KOPF_FORMAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^; (CAMT|MT940|CSV)-Kontoauszug ").unwrap());
static KOPF_KONTO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^; Konto: (\S+)\s*$").unwrap());
static KOPF_QUELLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^; Quelle: (\S.*?)\s*$").unwrap());

/// Eine schon vorhandene (oder im selben Import geplante) Auszugsdatei.
#[derive(Debug, Clone)]
struct Vorhanden {
    datei_rel: String,
    /// Zeitraum laut Kopfzeile; `None` bei Dateien ohne erkennbaren Kopf
    zeitraum: Option<(NaiveDate, NaiveDate)>,
    /// abgelegtes PDF laut Kopfzeile (`; Quelle: …`)
    beleg_rel: Option<String>,
    /// im selben Import geplant (noch nicht geschrieben)
    geplant: bool,
    /// nicht aus einem PDF: Zeiträume dürfen sich überschneiden, siehe [`abgleich`]
    anderes_format: bool,
    /// Konto laut Kopfzeile
    konto: Option<String>,
}

fn kopf_lesen(text: &str) -> (Option<(NaiveDate, NaiveDate)>, Option<String>) {
    let mut zeitraum = None;
    let mut quelle = None;
    for z in text.lines().take(5) {
        if let Some(c) = KOPF_ZEITRAUM.captures(z) {
            let d = |t: &str, m: &str, j: &str| NaiveDate::from_ymd_opt(j.parse().ok()?, m.parse().ok()?, t.parse().ok()?);
            if let (Some(von), Some(bis)) = (d(&c[1], &c[2], &c[3]), d(&c[4], &c[5], &c[6])) {
                zeitraum = Some((von, bis));
            }
        }
        if let Some(c) = KOPF_QUELLE.captures(z) {
            quelle = Some(c[1].to_string());
        }
    }
    (zeitraum, quelle)
}

/// Alle Auszugsdateien `journal/<jahr>/<ziffer>….beancount` mit ihrem Zeitraum.
fn vorhandene(root: &Path) -> Result<Vec<Vorhanden>> {
    let mut v = Vec::new();
    let Ok(jahre) = std::fs::read_dir(root.join("journal")) else { return Ok(v) };
    for jahr in jahre.flatten().filter(|e| e.path().is_dir()) {
        for e in std::fs::read_dir(jahr.path())?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with(|c: char| c.is_ascii_digit()) || !name.ends_with(".beancount") {
                continue;
            }
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            let (zeitraum, beleg_rel) = kopf_lesen(&text);
            let datei_rel = format!("journal/{}/{name}", jahr.file_name().to_string_lossy());
            let kopf = |r: &Regex| text.lines().take(5).find_map(|z| r.captures(z).map(|c| c[1].to_string()));
            v.push(Vorhanden { datei_rel, zeitraum, beleg_rel, geplant: false, anderes_format: kopf(&KOPF_FORMAT).is_some(), konto: kopf(&KOPF_KONTO) });
        }
    }
    v.sort_by(|a, b| a.datei_rel.cmp(&b.datei_rel));
    Ok(v)
}


/// Liest einen FYRST-Auszug (mit Saldenabgleich) und plant den Import, ohne zu schreiben.
pub fn planen(root: &Path, pdf: &Path, force: bool, konfig: &Konfig) -> Result<Vorhaben> {
    planen_mit(root, pdf, force, konfig, &[])
}

/// Wie [`planen`], berücksichtigt aber die schon geplanten Auszüge desselben Imports (`frueher`).
///
/// Dateiname: `journal/<jahr>/<jahr>-<monat>.beancount` (Monat des Auszugsendes), PDF
/// `belege/bank/<jahr>/Kontoauszug_<jahr>-<monat>_FYRST.pdf`. Gibt es für den Monat schon eine Datei
/// eines **anderen** Auszugs (Zeitraum laut Kopfzeile), wird der neue als
/// `<jahr>-<monat>-b.beancount` (`-c`, …) mit dem PDF `Kontoauszug_<von>_bis_<bis>_FYRST.pdf`
/// geschrieben. Derselbe Auszug (gleicher Zeitraum) wird übersprungen bzw. mit `force` samt PDF
/// ersetzt. Überschneidet sich der Zeitraum mit einem anderen Auszug, ist das ein Fehler.
pub fn planen_mit(root: &Path, pdf: &Path, force: bool, konfig: &Konfig, frueher: &[Vorhaben]) -> Result<Vorhaben> {
    pdf_planen(root, pdf, &fyrst::lesen(pdf)?, force, konfig, frueher)
}

fn bekannte(root: &Path, frueher: &[Vorhaben]) -> Result<Vec<Vorhanden>> {
    let mut bekannt = vorhandene(root)?;
    bekannt.extend(frueher.iter().map(|v| Vorhanden {
        datei_rel: v.datei_rel.clone(),
        zeitraum: Some((v.von, v.bis)),
        beleg_rel: Some(v.beleg_rel.clone()),
        geplant: true,
        anderes_format: v.format != Format::Pdf,
        konto: None,
    }));
    Ok(bekannt)
}

fn regelwerk(konfig: &Konfig) -> Result<Regelwerk> {
    Regelwerk::neu(konfig).map_err(|e| anyhow!(Text::beide(|| format!("belegbar.toml: {e}"))))
}

fn pdf_planen(root: &Path, pdf: &Path, a: &fyrst::Auszug, force: bool, konfig: &Konfig, frueher: &[Vorhaben]) -> Result<Vorhaben> {
    let regeln = regelwerk(konfig)?;
    let jahr = a.bis.year();
    let monat = a.bis.format("%Y-%m").to_string();
    let bekannt = bekannte(root, frueher)?;

    let standard_datei = format!("journal/{jahr}/{monat}.beancount");
    let standard_beleg = format!("belege/bank/{jahr}/Kontoauszug_{monat}_FYRST.pdf");
    // (Datei, PDF, schon vorhanden/geplant als derselbe Auszug, im selben Import geplant)
    let gleich = bekannt
        .iter()
        .find(|b| b.zeitraum == Some((a.von, a.bis)))
        .or_else(|| bekannt.iter().find(|b| b.datei_rel == standard_datei && b.zeitraum.is_none()));
    let (datei_rel, beleg_rel, vorhanden, geplant) = if let Some(g) = gleich {
        let beleg = g.beleg_rel.clone().filter(|b| b.starts_with("belege/")).unwrap_or_else(|| standard_beleg.clone());
        (g.datei_rel.clone(), beleg, true, g.geplant)
    } else {
        if let Some(u) = bekannt.iter().find(|b| b.zeitraum.is_some_and(|(v, bi)| v <= a.bis && a.von <= bi)) {
            let (v, bi) = u.zeitraum.unwrap();
            bail!(t!(
                "Zeitraum {} – {} überschneidet sich mit dem schon importierten Auszug {} – {} ({}); dieselben Buchungen \
                 stünden doppelt im Journal",
                "the period {} – {} overlaps with the statement {} – {} that is already imported ({}); the same transactions \
                 would be in the journal twice",
                Tag(a.von),
                Tag(a.bis),
                Tag(v),
                Tag(bi),
                u.datei_rel
            ));
        }
        let belegt = |d: &str| bekannt.iter().any(|b| b.datei_rel == d) || root.join(d).exists();
        if !belegt(&standard_datei) {
            (standard_datei, standard_beleg, false, false)
        } else {
            let datei = ('b'..='z')
                .map(|z| format!("journal/{jahr}/{monat}-{z}.beancount"))
                .find(|d| !belegt(d))
                .ok_or_else(|| anyhow!(t!("zu viele Auszüge im Monat {monat}", "too many statements in the month {monat}")))?;
            let beleg = format!(
                "belege/bank/{jahr}/Kontoauszug_{}_bis_{}_FYRST.pdf",
                a.von.format("%Y-%m-%d"),
                a.bis.format("%Y-%m-%d")
            );
            (datei, beleg, false, false)
        }
    };
    let beleg_da = root.join(&beleg_rel).exists();
    let (schreiben, beleg_kopieren) = match (vorhanden, geplant) {
        (_, true) => (false, false),                         // doppelt im selben Import
        (true, false) => (force, force || !beleg_da),        // derselbe Auszug: nur mit force ersetzen
        (false, false) => (true, !beleg_da),
    };
    let bank = &konfig.konten.bank;
    let klaerungen = klaerungen_finden(root, a)?;
    let offen = |(i, b): (usize, &fyrst::Bewegung)| klaerungen[i].as_ref().map_or_else(|| !regeln.vorschlag(b).sicher, |k| k.offen);
    Ok(Vorhaben {
        quelle: pdf.to_path_buf(),
        beleg_kopieren,
        schreiben,
        buchungen: a.bewegungen.len(),
        offen: a.bewegungen.iter().enumerate().filter(|x| offen(*x)).count(),
        text: render::monatsdatei_mit(a, &beleg_rel, &regeln, bank, &klaerungen),
        monat,
        von: a.von,
        bis: a.bis,
        format: Format::Pdf,
        doppelt: 0,
        ohne_saldo: false,
        hinweise: vec![],
        inhalt: None,
        anhang: None,
        aendern: vec![],
        verschoben: vec![],
        eintraege: a.bewegungen.iter().map(|b| Eintrag::geplant(b, &render::bank_text(b), None, &datei_rel)).collect(),
        saldo: a.bis.succ_opt().map(|d| (d, a.neuer_saldo)),
        beleg_rel,
        datei_rel,
    })
}

/// Angaben zum Import einer Datei
#[derive(Debug, Clone, Default)]
pub struct Optionen {
    /// schon importierte Datei ersetzen
    pub force: bool,
    /// Zuordnung für eine CSV-Datei; sonst gilt die gespeicherte mit derselben Kopfzeile
    pub csv: Option<CsvFormat>,
    /// Kontostand nach dem letzten Umsatz, wenn die Datei keinen nennt
    pub schlusssaldo: Option<Decimal>,
    /// ausdrücklich ohne Kontostand importieren
    pub ohne_saldo: bool,
    /// PDF-Auszug, der zu der Datei dazugelegt wird
    pub auszug_pdf: Option<Vec<u8>>,
}

/// Liest die Umsätze einer Datei, die kein PDF ist (CAMT.053, auch im ZIP, MT940 oder CSV).
pub fn umsaetze_lesen(daten: &[u8], art: Art, o: &Optionen, konfig: &Konfig) -> Result<Kontoauszug> {
    let iban = konfig.import.iban.as_deref().and_then(belegbar_core::konfig::iban_normal);
    let mut k = match art {
        Art::Pdf => bail!(t!("PDF-Auszüge werden anders gelesen", "PDF statements are read differently")),
        Art::Xml => camt::lesen(daten, iban.as_deref())?,
        Art::Zip => camt::zip_lesen(daten, iban.as_deref())?,
        Art::Mt940 => mt940::lesen(daten, iban.as_deref())?,
        Art::Text => {
            let Some(f) = o.csv.as_ref().or_else(|| csv::bekannt(daten, &konfig.import.csv)) else {
                csv::vorschlagen(daten, &csv::Leseart::default())?; // sonst ist es gar keine Tabelle
                bail!(t!(
                    "dieses CSV-Format kennt Belegbar noch nicht – bitte in der Oberfläche unter „Import\" einmal die Spalten zuordnen \
                     (oder auf der Kommandozeile: --vorschau, --csv-merken)",
                    "Belegbar doesn’t know this CSV format yet – please match the columns once on the Import page \
                     (or on the command line: --vorschau, --csv-merken)"
                ));
            };
            csv::auswerten(daten, f)?
        }
    };
    if let Some(s) = o.schlusssaldo {
        csv::schlusssaldo(&mut k, s).map_err(|e| anyhow!(e))?;
    } else if k.salden.is_none() && !o.ohne_saldo {
        bail!(t!(
            "die Datei nennt keinen Kontostand – bitte den Schlusssaldo am {} angeben oder ausdrücklich ohne Saldenprüfung importieren",
            "the file doesn’t give a balance – please enter the closing balance on {} or explicitly import without a balance check",
            Tag(k.bis)
        ));
    }
    Ok(k)
}

/// Plant den Import einer beliebigen Datei: ein [`Vorhaben`] je Monatsdatei. Ein FYRST-PDF nimmt den Weg von
/// [`planen_mit`], außer es überschneidet sich mit Umsätzen aus anderen Formaten; alles andere geht durch [`abgleich`].
pub fn planen_datei(root: &Path, pfad: &Path, o: &Optionen, konfig: &Konfig, frueher: &[Vorhaben]) -> Result<Vec<Vorhaben>> {
    let daten = std::fs::read(pfad).with_context(|| t!("{} nicht lesbar", "can’t read {}", pfad.display()))?;
    let art = bankdatei::erkennen(&daten)?;
    let auszug = if art == Art::Pdf {
        if o.csv.is_some() || o.schlusssaldo.is_some() || o.auszug_pdf.is_some() {
            bail!(t!(
                "Zuordnung, Schlusssaldo und zusätzliches PDF gibt es nur für CAMT, MT940 und CSV",
                "column mapping, closing balance and an extra PDF are only for CAMT, MT940 and CSV"
            ));
        }
        let a = fyrst::lesen(pfad)?;
        if let (Some(i), Some(soll)) = (&a.iban, &konfig.import.iban)
            && !bankdatei::konto_gleich(i, &belegbar_core::konfig::iban_normal(soll).unwrap_or_default())
        {
            bail!(bankdatei::anderes_konto(i, soll));
        }
        let gemischt = bekannte(root, frueher)?.iter().any(|b| b.anderes_format && b.zeitraum.is_some_and(|(v, bi)| v <= a.bis && a.von <= bi));
        if !gemischt {
            return Ok(vec![pdf_planen(root, pfad, &a, o.force, konfig, frueher)?]);
        }
        abgleich::aus_pdf(a)
    } else {
        umsaetze_lesen(&daten, art, o, konfig)?
    };
    abgleich::planen(root, auszug, daten, o, konfig, frueher)
}

/// Sucht zu jeder Bewegung des Auszugs die gespeicherte Entscheidung (`klaerungen.toml`).
///
/// Maßgeblich ist der Schlüssel der Buchung; gleiche Buchungen zählen wie im Journal durch (`#2`, …).
/// Alle Buchungen eines Tages stehen im selben Auszug – sonst stimmten die Salden nicht –, deshalb
/// genügt es, im Auszug zu zählen. Findet sich zu einer Entscheidung keine Buchung mehr (z. B. anders
/// gelesener Banktext), gilt sie – wie bei den Belegen – für die einzige mit gleichem Datum und Betrag.
fn klaerungen_finden(root: &Path, a: &fyrst::Auszug) -> Result<Vec<Option<Klaerung>>> {
    let mut schluessel: Vec<String> = Vec::new();
    let mut zaehler: HashMap<String, usize> = HashMap::new();
    for b in &a.bewegungen {
        schluessel.push(schluessel_zaehlen(&mut zaehler, abgleich::schluessel_roh(b, &render::bank_text(b))));
    }
    klaerungen_zu(root, &schluessel, &a.bewegungen.iter().collect::<Vec<_>>(), &[])
}

fn schluessel_zaehlen(zaehler: &mut HashMap<String, usize>, roh: String) -> String {
    let n = zaehler.entry(roh.clone()).or_insert(0);
    *n += 1;
    if *n == 1 { roh } else { format!("{roh}#{n}") }
}

/// Entscheidungen zu den Bewegungen mit diesen Schlüsseln. `andere` sind Schlüssel von Buchungen, die unverändert im
/// Journal stehen: Ihre Entscheidungen gelten nie ersatzweise.
fn klaerungen_zu(root: &Path, schluessel: &[String], bewegungen: &[&fyrst::Bewegung], andere: &[&str]) -> Result<Vec<Option<Klaerung>>> {
    let alle = klaerung::alle(root).map_err(|e| anyhow!(e))?;
    let mut v: Vec<Option<Klaerung>> = schluessel.iter().map(|s| alle.iter().find(|k| k.buchung == *s).cloned()).collect();

    let roh = |s: &str| s.split('#').next().unwrap_or("").to_string();
    let datum_betrag = |s: &str| s.rsplit_once('/').map(|(d, _)| d.to_string());
    let vergeben = |k: &Klaerung| schluessel.iter().any(|s| roh(s) == roh(&k.buchung)) || andere.contains(&k.buchung.as_str());
    for k in alle.iter().filter(|k| !vergeben(k)) {
        let gleich: Vec<usize> = (0..schluessel.len()).filter(|i| datum_betrag(&schluessel[*i]) == datum_betrag(&k.buchung)).collect();
        let eindeutig = alle.iter().filter(|x| datum_betrag(&x.buchung) == datum_betrag(&k.buchung)).count() == 1;
        if let ([i], true) = (gleich.as_slice(), eindeutig) {
            v[*i] = Some(k.clone());
        }
    }
    for (k, b) in v.iter().zip(bewegungen) {
        if let Some(k) = k
            && k.posten.iter().map(|p| p.betrag).sum::<Decimal>() != -b.betrag
        {
            bail!(t!(
                "klaerungen.toml: die Posten zu {} ergeben nicht den Bankbetrag",
                "klaerungen.toml: the amounts for {} don’t add up to the amount at the bank",
                k.buchung
            ));
        }
    }
    Ok(v)
}

/// Liest einen FYRST-Auszug, legt das PDF unter `belege/bank/<jahr>/` ab (falls noch nicht
/// vorhanden) und schreibt `journal/<jahr>/<jahr>-<monat>.beancount` (siehe [`planen_mit`]) –
/// denselben Auszug noch einmal nur mit `force`.
///
/// Die Buchungsregeln und das Bankkonto kommen aus der Konfiguration des Datenverzeichnisses.
pub fn importieren(root: &Path, pdf: &Path, force: bool, konfig: &Konfig) -> Result<Importiert> {
    planen(root, pdf, force, konfig)?.ausfuehren(root)
}
