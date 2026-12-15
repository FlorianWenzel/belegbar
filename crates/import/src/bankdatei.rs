//! Kontoumsätze aus Dateien anderer Banken: CAMT.053 ([`crate::camt`]), MT940 ([`crate::mt940`]) und CSV
//! ([`crate::csv`]). Hier steht, was allen gemeinsam ist: das Format am Inhalt erkennen ([`erkennen`]),
//! Zeichensätze, Kontonummern vergleichen und mehrere Auszüge einer Datei aneinanderfügen ([`verketten`]).
//!
//! Ergebnis ist immer ein [`Kontoauszug`] – ein lückenloser Zeitraum eines Kontos, nach Datum sortiert, bei
//! bekannten Salden gegen sie geprüft. Was davon ins Journal kommt, entscheidet [`crate::abgleich`].

use crate::fyrst::Bewegung;
use anyhow::{Result, anyhow, bail};
use belegbar_core::konfig::{Zeichensatz, iban_gueltig, iban_normal};
use belegbar_core::sprache::{Eur, Tag};
use belegbar_core::{Text, t};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Serialize;

/// Größte Datei, die gelesen wird (auch jede einzelne Datei in einem ZIP)
pub const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// FYRST-Kontoauszug als PDF
    Pdf,
    Camt,
    Mt940,
    Csv,
}

impl Format {
    /// Kurzname in Dateinamen und in der Kopfzeile der Monatsdatei (`; CAMT-Kontoauszug …`)
    pub fn kuerzel(self) -> &'static str {
        match self {
            Format::Pdf => "FYRST",
            Format::Camt => "CAMT",
            Format::Mt940 => "MT940",
            Format::Csv => "CSV",
        }
    }

    /// Noch nicht mit echten Bankdateien erprobt
    pub fn experimentell(self) -> bool {
        self != Format::Pdf
    }
}

/// Ein Umsatz mit den Angaben, die ein PDF nicht hat
#[derive(Debug, Clone)]
pub struct Umsatz {
    pub b: Bewegung,
    /// Ende-zu-Ende-Referenz
    pub referenz: Option<String>,
    /// Einzelposten einer Sammelbuchung (nur zur Information)
    pub einzel: Vec<String>,
}

/// Woher die Salden stammen
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saldoquelle {
    /// stehen in der Datei
    Datei,
    /// Schlusssaldo vom Nutzer, Anfangssaldo daraus berechnet
    Eingabe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Salden {
    pub alt: Decimal,
    pub neu: Decimal,
    pub quelle: Saldoquelle,
}

/// Lückenloser Zeitraum eines Kontos
#[derive(Debug, Clone)]
pub struct Kontoauszug {
    pub format: Format,
    /// Endung, unter der die Datei abgelegt wird
    pub endung: &'static str,
    /// IBAN oder `BLZ/Kontonummer`, soweit angegeben
    pub konto: Option<String>,
    pub von: NaiveDate,
    pub bis: NaiveDate,
    pub salden: Option<Salden>,
    pub umsaetze: Vec<Umsatz>,
    pub hinweise: Vec<Text>,
}

impl Kontoauszug {
    pub fn summe(&self) -> Decimal {
        self.umsaetze.iter().map(|u| u.b.betrag).sum()
    }
}

/// Was der Inhalt einer Datei ist
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    Pdf,
    Zip,
    Xml,
    Mt940,
    /// anderer Text, wahrscheinlich CSV
    Text,
}

/// Erkennt das Format am Inhalt; Dateiendungen zählen nicht.
pub fn erkennen(daten: &[u8]) -> Result<Art> {
    if daten[..daten.len().min(1024)].windows(4).any(|w| w == b"%PDF") {
        return Ok(Art::Pdf);
    }
    if daten.len() > MAX_BYTES {
        bail!(t!("größer als {} MB", "larger than {} MB", MAX_BYTES / 1024 / 1024));
    }
    if daten.starts_with(b"PK\x03\x04") || daten.starts_with(b"PK\x05\x06") {
        return Ok(Art::Zip);
    }
    if daten.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        bail!(excel());
    }
    let (text, _) = dekodieren(daten)?;
    let text = text.trim_start();
    if text.is_empty() {
        bail!(t!("die Datei ist leer", "the file is empty"));
    }
    if text.starts_with('<') {
        return Ok(Art::Xml);
    }
    if crate::mt940::sieht_so_aus(text) {
        return Ok(Art::Mt940);
    }
    Ok(Art::Text)
}

