//! Import von Bankdaten: FYRST-Kontoauszüge (PDF) → Buchungen im Beancount-Format.

pub mod fyrst;
pub mod pdftext;
pub mod regeln;
pub mod render;

use anyhow::{Context, Result, anyhow};
use belegbar_core::Konfig;
use regeln::Regelwerk;
use chrono::Datelike;
use std::path::{Path, PathBuf};

/// Ergebnis des Imports eines Kontoauszugs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Importiert {
    /// Monatsdatei relativ zum Datenverzeichnis, z. B. `journal/2026/2026-11.beancount`
    pub datei: String,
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
            std::fs::copy(&self.quelle, &ziel_pdf).with_context(|| format!("kopieren nach {}", self.beleg_rel))?;
        }
        if self.schreiben {
            let datei = root.join(&self.datei_rel);
            std::fs::create_dir_all(datei.parent().unwrap())?;
            std::fs::write(&datei, &self.text)?;
        }
        Ok(Importiert {
            datei: self.datei_rel.clone(),
            monat: self.monat.clone(),
            buchungen: self.buchungen,
            offen: self.offen,
            uebersprungen: !self.schreiben,
        })
    }
}

/// Liest einen FYRST-Auszug (mit Saldenabgleich) und plant den Import, ohne zu schreiben.
pub fn planen(root: &Path, pdf: &Path, force: bool, konfig: &Konfig) -> Result<Vorhaben> {
    let regeln = Regelwerk::neu(konfig).map_err(|e| anyhow!("belegbar.toml: {e}"))?;
    let a = fyrst::lesen(pdf)?;
    let jahr = a.bis.year();
    let monat = a.bis.format("%Y-%m").to_string();
    let beleg_rel = format!("belege/bank/{jahr}/Kontoauszug_{monat}_FYRST.pdf");
    let datei_rel = format!("journal/{jahr}/{monat}.beancount");
    Ok(Vorhaben {
        quelle: pdf.to_path_buf(),
        beleg_kopieren: !root.join(&beleg_rel).exists(),
        schreiben: force || !root.join(&datei_rel).exists(),
        buchungen: a.bewegungen.len(),
        offen: a.bewegungen.iter().filter(|b| !regeln.vorschlag(b).sicher).count(),
        text: render::monatsdatei(&a, &beleg_rel, &regeln, &konfig.konten.bank),
        monat,
        beleg_rel,
        datei_rel,
    })
}

/// Liest einen FYRST-Auszug, legt das PDF unter `belege/bank/<jahr>/` ab (falls noch nicht
/// vorhanden) und schreibt `journal/<jahr>/<jahr>-<monat>.beancount` – eine bestehende
/// Monatsdatei nur mit `force`.
///
/// Die Buchungsregeln und das Bankkonto kommen aus der Konfiguration des Datenverzeichnisses.
pub fn importieren(root: &Path, pdf: &Path, force: bool, konfig: &Konfig) -> Result<Importiert> {
    planen(root, pdf, force, konfig)?.ausfuehren(root)
}
