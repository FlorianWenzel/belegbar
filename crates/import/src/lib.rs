//! Import von Bankdaten: FYRST-Kontoauszüge (PDF) → Buchungen im Beancount-Format.

pub mod fyrst;
pub mod regeln;
pub mod render;

use anyhow::{Context, Result, anyhow};
use belegbar_core::Konfig;
use regeln::Regelwerk;
use chrono::Datelike;
use std::path::Path;

/// Ergebnis des Imports eines Kontoauszugs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Importiert {
    /// Monatsdatei relativ zum Datenverzeichnis, z. B. `journal/2026/2026-11.beancount`
    pub datei: String,
    /// Anzahl Bankbewegungen im Auszug
    pub buchungen: usize,
    /// davon ohne sichere Regel (Flag `!`)
    pub offen: usize,
    /// Monatsdatei existierte schon und wurde nicht überschrieben
    pub uebersprungen: bool,
}

/// Liest einen FYRST-Auszug, legt das PDF unter `belege/bank/<jahr>/` ab (falls noch nicht
/// vorhanden) und schreibt `journal/<jahr>/<jahr>-<monat>.beancount` – eine bestehende
/// Monatsdatei nur mit `force`.
///
/// Die Buchungsregeln und das Bankkonto kommen aus der Konfiguration des Datenverzeichnisses.
pub fn importieren(root: &Path, pdf: &Path, force: bool, konfig: &Konfig) -> Result<Importiert> {
    let regeln = Regelwerk::neu(konfig).map_err(|e| anyhow!("belegbar.toml: {e}"))?;
    let a = fyrst::lesen(pdf)?;
    let jahr = a.bis.year();
    let beleg_rel = format!("belege/bank/{jahr}/Kontoauszug_{}_FYRST.pdf", a.bis.format("%Y-%m"));
    let ziel_pdf = root.join(&beleg_rel);
    std::fs::create_dir_all(ziel_pdf.parent().unwrap())?;
    if !ziel_pdf.exists() {
        std::fs::copy(pdf, &ziel_pdf).with_context(|| format!("kopieren nach {beleg_rel}"))?;
    }
    let datei_rel = format!("journal/{jahr}/{}.beancount", a.bis.format("%Y-%m"));
    let datei = root.join(&datei_rel);
    let buchungen = a.bewegungen.len();
    let offen = a.bewegungen.iter().filter(|b| !regeln.vorschlag(b).sicher).count();
    if datei.exists() && !force {
        return Ok(Importiert { datei: datei_rel, buchungen, offen, uebersprungen: true });
    }
    std::fs::create_dir_all(datei.parent().unwrap())?;
    std::fs::write(&datei, render::monatsdatei(&a, &beleg_rel, &regeln, &konfig.konten.bank))?;
    Ok(Importiert { datei: datei_rel, buchungen, offen, uebersprungen: false })
}
