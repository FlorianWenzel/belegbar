//! Import von Bankdaten: FYRST-Kontoauszüge (PDF) → Buchungen im Beancount-Format.

pub mod belegtext;
pub mod erechnung;
pub mod fyrst;
pub mod pdftext;
pub mod regeln;
pub mod render;

use anyhow::{Context, Result, anyhow, bail};
use belegbar_core::klaerung::{self, Klaerung};
use belegbar_core::sprache::{Tag, Text};
use belegbar_core::{Konfig, belege, t};
use regeln::Regelwerk;
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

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
    /// Monatsdatei existierte schon und wurde nicht überschrieben
    pub uebersprungen: bool,
}

/// Geplanter Import eines Kontoauszugs: gelesen und geprüft, aber noch nichts geschrieben.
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
}

impl Vorhaben {
    /// Dateien, die [`Vorhaben::ausfuehren`] schreiben wird (relativ zum Datenverzeichnis).
    pub fn dateien(&self) -> Vec<String> {
        let mut d = Vec::new();
        if self.beleg_kopieren {
            d.push(self.beleg_rel.clone());
        }
        if self.schreiben {
            d.push(self.datei_rel.clone());
        }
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
            let inhalt = std::fs::read(&self.quelle).with_context(|| t!("lesen: {}", "reading {}", self.quelle.display()))?;
            if std::fs::read(&ziel_pdf).ok().as_ref() != Some(&inhalt) {
                std::fs::write(&ziel_pdf, &inhalt).with_context(|| t!("kopieren nach {}", "copying to {}", self.beleg_rel))?;
            }
        }
        if self.schreiben {
            let datei = root.join(&self.datei_rel);
            std::fs::create_dir_all(datei.parent().unwrap())?;
            std::fs::write(&datei, &self.text)?;
        }
        Ok(Importiert {
            datei: self.datei_rel.clone(),
            beleg: self.beleg_rel.clone(),
            monat: self.monat.clone(),
            buchungen: self.buchungen,
            offen: self.offen,
            uebersprungen: !self.schreiben,
        })
    }
}

/// Kopfzeile einer Monatsdatei mit dem Zeitraum des Auszugs, z. B.
/// `; FYRST-Kontoauszug 01.01.2026–30.01.2026`
static KOPF_ZEITRAUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^;.*Kontoauszug (\d{2})\.(\d{2})\.(\d{4})–(\d{2})\.(\d{2})\.(\d{4})").unwrap());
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
            v.push(Vorhanden { datei_rel, zeitraum, beleg_rel, geplant: false });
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
    let regeln = Regelwerk::neu(konfig).map_err(|e| anyhow!(Text::beide(|| format!("belegbar.toml: {e}"))))?;
    let a = fyrst::lesen(pdf)?;
    let jahr = a.bis.year();
    let monat = a.bis.format("%Y-%m").to_string();
    let mut bekannt = vorhandene(root)?;
    bekannt.extend(frueher.iter().map(|v| Vorhanden {
        datei_rel: v.datei_rel.clone(),
        zeitraum: Some((v.von, v.bis)),
        beleg_rel: Some(v.beleg_rel.clone()),
        geplant: true,
    }));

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
    let klaerungen = klaerungen_finden(root, &a)?;
    let offen = |(i, b): (usize, &fyrst::Bewegung)| klaerungen[i].as_ref().map_or_else(|| !regeln.vorschlag(b).sicher, |k| k.offen);
    Ok(Vorhaben {
        quelle: pdf.to_path_buf(),
        beleg_kopieren,
        schreiben,
        buchungen: a.bewegungen.len(),
        offen: a.bewegungen.iter().enumerate().filter(|x| offen(*x)).count(),
        text: render::monatsdatei_mit(&a, &beleg_rel, &regeln, bank, &klaerungen),
        monat,
        von: a.von,
        bis: a.bis,
        beleg_rel,
        datei_rel,
    })
}

/// Sucht zu jeder Bewegung des Auszugs die gespeicherte Entscheidung (`klaerungen.toml`).
///
/// Maßgeblich ist der Schlüssel der Buchung; gleiche Buchungen zählen wie im Journal durch (`#2`, …).
/// Alle Buchungen eines Tages stehen im selben Auszug – sonst stimmten die Salden nicht –, deshalb
/// genügt es, im Auszug zu zählen. Findet sich zu einer Entscheidung keine Buchung mehr (z. B. anders
/// gelesener Banktext), gilt sie – wie bei den Belegen – für die einzige mit gleichem Datum und Betrag.
fn klaerungen_finden(root: &Path, a: &fyrst::Auszug) -> Result<Vec<Option<Klaerung>>> {
    let alle = klaerung::alle(root).map_err(|e| anyhow!(e))?;
    let mut schluessel: Vec<String> = Vec::new();
    let mut zaehler: HashMap<String, usize> = HashMap::new();
    for b in &a.bewegungen {
        // wie der Schlüssel aus dem gelesenen Journal: dort steht ' statt "
        let roh = belege::schluessel_aus(b.datum, b.betrag, &render::bank_text(b).replace('"', "'"));
        let n = zaehler.entry(roh.clone()).or_insert(0);
        *n += 1;
        schluessel.push(if *n == 1 { roh } else { format!("{roh}#{n}") });
    }
    let mut v: Vec<Option<Klaerung>> = schluessel.iter().map(|s| alle.iter().find(|k| k.buchung == *s).cloned()).collect();

    let datum_betrag = |s: &str| s.rsplit_once('/').map(|(d, _)| d.to_string());
    for k in alle.iter().filter(|k| !zaehler.contains_key(k.buchung.split('#').next().unwrap_or(""))) {
        let gleich: Vec<usize> = (0..schluessel.len()).filter(|i| datum_betrag(&schluessel[*i]) == datum_betrag(&k.buchung)).collect();
        let eindeutig = alle.iter().filter(|x| datum_betrag(&x.buchung) == datum_betrag(&k.buchung)).count() == 1;
        if let ([i], true) = (gleich.as_slice(), eindeutig) {
            v[*i] = Some(k.clone());
        }
    }
    for (k, b) in v.iter().zip(&a.bewegungen) {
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
