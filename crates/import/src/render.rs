//! Schreibt einen Auszug als Beancount-Monatsdatei.

use crate::fyrst::{Auszug, Bewegung};
use crate::regeln::{Gegenbuchung, Regelwerk};
pub use belegbar_core::ustva::quote;
use belegbar_core::klaerung::{Klaerung, posting_zeile};
use rust_decimal::Decimal;

pub fn eur(b: Decimal) -> String {
    format!("{b:.2} EUR")
}

/// Banktext für das Metadatum `bank` (höchstens [`BANK_ZEICHEN`] Zeichen)
pub fn bank_text(b: &Bewegung) -> String {
    b.text().chars().take(BANK_ZEICHEN).collect()
}

/// Länge, auf die das Metadatum `bank` gekürzt wird
pub const BANK_ZEICHEN: usize = 160;

/// `beleg_rel` ist der Pfad des Auszugs relativ zum Datenverzeichnis, `bank` das Bankkonto
/// (`konten.bank`).
pub fn monatsdatei(a: &Auszug, beleg_rel: &str, regeln: &Regelwerk, bank: &str) -> String {
    monatsdatei_mit(a, beleg_rel, regeln, bank, &[])
}

/// Wie [`monatsdatei`]; `klaerungen` enthält je Bewegung die schon getroffene Entscheidung, die den
/// Regeln vorgeht (fehlende gelten als `None`). Metadaten kommen weiterhin aus den Regeln.
pub fn monatsdatei_mit(a: &Auszug, beleg_rel: &str, regeln: &Regelwerk, bank: &str, klaerungen: &[Option<Klaerung>]) -> String {
    let mut out = vec![
        format!("; FYRST-Kontoauszug {}–{}", a.von.format("%d.%m.%Y"), a.bis.format("%d.%m.%Y")),
        format!("; Quelle: {beleg_rel}"),
        format!(
            "; Alter Saldo {} · Neuer Saldo {} — vom Importer gegen die Umsätze geprüft",
            a.alter_saldo, a.neuer_saldo
        ),
        String::new(),
    ];
    for (i, b) in a.bewegungen.iter().enumerate() {
        out.extend(buchung_zeilen(b, &bank_text(b), &[], beleg_rel, regeln, bank, klaerungen.get(i).and_then(Option::as_ref)));
    }
    // document-Pfade löst Beancount relativ zur Journaldatei auf (journal/<jahr>/ → zwei Ebenen hoch)
    out.push(format!("{} document {bank} {}", a.bis, quote(&format!("../../{beleg_rel}"))));
    out.push(format!("{} balance {bank} {}", a.bis.succ_opt().unwrap(), eur(a.neuer_saldo)));
    out.push(String::new());
    out.join("\n")
}

/// Eine Buchung mit Leerzeile danach. `zusatz` sind Metadaten, die nicht aus den Regeln stammen.
pub(crate) fn buchung_zeilen(
    b: &Bewegung,
    banktext: &str,
    zusatz: &[(String, String)],
    beleg_rel: &str,
    regeln: &Regelwerk,
    bank: &str,
    klaerung: Option<&Klaerung>,
) -> Vec<String> {
    let mut v = regeln.vorschlag(b);
    if let Some(k) = klaerung {
        v.payee = k.payee.clone();
        v.text = k.text.clone();
        v.buchungen = k.posten.iter().map(|p| Gegenbuchung { konto: p.konto.clone(), betrag: p.betrag }).collect();
        v.sicher = !k.offen;
    }
    let flag = if v.sicher { "*" } else { "!" };
    let mut out = vec![
        format!("{} {flag} {} {}", b.datum, quote(&v.payee), quote(&v.text)),
        format!("  beleg: {}", quote(beleg_rel)),
        format!("  bank: {}", quote(banktext)),
    ];
    let eigene = zusatz.iter().filter(|(k, _)| !v.meta.iter().any(|(n, _)| n == k));
    out.extend(v.meta.iter().chain(eigene).map(|(k, val)| format!("  {k}: {}", quote(val))));
    out.extend(v.buchungen.iter().map(|g| posting_zeile(&g.konto, g.betrag)));
    out.push(posting_zeile(bank, b.betrag));
    out.push(String::new());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fyrst::{BEISPIEL, parse_text};
    use belegbar_core::Konfig;
    use std::path::Path;

    const KONFIG: &str = include_str!("../../../testdaten/belegbar.toml");

    #[test]
    fn monatsdatei_aus_auszug() {
        let k = Konfig::aus_text(KONFIG).unwrap();
        let regeln = Regelwerk::neu(&k).unwrap();
        let a = parse_text(BEISPIEL, Path::new("auszug.pdf")).unwrap();
        let beleg = "belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf";
        let text = monatsdatei(&a, beleg, &regeln, &k.konten.bank);
        let erwartet = r#"; FYRST-Kontoauszug 31.01.2026–27.02.2026
; Quelle: belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf
; Alter Saldo 1983.10 · Neuer Saldo 983.20 — vom Importer gegen die Umsätze geprüft

2026-02-04 * "Finanzamt Musterstadt" "USt-Erstattung Q4/2025"
  beleg: "belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf"
  bank: "FA MUSTERSTADT ERSTATT.12/345/67890 UMS.ST 4VJ.25 20,00 EUR"
  ustva: "2025-Q4"
  Assets:Forderungen:Umsatzsteuer              -20.00 EUR
  Assets:Bank:Giro                              20.00 EUR

2026-02-05 * "Software AG" "Cloud Office 02/2026"
  beleg: "belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf"
  bank: "Software AG RE100002 Cloud Office Basis"
  rechnung: "RE100002"
  Expenses:Software                            850.34 EUR
  Assets:Vorsteuer:Satz19                      161.56 EUR
  Assets:Bank:Giro                           -1011.90 EUR

2026-02-10 ! "Muster Handel KG" "Muster Handel KG Bestellung 4711"
  beleg: "belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf"
  bank: "Muster Handel KG Bestellung 4711"
  Expenses:Ungeklaert                            3.00 EUR
  Assets:Bank:Giro                              -3.00 EUR

2026-02-27 * "Beispielbank" "Kontoführung 02/2026"
  beleg: "belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf"
  bank: "Saldo der Abschlussposten"
  Expenses:Bankgebuehren                         5.00 EUR
  Assets:Bank:Giro                              -5.00 EUR

2026-02-27 document Assets:Bank:Giro "../../belege/bank/2026/Kontoauszug_2026-02_FYRST.pdf"
2026-02-28 balance Assets:Bank:Giro 983.20 EUR
"#;
        assert_eq!(text, erwartet);
    }
}
