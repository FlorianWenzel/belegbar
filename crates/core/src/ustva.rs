//! Umsatzsteuer-Voranmeldung (vierteljährlich): Vorsteuer des Quartals und deren
//! Abschlussbuchung als Erstattungsanspruch gegenüber dem Finanzamt.

use crate::konfig::Konfig;
use crate::ledger::Ledger;
use crate::model::geld;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Ustva {
    pub jahr: i32,
    pub quartal: u32,
    pub von: NaiveDate,
    pub bis: NaiveDate,
    /// Kz 66: Vorsteuerbeträge aus Rechnungen
    #[serde(serialize_with = "geld")]
    pub kz66: Decimal,
    /// Kz 83: verbleibende Vorauszahlung (negativ = Erstattung)
    #[serde(serialize_with = "geld")]
    pub kz83: Decimal,
    /// Abschlussbuchung (`ustva_abschluss: "<jahr>-Q<n>"`) existiert schon
    pub gebucht: bool,
}

impl Ustva {
    /// Kennung der Abschlussbuchung, z. B. `2026-Q4`
    pub fn kennung(&self) -> String {
        kennung(self.jahr, self.quartal)
    }
}

pub fn kennung(jahr: i32, quartal: u32) -> String {
    format!("{jahr}-Q{quartal}")
}

/// Erster und letzter Tag eines Quartals; `None` bei Quartal außerhalb 1–4.
pub fn grenzen(jahr: i32, quartal: u32) -> Option<(NaiveDate, NaiveDate)> {
    if !(1..=4).contains(&quartal) {
        return None;
    }
    let start = NaiveDate::from_ymd_opt(jahr, 3 * quartal - 2, 1)?;
    let ende = if quartal == 4 {
        NaiveDate::from_ymd_opt(jahr, 12, 31)
    } else {
        NaiveDate::from_ymd_opt(jahr, 3 * quartal + 1, 1).and_then(|d| d.pred_opt())
    }?;
    Some((start, ende))
}

/// Vorsteuer des Quartals (Konto `konten.vorsteuer_19`) ohne die eigene Abschlussbuchung.
/// `None` bei ungültigem Quartal.
pub fn berechnen(l: &Ledger, k: &Konfig, jahr: i32, quartal: u32) -> Option<Ustva> {
    let (von, bis) = grenzen(jahr, quartal)?;
    let soll = kennung(jahr, quartal);
    let mut kz66 = Decimal::ZERO;
    let mut gebucht = false;
    for b in l.buchungen().filter(|b| b.datum >= von && b.datum <= bis) {
        if b.meta.get("ustva_abschluss") == Some(&soll) {
            gebucht = true;
            continue;
        }
        kz66 += b.betrag(&k.konten.vorsteuer_19);
    }
    Some(Ustva { jahr, quartal, von, bis, kz66, kz83: -kz66, gebucht })
}

/// Relativer Pfad der Datei mit den Abschlussbuchungen eines Jahres.
pub fn datei_rel(jahr: i32) -> String {
    format!("journal/{jahr}/ustva.beancount")
}

/// Text der Abschlussbuchung (Vorsteuer → Forderung gegen das Finanzamt, Payee `firma.finanzamt`).
pub fn abschlussbuchung(u: &Ustva, k: &Konfig) -> String {
    let eur = |b: Decimal| format!("{b:.2} EUR");
    format!(
        "\n{} * {} \"UStVA Q{}/{} — Vorsteuer als Erstattungsanspruch\"\n  ustva_abschluss: \"{}\"\n  {:<40} {:>14}\n  {:<40} {:>14}\n",
        u.bis,
        quote(&k.firma.finanzamt),
        u.quartal,
        u.jahr,
        u.kennung(),
        k.konten.ust_forderung,
        eur(u.kz66),
        k.konten.vorsteuer_19,
        eur(-u.kz66),
    )
}

/// Beancount-String in Anführungszeichen (`"` wird zu `'`).
pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "'"))
}

/// Hängt die Abschlussbuchung an `journal/<jahr>/ustva.beancount` an.
/// Prüft nicht, ob sie schon existiert.
pub fn buchen(root: &Path, u: &Ustva, k: &Konfig) -> std::io::Result<()> {
    let datei = root.join(datei_rel(u.jahr));
    if let Some(dir) = datei.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&datei)?;
    f.write_all(abschlussbuchung(u, k).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quartalsgrenzen() {
        let d = |m, t| NaiveDate::from_ymd_opt(2026, m, t).unwrap();
        assert_eq!(grenzen(2026, 1), Some((d(1, 1), d(3, 31))));
        assert_eq!(grenzen(2026, 2), Some((d(4, 1), d(6, 30))));
        assert_eq!(grenzen(2026, 4), Some((d(10, 1), d(12, 31))));
        assert_eq!(grenzen(2026, 5), None);
        assert_eq!(grenzen(2026, 0), None);
    }

    #[test]
    fn abschlussbuchung_mit_finanzamt_aus_konfig() {
        let mut k = Konfig::default();
        k.firma.finanzamt = "Finanzamt Musterstadt".into();
        let (von, bis) = grenzen(2026, 4).unwrap();
        let u = Ustva { jahr: 2026, quartal: 4, von, bis, kz66: Decimal::new(832, 2), kz83: Decimal::new(-832, 2), gebucht: false };
        assert_eq!(
            abschlussbuchung(&u, &k),
            format!(
                "\n2026-12-31 * \"Finanzamt Musterstadt\" \"UStVA Q4/2026 — Vorsteuer als Erstattungsanspruch\"\n  ustva_abschluss: \"2026-Q4\"\n  {:<40} {:>14}\n  {:<40} {:>14}\n",
                "Assets:Forderungen:Umsatzsteuer", "8.32 EUR", "Assets:Vorsteuer:Satz19", "-8.32 EUR"
            )
        );
    }
}
