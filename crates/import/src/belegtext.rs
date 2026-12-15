//! Vorschläge aus erkanntem Text (OCR) einer Quittung oder Rechnung: Datum, Bruttobetrag, Lieferant,
//! Rechnungsnummer und Umsatzsteuer. Reine Heuristik über deutschen Belegtext, unabhängig davon, wer
//! den Text erkannt hat (App: ML Kit). Was nicht plausibel ist, bleibt leer.

use belegbar_core::belege::Begleit;
use chrono::{Duration, NaiveDate};
use regex::Regex;
use rust_decimal::{Decimal, RoundingStrategy};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Erkannt {
    pub datum: Option<NaiveDate>,
    pub betrag: Option<Decimal>,
    pub lieferant: Option<String>,
    pub rechnungsnummer: Option<String>,
    pub ust_satz: Option<Decimal>,
    pub ust_betrag: Option<Decimal>,
}

impl Erkannt {
    /// Füllt nur leere Felder der Begleitdatei.
    pub fn ergaenzen(self, b: &mut Begleit) {
        b.datum = b.datum.or(self.datum);
        b.lieferant = b.lieferant.take().or(self.lieferant);
        b.rechnungsnummer = b.rechnungsnummer.take().or(self.rechnungsnummer);
        // die Steuer gehört zum erkannten Betrag
        if b.betrag.is_none() || b.betrag == self.betrag {
            b.betrag = self.betrag;
            if b.ust_satz.is_none() && b.ust_betrag.is_none() {
                b.ust_satz = self.ust_satz;
                b.ust_betrag = self.ust_betrag;
            }
        }
    }
}

macro_rules! re {
    ($name:ident, $muster:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($muster).unwrap());
    };
}

re!(BETRAG, r"\d{1,3}(?:\.\d{3})+(?:, ?|\.)\d{2}|\d+(?:, ?|\.)\d{2}");
re!(DATUM_PUNKT, r"\b(\d{1,2})[./] ?(\d{1,2})[./] ?(\d{4}|\d{2})\b");
re!(DATUM_ISO, r"\b(\d{4})-(\d{2})-(\d{2})\b");
re!(DATUM_WORT, r"(?i)\b(\d{1,2})\. ?(januar|februar|märz|maerz|april|mai|juni|juli|august|september|oktober|november|dezember) (\d{4})\b");
re!(
    NUMMER,
    r"(?i)(?:rechnungs?[- ]?(?:nr|nummer|no)|rg[-. ]*nr|invoice (?:no|number)|beleg[- ]?(?:nr|nummer)|bon[- ]?(?:nr|nummer)|quittungs?[- ]?nr)\b[.: #]*([a-z0-9][a-z0-9/_-]{2,})"
);
re!(STEUERSATZ, r"(?:^|[^\d.,]|[^\d][.,])(19|7)(?:[.,]0{1,2})? ?%");
re!(RECHTSFORM, r"\b(GmbH|AG|KG|OHG|UG|GbR|SE|e\. ?K\.|mbH|Ltd|Inc)\b");
re!(KEIN_NAME, r"(?i)^(rechnung|quittung|kassenbon|kassenbeleg|beleg|bon|invoice|kopie|duplikat|herzlich|willkommen|vielen dank|seite|tel|fax|www|http|ust|steuer|datum|kunde|an:|eur$)|@|\b\d{5}\b|stra(ß|ss)e|str\. ?\d");

/// Schlüsselwörter der Endsumme, das aussagekräftigste zuerst
const SUMMEN: [&[&str]; 3] = [
    &["zu zahlen", "zahlbetrag", "rechnungsbetrag", "gesamtbetrag", "endbetrag", "bruttobetrag", "gesamtsumme", "rechnungssumme"],
    &["summe", "gesamt", "total", "brutto"],
    &["betrag"],
];
/// Zeilen, deren Beträge nie die Endsumme sind
const KEINE_SUMME: [&str; 16] = [
    "zwischensumme", "netto", "mwst", "ust", "steuer", "gegeben", "rückgeld", "rueckgeld", "wechselgeld", "zurück", "rabatt",
    "ersparnis", "skonto", "trinkgeld", "pfand", "anzahlung",
];

fn betrag_lesen(s: &str) -> Option<Decimal> {
    let ziffern: String = s.chars().filter(char::is_ascii_digit).collect();
    let cent: i64 = ziffern.parse().ok()?;
    (ziffern.len() <= 11).then(|| Decimal::new(cent, 2))
}