pub(crate) fn excel() -> Text {
    t!(
        "Excel-Dateien liest Belegbar nicht – bitte bei der Bank als CAMT.053, MT940 oder CSV exportieren",
        "Belegbar can’t read Excel files – please export as CAMT.053, MT940 or CSV from your bank"
    )
}

// ---------------------------------------------------------------- Text

const CP1252: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019,
    0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

/// Text in UTF-8 (auch mit BOM), UTF-16 (mit BOM) oder sonst Windows-1252 bzw. ISO-8859-1.
pub fn dekodieren(daten: &[u8]) -> Result<(String, Zeichensatz)> {
    let z = if daten.starts_with(&[0xFF, 0xFE]) || daten.starts_with(&[0xFE, 0xFF]) {
        Zeichensatz::Utf16
    } else if std::str::from_utf8(daten).is_ok() {
        Zeichensatz::Utf8
    } else {
        Zeichensatz::Windows1252
    };
    Ok((dekodieren_als(daten, z)?, z))
}

pub fn dekodieren_als(daten: &[u8], z: Zeichensatz) -> Result<String> {
    let unlesbar = || anyhow!(t!("die Datei ist kein lesbarer Text", "the file is not readable text"));
    let text = match z {
        Zeichensatz::Utf8 => std::str::from_utf8(daten.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(daten)).map_err(|_| unlesbar())?.to_string(),
        Zeichensatz::Utf16 => {
            let gross = daten.starts_with(&[0xFE, 0xFF]);
            let w = daten.chunks_exact(2).map(|p| if gross { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) });
            char::decode_utf16(w).collect::<Result<String, _>>().map_err(|_| unlesbar())?.trim_start_matches('\u{feff}').to_string()
        }
        Zeichensatz::Windows1252 => daten
            .iter()
            .map(|b| match b {
                0x80..=0x9F => char::from_u32(CP1252[(b - 0x80) as usize] as u32).filter(|c| *c != '\0'),
                b => Some(*b as char),
            })
            .collect::<Option<String>>()
            .ok_or_else(unlesbar)?,
    };
    if text.contains('\0') {
        return Err(unlesbar());
    }
    Ok(text)
}

/// Text für das Journal: eine Zeile, einfache Leerzeichen, keine Steuerzeichen
pub fn sauber(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Betrag muss auf Cent genau sein
pub fn cent(b: Decimal, wert: &str) -> Result<Decimal> {
    let b = b.normalize();
    if b.scale() > 2 {
        bail!(t!("Betrag {wert} hat mehr als zwei Nachkommastellen", "the amount {wert} has more than two decimal places"));
    }
    Ok(b)
}

pub fn nur_euro(waehrung: &str) -> Result<()> {
    let w = waehrung.trim();
    if !w.eq_ignore_ascii_case("EUR") && w != "€" {
        bail!(t!("Währung {w}: Belegbar bucht nur Euro-Konten", "currency {w}: Belegbar only handles euro accounts"));
    }
    Ok(())
}

// ---------------------------------------------------------------- Konto

/// Konto in einheitlicher Schreibweise: IBAN, `BLZ/Kontonummer` oder nur die Kontonummer. `None`, wenn unbekannt.
pub fn konto_normal(s: &str) -> Option<String> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let t = t.strip_suffix("EUR").unwrap_or(&t);
    if let Some(i) = iban_normal(t) {
        return Some(i);
    }
    let ziffern = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match t.split_once('/') {
        // BIC/IBAN, BLZ/Konto, BIC/Konto
        Some((_, k)) if iban_normal(k).is_some() => iban_normal(k),
        Some((blz, k)) if blz.len() == 8 && ziffern(blz) && ziffern(k) => Some(format!("{blz}/{k}")),
        Some((_, k)) if ziffern(k) => Some(k.to_string()),
        None if ziffern(t) => Some(t.to_string()),
        _ => None,
    }
}