/// Alle Geldbeträge einer Zeile. Daten, Uhrzeiten, Prozentsätze und Telefonnummern zählen nicht.
fn betraege(zeile: &str) -> Vec<Decimal> {
    BETRAG
        .find_iter(zeile)
        .filter(|m| {
            let vor = zeile[..m.start()].chars().next_back();
            let nach = &zeile[m.end()..];
            let mut n = nach.chars();
            let (n1, n2) = (n.next(), n.next());
            !vor.is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '/' | ':'))
                && !n1.is_some_and(|c| c.is_ascii_digit())
                && !(n1.is_some_and(|c| matches!(c, '.' | ',' | '/' | ':')) && n2.is_some_and(|c| c.is_ascii_digit()))
                && !nach.trim_start().starts_with('%')
        })
        .filter_map(|m| betrag_lesen(m.as_str()))
        .filter(|b| !b.is_zero())
        .collect()
}

fn endsumme(zeilen: &[&str]) -> Option<Decimal> {
    let klein: Vec<String> = zeilen.iter().map(|z| z.to_lowercase()).collect();
    let ausgeschlossen = |z: &str| {
        // „inkl. MwSt" in der Summenzeile ist in Ordnung
        let z = z.replace("inkl. mwst", "").replace("inkl. ust", "").replace("incl. mwst", "").replace("inkl. 19% mwst", "");
        // ganze Wörter/Anfänge, damit „Kaugummi-Muster" nicht wegen „ust" herausfällt
        z.split(|c: char| !c.is_alphabetic()).any(|w| KEINE_SUMME.iter().any(|k| if *k == "ust" { w == *k } else { w.starts_with(k) || w.ends_with(k) }))
    };
    for gruppe in SUMMEN {
        for (i, z) in klein.iter().enumerate().rev() {
            if ausgeschlossen(z) || !gruppe.iter().any(|w| z.contains(w)) {
                continue;
            }
            if let Some(b) = betraege(zeilen[i]).last() {
                return Some(*b);
            }
            // Betrag in der nächsten Zeile (Spalten getrennt erkannt)
            if let Some(n) = klein.get(i + 1)
                && !ausgeschlossen(n)
                && let [b] = betraege(zeilen[i + 1])[..]
            {
                return Some(b);
            }
        }
    }
    // ohne Schlüsselwort: der größte Betrag, aber nie Gegeben/Rückgeld
    zeilen.iter().zip(&klein).filter(|(_, k)| !ausgeschlossen(k)).flat_map(|(z, _)| betraege(z)).max()
}

fn daten(zeile: &str) -> Vec<NaiveDate> {
    let mut v = Vec::new();
    let z = |s: &str| s.parse::<u32>().unwrap_or(0);
    for c in DATUM_PUNKT.captures_iter(zeile) {
        let j = z(&c[3]) as i32;
        v.extend(NaiveDate::from_ymd_opt(if j < 100 { 2000 + j } else { j }, z(&c[2]), z(&c[1])));
    }
    for c in DATUM_ISO.captures_iter(zeile) {
        v.extend(NaiveDate::from_ymd_opt(z(&c[1]) as i32, z(&c[2]), z(&c[3])));
    }
    for c in DATUM_WORT.captures_iter(zeile) {
        let m = match &c[2].to_lowercase()[..3] {
            "jan" => 1,
            "feb" => 2,
            "apr" => 4,
            "mai" => 5,
            "jun" => 6,
            "jul" => 7,
            "aug" => 8,
            "sep" => 9,
            "okt" => 10,
            "nov" => 11,
            "dez" => 12,
            _ => 3,
        };
        v.extend(NaiveDate::from_ymd_opt(z(&c[3]) as i32, m, z(&c[1])));
    }
    v
}