/// Bankleitzahl (falls bekannt) und Kontonummer ohne führende Nullen
fn blz_konto(s: &str) -> Option<(Option<&str>, &str)> {
    let (blz, k) = match s.split_once('/') {
        Some((b, k)) => (Some(b), k),
        None if s.starts_with("DE") && s.len() == 22 => (Some(&s[4..12]), &s[12..]),
        None if s.bytes().all(|b| b.is_ascii_digit()) => (None, s),
        None => return None,
    };
    Some((blz, k.trim_start_matches('0')))
}

/// Bezeichnen beide Angaben ([`konto_normal`]) dasselbe Konto?
pub fn konto_gleich(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if iban_normal(a).is_some() && iban_normal(b).is_some() {
        return false;
    }
    match (blz_konto(a), blz_konto(b)) {
        (Some((ba, ka)), Some((bb, kb))) => ka == kb && (ba.is_none() || bb.is_none() || ba == bb),
        _ => false,
    }
}

/// Gültige IBANs in einem Text, ohne Doppelte
pub fn ibans(text: &str) -> Vec<String> {
    static IBAN: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\b[A-Z]{2}\d{2}(?: ?[0-9A-Z]{4}){2,7}(?: ?[0-9A-Z]{1,3})?\b").unwrap());
    let mut v: Vec<String> = IBAN.find_iter(text).filter(|m| iban_gueltig(m.as_str())).filter_map(|m| iban_normal(m.as_str())).collect();
    v.dedup();
    v
}

// ---------------------------------------------------------------- Mehrere Auszüge in einer Datei

/// Ein Auszug, wie er in einer CAMT- oder MT940-Datei steht
#[derive(Debug, Clone)]
pub struct Einzelauszug {
    pub konto: Option<String>,
    pub von: NaiveDate,
    pub bis: NaiveDate,
    pub alt: Decimal,
    pub neu: Decimal,
    pub umsaetze: Vec<Umsatz>,
    /// Umsätze, die nicht gebucht (nur vorgemerkt) sind
    pub vorgemerkt: usize,
}

/// Erster Tag eines Auszugs, wenn nur das Datum des Anfangssaldos bekannt ist: Meist ist das der Tag des vorigen
/// Auszugs; ohne Umsatz an diesem Tag beginnt der neue dann am nächsten.
pub fn erster_tag(saldo: NaiveDate, bis: NaiveDate, umsaetze: &[Umsatz]) -> NaiveDate {
    let spaeter = umsaetze.iter().all(|u| u.b.datum > saldo);
    if saldo < bis && spaeter { saldo + chrono::Duration::days(1) } else { saldo.min(bis) }
}

impl Einzelauszug {
    /// Alter Saldo + Umsätze = neuer Saldo, und keine Buchung nach dem Ende
    pub fn pruefen(&self) -> Result<()> {
        let summe: Decimal = self.umsaetze.iter().map(|u| u.b.betrag).sum();
        if self.alt + summe != self.neu {
            bail!(t!(
                "Auszug bis {}: alter Saldo {} + Umsätze {} ≠ neuer Saldo {}",
                "statement until {}: opening balance {} + transactions {} ≠ closing balance {}",
                Tag(self.bis),
                Eur(self.alt),
                Eur(summe),
                Eur(self.neu)
            ));
        }
        if let Some(u) = self.umsaetze.iter().find(|u| u.b.datum > self.bis) {
            bail!(t!(
                "Buchung vom {} liegt nach dem Schlusssaldo vom {}",
                "the transaction dated {} is after the closing balance of {}",
                Tag(u.b.datum),
                Tag(self.bis)
            ));
        }
        Ok(())
    }

    fn gleich(&self, b: &Einzelauszug) -> bool {
        let kern = |e: &Einzelauszug| {
            (e.von, e.bis, e.alt, e.neu, e.umsaetze.iter().map(|u| (u.b.datum, u.b.betrag, u.b.text())).collect::<Vec<_>>())
        };
        kern(self) == kern(b)
    }
}

/// Fügt die Auszüge einer Datei zu einem lückenlosen zusammen: Jeder muss dort beginnen, wo der vorige endet.
/// `iban` ist das eingerichtete Konto; enthält die Datei mehrere Konten, zählt nur dieses.
pub fn verketten(format: Format, endung: &'static str, mut auszuege: Vec<Einzelauszug>, iban: Option<&str>) -> Result<Kontoauszug> {
    if auszuege.is_empty() {
        bail!(t!("die Datei enthält keinen Kontoauszug", "the file contains no bank statement"));
    }
    let mut hinweise = Vec::new();
    let mut konten: Vec<Option<String>> = Vec::new();
    for a in &auszuege {
        if !konten.iter().any(|k| *k == a.konto || matches!((k, &a.konto), (Some(x), Some(y)) if konto_gleich(x, y))) {
            konten.push(a.konto.clone());
        }
    }
    if konten.len() > 1 {
        let liste = konten.iter().map(|k| k.as_deref().unwrap_or("?")).collect::<Vec<_>>().join(", ");
        let Some(iban) = iban else {
            bail!(t!(
                "die Datei enthält mehrere Konten ({liste}) – bitte das richtige als `iban` unter [import] in belegbar.toml eintragen",
                "the file contains several accounts ({liste}) – please enter the right one as `iban` under [import] in belegbar.toml"
            ));
        };
        auszuege.retain(|a| a.konto.as_deref().is_some_and(|k| konto_gleich(k, iban)));
        if auszuege.is_empty() {
            bail!(anderes_konto(&liste, iban));
        }
        hinweise.push(t!(
            "Die Datei enthält mehrere Konten ({liste}); gelesen wurde nur {iban}.",
            "The file contains several accounts ({liste}); only {iban} was read."
        ));
    }

    let mut rest: Vec<Einzelauszug> = Vec::new();
    for a in auszuege {
        a.pruefen()?;
        if !rest.iter().any(|r| r.gleich(&a)) {
            rest.push(a);
        }
    }
    rest.sort_by_key(|a| a.bis); // stabil: am selben Tag zählt die Reihenfolge in der Datei
    let erster_tag: Vec<usize> = (0..rest.len()).filter(|i| rest[*i].bis == rest[0].bis).collect();
    let start = erster_tag.iter().copied().find(|i| !erster_tag.iter().any(|j| i != j && rest[*j].neu == rest[*i].alt)).unwrap_or(0);
    let mut g = rest.remove(start);
    while !rest.is_empty() {
        let i = rest.iter().position(|a| a.bis == rest[0].bis && a.alt == g.neu).unwrap_or(0);
        let a = rest.remove(i);
        if a.alt != g.neu {
            bail!(t!(
                "zwischen dem {} (Saldo {}) und dem {} (Saldo {}) fehlt ein Auszug in der Datei",
                "between {} (balance {}) and {} (balance {}) a statement is missing in the file",
                Tag(g.bis),
                Eur(g.neu),
                Tag(a.von),
                Eur(a.alt)
            ));
        }
        (g.bis, g.neu) = (a.bis, a.neu);
        g.von = g.von.min(a.von);
        g.vorgemerkt += a.vorgemerkt;
        g.umsaetze.extend(a.umsaetze);
    }
    if g.vorgemerkt > 0 {
        hinweise.push(vorgemerkt_hinweis(g.vorgemerkt));
    }
    let mut k = Kontoauszug {
        format,
        endung,
        konto: g.konto,
        von: g.von,
        bis: g.bis,
        salden: Some(Salden { alt: g.alt, neu: g.neu, quelle: Saldoquelle::Datei }),
        umsaetze: g.umsaetze,
        hinweise,
    };
    ordnen(&mut k)?;
    Ok(k)
}