fn belegdatum(zeilen: &[&str], heute: NaiveDate) -> Option<NaiveDate> {
    let plausibel = |d: &NaiveDate| *d <= heute + Duration::days(1) && *d > heute - Duration::days(3660);
    let finden = |passt: &dyn Fn(&str) -> bool| {
        zeilen.iter().enumerate().filter(|(_, z)| passt(&z.to_lowercase())).find_map(|(i, z)| {
            daten(z).into_iter().find(plausibel).or_else(|| {
                // „Rechnungsdatum" allein in der Zeile: Wert darunter
                let folgt = z.to_lowercase().contains("datum");
                zeilen.get(i + 1).filter(|_| folgt).and_then(|n| daten(n).into_iter().find(plausibel))
            })
        })
    };
    let fremd = |z: &str| {
        ["fällig", "faellig", "zahlbar", "liefer", "leistung", "zeitraum", "geburt", "bestell", "gültig", "bis zum"].iter().any(|w| z.contains(w))
    };
    finden(&|z| z.contains("rechnungsdatum") || z.contains("belegdatum"))
        .or_else(|| finden(&|z| z.contains("datum") && !fremd(z)))
        .or_else(|| finden(&|z| !fremd(z)))
}

fn lieferant(zeilen: &[&str], eigene_firma: &str) -> Option<String> {
    let eigene = eigene_firma.trim().to_lowercase();
    let kandidaten: Vec<&str> = zeilen
        .iter()
        .take(10)
        // Absenderzeile „Firma GmbH · Straße 1 · 12345 Ort": nur der Name
        .map(|z| z.split(['·', '•', '|', ',']).next().unwrap_or(z))
        .map(|z| z.trim().trim_matches(|c: char| !c.is_alphanumeric() && c != '.').trim())
        .filter(|z| {
            z.chars().filter(|c| c.is_alphabetic()).count() >= 3
                && !KEIN_NAME.is_match(z)
                && betraege(z).is_empty()
                && daten(z).is_empty()
                && (eigene.is_empty() || !z.to_lowercase().contains(&eigene))
        })
        .collect();
    let name = kandidaten.iter().find(|z| RECHTSFORM.is_match(z)).or(kandidaten.first())?;
    Some(name.chars().take(60).collect())
}

/// Steuer nur, wenn sie zum Bruttobetrag passt: Satz steht im Text **und** der daraus berechnete
/// Steuerbetrag (± 2 Cent) ebenfalls. Bei gemischten Sätzen passt keiner – dann bleibt sie leer.
fn steuer(zeilen: &[&str], brutto: Decimal) -> Option<(Decimal, Decimal)> {
    let alle: Vec<Decimal> = zeilen.iter().flat_map(|z| betraege(z)).collect();
    [19u32, 7].into_iter().find_map(|satz| {
        let genannt = zeilen.iter().flat_map(|z| STEUERSATZ.captures_iter(z)).any(|c| c[1] == satz.to_string());
        if !genannt {
            return None;
        }
        let soll = (brutto * Decimal::from(satz) / Decimal::from(100 + satz)).round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
        let ist = alle.iter().filter(|b| (**b - soll).abs() <= Decimal::new(2, 2)).min_by_key(|b| (**b - soll).abs())?;
        Some((Decimal::from(satz), *ist))
    })
}