pub fn vorgemerkt_hinweis(n: usize) -> Text {
    t!(
        "{n} vorgemerkte, noch nicht gebuchte Umsätze wurden ausgelassen.",
        "{n} pending transactions that are not booked yet were left out."
    )
}

pub fn anderes_konto(datei: &str, iban: &str) -> Text {
    t!(
        "die Datei gehört zum Konto {datei}, eingerichtet ist {iban} ([import] iban in belegbar.toml)",
        "the file belongs to account {datei}, but {iban} is set up ([import] iban in belegbar.toml)"
    )
}

/// Sortiert nach Datum (am selben Tag bleibt die Reihenfolge), lässt Nullbeträge weg und lehnt Buchungen in der
/// Zukunft ab – meist ein vertauschter Tag und Monat.
pub fn ordnen(k: &mut Kontoauszug) -> Result<()> {
    let vorher = k.umsaetze.len();
    k.umsaetze.retain(|u| !u.b.betrag.is_zero());
    let null = vorher - k.umsaetze.len();
    if null > 0 {
        k.hinweise.push(t!("{null} Umsätze über 0,00 € wurden ausgelassen.", "{null} transactions of €0.00 were left out."));
    }
    k.umsaetze.sort_by_key(|u| u.b.datum);
    if let Some(u) = k.umsaetze.first() {
        k.von = k.von.min(u.b.datum);
    }
    // ein Tag Spielraum für Zeitzonen
    let morgen = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    if let Some(u) = k.umsaetze.iter().find(|u| u.b.datum > morgen) {
        bail!(t!("Buchung vom {} liegt in der Zukunft", "the transaction dated {} is in the future", Tag(u.b.datum)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formate_am_inhalt() {
        assert_eq!(erkennen(b"%PDF-1.4").unwrap(), Art::Pdf);
        assert_eq!(erkennen(b"PK\x03\x04xx").unwrap(), Art::Zip);
        assert_eq!(erkennen("\u{feff}  <?xml version=\"1.0\"?><a/>".as_bytes()).unwrap(), Art::Xml);
        assert_eq!(erkennen(b"\r\n:20:STARTUMS\r\n:25:12030000/123\r\n:60F:C260101EUR1,00\r\n").unwrap(), Art::Mt940);
        assert_eq!(erkennen(b"Datum;Betrag\n").unwrap(), Art::Text);
        assert!(erkennen(b" \n").is_err() && erkennen(b"a\0b").is_err() && erkennen(&[0xD0, 0xCF, 0x11, 0xE0]).is_err());
    }

    #[test]
    fn zeichensaetze() {
        assert_eq!(dekodieren(b"M\xFCller \x80").unwrap(), ("Müller €".into(), Zeichensatz::Windows1252));
        assert_eq!(dekodieren("Müller".as_bytes()).unwrap().1, Zeichensatz::Utf8);
        assert_eq!(dekodieren(&[0xFF, 0xFE, b'a', 0, 0xFC, 0]).unwrap(), ("aü".into(), Zeichensatz::Utf16));
        assert!(dekodieren(b"\xFC\x81").is_err());
        assert_eq!(sauber(" a\u{a0}\n\tb\u{7} c "), "a b c");
    }

    #[test]
    fn konten_vergleichen() {
        let i = "DE02120300000000202051";
        for k in ["DE02 1203 0000 0000 2020 51", "12030000/202051", "12030000/0000202051EUR", "BYLADEM1001/202051", "BYLADEM1001/DE02120300000000202051", "202051"] {
            assert!(konto_gleich(&konto_normal(k).unwrap(), i), "{k}");
        }
        for k in ["12030000/202052", "12030001/202051", "DE21120300000000202052"] {
            assert!(!konto_gleich(&konto_normal(k).unwrap(), i), "{k}");
        }
        assert_eq!(konto_normal("Girokonto"), None);
        assert_eq!(ibans("IBAN: DE02 1203 0000 0000 2020 51;x DE03120300000000202051"), [i]);
    }
}