/// Wertet erkannten Text aus. `heute` begrenzt das Belegdatum (nicht in der Zukunft), `eigene_firma`
/// ist der Empfänger und daher nie der Lieferant.
pub fn auswerten(text: &str, heute: NaiveDate, eigene_firma: &str) -> Erkannt {
    let zeilen: Vec<&str> = text.lines().map(str::trim).filter(|z| !z.is_empty()).collect();
    let betrag = endsumme(&zeilen);
    let steuer = betrag.and_then(|b| steuer(&zeilen, b));
    Erkannt {
        datum: belegdatum(&zeilen, heute),
        betrag,
        lieferant: lieferant(&zeilen, eigene_firma),
        rechnungsnummer: zeilen.iter().find_map(|z| {
            let c = NUMMER.captures(z)?;
            c[1].contains(|c: char| c.is_ascii_digit()).then(|| c[1].trim_end_matches(['-', '/', '_']).to_string())
        }),
        ust_satz: steuer.map(|s| s.0),
        ust_betrag: steuer.map(|s| s.1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heute() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()
    }
    fn dat(j: i32, m: u32, t: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(j, m, t)
    }
    fn dez(s: &str) -> Option<Decimal> {
        Some(s.parse().unwrap())
    }
    fn lesen(t: &str) -> Erkannt {
        auswerten(t, heute(), "Beispiel GmbH")
    }

    #[test]
    fn kassenbon_mit_rueckgeld() {
        let e = lesen(
            "Bürobedarf Müller GmbH\nHauptstr. 12\n12345 Musterstadt\nTel. 0123 456789\n\nDruckerpapier A4   5,99 A\nOrdner breit  2 x 2,98   5,96 A\n\
             SUMME EUR   11,95\nGegeben BAR   20,00\nRückgeld   8,05\nMwSt 19,00%  Netto 10,04  Steuer 1,91\n03.12.2026 14:35  Bon-Nr. 4711",
        );
        assert_eq!(e.lieferant.as_deref(), Some("Bürobedarf Müller GmbH"));
        assert_eq!((e.betrag, e.datum), (dez("11.95"), dat(2026, 12, 3)));
        assert_eq!((e.ust_satz, e.ust_betrag), (dez("19"), dez("1.91")));
        assert_eq!(e.rechnungsnummer.as_deref(), Some("4711"));
    }

    #[test]
    fn rechnung_mit_tausenderpunkt_und_faelligkeit() {
        let e = lesen(
            "Werkzeug Nord AG · Hafenweg 3 · 20457 Hamburg\nBeispiel GmbH\nAm Markt 1\n10115 Berlin\nRECHNUNG\nRechnungs-Nr.: WN-2026/0042\n\
             Fällig am 30.11.2026\nLieferdatum 28.10.2026\nRechnungsdatum: 2. November 2026\nBohrmaschine 1.000,00\nNettobetrag 1.000,00 EUR\n\
             zzgl. 19 % USt 190,00 EUR\nGesamtbetrag 1.190,00 EUR",
        );
        assert_eq!(e.lieferant.as_deref(), Some("Werkzeug Nord AG"));
        assert_eq!(e.rechnungsnummer.as_deref(), Some("WN-2026/0042"));
        assert_eq!((e.betrag, e.datum), (dez("1190.00"), dat(2026, 11, 2)));
        assert_eq!((e.ust_satz, e.ust_betrag), (dez("19"), dez("190.00")));
    }

    #[test]
    fn ermaessigter_satz_und_zweistelliges_jahr() {
        let e = lesen("Buchhandlung am Markt\nFachbuch  21,40\nzu zahlen 21,40 EUR\nenth. 7% MwSt 1,40\n05.10.26 10:12");
        assert_eq!(e.lieferant.as_deref(), Some("Buchhandlung am Markt"));
        assert_eq!((e.betrag, e.datum), (dez("21.40"), dat(2026, 10, 5)));
        assert_eq!((e.ust_satz, e.ust_betrag), (dez("7"), dez("1.40")));
    }

    #[test]
    fn gemischte_saetze_bleiben_offen() {
        let e = lesen("Supermarkt KG\nKaffee 10,70\nBecher 11,90\nSumme 22,60\n7% 10,00 0,70 10,70\n19% 10,00 1,90 11,90\n01.12.2026");
        assert_eq!(e.betrag, dez("22.60"));
        assert_eq!((e.ust_satz, e.ust_betrag), (None, None));
    }

    #[test]
    fn betrag_in_der_naechsten_zeile() {
        let e = lesen("Taxi Schnell\nFahrpreis\n18,50\nRechnungsdatum\n2026-12-01\nGesamtbetrag\n18,50 €");
        assert_eq!((e.betrag, e.datum), (dez("18.50"), dat(2026, 12, 1)));
    }

    #[test]
    fn nichts_erfinden() {
        assert_eq!(lesen(""), Erkannt::default());
        let e = lesen("Termin 01.01.2030\nTel. 030 1234567\n14:35");
        assert_eq!((e.betrag, e.datum), (None, None), "Zukunft, Telefon und Uhrzeit zählen nicht");
        let e = lesen("Beispiel GmbH\nKiosk Sonne\nWasser 1,50");
        assert_eq!((e.lieferant.as_deref(), e.betrag), (Some("Kiosk Sonne"), dez("1.50")));
        assert_eq!(e.ust_satz, None);
    }

    #[test]
    fn ergaenzt_nur_leere_felder() {
        let mut b = Begleit { lieferant: Some("von Hand".into()), ..Default::default() };
        lesen("Kiosk\nSumme 11,90\n19% 1,90").ergaenzen(&mut b);
        assert_eq!((b.lieferant.as_deref(), b.betrag, b.ust_satz), (Some("von Hand"), dez("11.90"), dez("19")));
        let mut b = Begleit { betrag: dez("5"), ..Default::default() };
        lesen("Kiosk\nSumme 11,90\n19% 1,90").ergaenzen(&mut b);
        assert_eq!((b.betrag, b.ust_satz), (dez("5"), None));
    }
}
