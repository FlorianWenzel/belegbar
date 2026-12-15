//! Liest FYRST-Kontoauszüge (PDF) in Bankbewegungen.
//!
//! Die Auszüge sind Text-PDFs. `pdftotext -layout` (poppler) liefert eine stabile
//! Spaltenstruktur: eine Zeile pro Buchung mit Buchungs-/Valutadatum, Vorgang und Betrag,
//! darunter die Jahreszahl und die Verwendungszweck-Zeilen. Jeder Auszug wird beim Einlesen
//! gegen seinen alten und neuen Saldo geprüft.

use anyhow::{Context, Result, anyhow, bail};
use belegbar_core::sprache::{Eur, Tag, Text};
use belegbar_core::t;
use chrono::NaiveDate;
use regex::Regex;
use rust_decimal::Decimal;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::LazyLock;

const BETRAG: &str = r"([+-])\s?(\d{1,3}(?:\.\d{3})*,\d{2})";

static BUCHUNGSZEILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^\s*(\d{{2}})\.(\d{{2}})\.\s+(\d{{2}})\.(\d{{2}})\.\s+(.*?)\s{{2,}}{BETRAG}\s*$")).unwrap()
});
static JAHRESZEILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d{4})\s+(\d{4})\s*(.*)$").unwrap());
static ZEITRAUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Kontoauszug vom (\d{2})\.(\d{2})\.(\d{4}) bis (\d{2})\.(\d{2})\.(\d{4})").unwrap());
static ALTER_SALDO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Alter Saldo per \d{2}\.\d{2}\.\d{4}").unwrap());
static BETRAG_AM_ENDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"{BETRAG}\s*$")).unwrap());
static NEUER_SALDO: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"EUR\s+{BETRAG}\s*$")).unwrap());
static SPALTENKOPF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Buchung\s+Valuta\s+Vorgang").unwrap());
static ENDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(Filialnummer|Neuer Saldo)\b").unwrap());
static SEITENFUSS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\d{10} / \d{8} / \d{8}\s*$").unwrap());
/// Zeilen ohne Informationsgehalt für die Buchung
static RAUSCHEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(Verwendungszweck/ Kundenreferenz|Gläubiger-ID|Mand-ID|RCUR |FRST |OOFF |ABWA )").unwrap());

#[derive(Debug, Clone)]
pub struct Bewegung {
    pub datum: NaiveDate,
    pub valuta: NaiveDate,
    pub betrag: Decimal,
    /// „SEPA Lastschrifteinzug von", „SEPA Überweisung an", … (leer bei Bankentgelten)
    pub vorgang: String,
    /// Gegenpartei und Verwendungszweck
    pub zeilen: Vec<String>,
}

impl Bewegung {
    pub fn gegenpartei(&self) -> &str {
        self.zeilen.first().map(String::as_str).unwrap_or("")
    }
    pub fn text(&self) -> String {
        self.zeilen.join(" ")
    }
}

#[derive(Debug, Clone)]
pub struct Auszug {
    pub pfad: PathBuf,
    /// IBAN laut Kopf, wenn sie dort lesbar (und gültig) steht
    pub iban: Option<String>,
    pub von: NaiveDate,
    pub bis: NaiveDate,
    pub alter_saldo: Decimal,
    pub neuer_saldo: Decimal,
    pub bewegungen: Vec<Bewegung>,
}

fn betrag(vorzeichen: &str, ziffern: &str) -> Decimal {
    let wert = Decimal::from_str(&ziffern.replace('.', "").replace(',', ".")).expect("Regex garantiert Zahl");
    if vorzeichen == "+" { wert } else { -wert }
}

fn datum(t: &str, m: &str, j: &str) -> Result<NaiveDate> {
    NaiveDate::from_ymd_opt(j.parse()?, m.parse()?, t.parse()?).ok_or_else(|| anyhow!(t!("ungültiges Datum {t}.{m}.{j}", "invalid date {t}.{m}.{j}")))
}

/// Umgebungsvariable für die Textextraktion: `pdftotext` (nur poppler), `intern` (nur die
/// eingebaute Extraktion in Rust) oder leer/`auto` (pdftotext, falls installiert, sonst intern).
pub const EXTRAKTION_UMGEBUNG: &str = "BELEGBAR_PDFTEXT";

/// Text des PDFs im Layout von `pdftotext -layout`. Ist poppler nicht installiert (z. B. auf
/// Android), übernimmt die eingebaute Extraktion ([`crate::pdftext`]).
pub fn pdf_text(pfad: &Path) -> Result<String> {
    let modus = std::env::var(EXTRAKTION_UMGEBUNG).unwrap_or_default();
    match modus.trim() {
        "intern" => return pdf_text_intern(pfad),
        "pdftotext" => return pdftotext(pfad)?.ok_or_else(|| anyhow!(t!("pdftotext nicht gefunden – `brew install poppler`", "pdftotext was not found – `brew install poppler`"))),
        _ => {}
    }
    if cfg!(windows) {
        // Git für Windows bringt ein anderes pdftotext (xpdf) mit, dessen Spalten abweichen können
        return pdf_text_intern(pfad);
    }
    match pdftotext(pfad)? {
        Some(t) => Ok(t),
        None => pdf_text_intern(pfad),
    }
}

/// Eingebaute Extraktion (reines Rust, ohne poppler).
pub fn pdf_text_intern(pfad: &Path) -> Result<String> {
    let daten = std::fs::read(pfad).with_context(|| t!("{} nicht lesbar", "can’t read {}", pfad.display()))?;
    crate::pdftext::layout_text(&daten)
}

/// `pdftotext -layout`; `Ok(None)`, wenn das Programm nicht installiert ist.
pub fn pdftotext(pfad: &Path) -> Result<Option<String>> {
    if cfg!(target_os = "android") {
        return Ok(None); // gibt es dort nicht
    }
    let out = match belegbar_core::system::befehl("pdftotext").args(["-layout", "-enc", "UTF-8"]).arg(pfad).arg("-").output() {
        Ok(o) => o,
        // nicht installiert (oder ein PATH-Eintrag ist nicht lesbar, z. B. auf Android)
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied) => return Ok(None),
        Err(e) => return Err(anyhow!("pdftotext: {e}")),
    };
    if !out.status.success() {
        bail!("pdftotext: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(Some(String::from_utf8(out.stdout)?))
}

/// Buchungen dürfen höchstens so viele Tage vor dem Beginn des Auszugszeitraums liegen
/// (z. B. Abschlussposten des Vormonats); nach dem Ende keine.
pub const TOLERANZ_TAGE: i64 = 7;

/// Datum `tt.mm.` ohne Jahr im Zeitraum des Auszugs: das Jahr (Anfangs- oder Endjahr), mit dem es in
/// [von − 7 Tage, bis] liegt – auch bei Auszügen über den Jahreswechsel.
fn datum_im_zeitraum(t: &str, m: &str, von: NaiveDate, bis: NaiveDate) -> Result<NaiveDate> {
    let frueh = von - chrono::Duration::days(TOLERANZ_TAGE);
    let mut jahre = vec![bis.format("%Y").to_string(), von.format("%Y").to_string(), frueh.format("%Y").to_string()];
    jahre.dedup();
    jahre
        .iter()
        .filter_map(|j| datum(t, m, j).ok())
        .find(|d| *d >= frueh && *d <= bis)
        .ok_or_else(|| anyhow!(t!(
            "Buchung vom {t}.{m}. liegt außerhalb des Auszugszeitraums {} – {}",
            "the transaction dated {t}.{m}. is outside the statement period {} – {}",
            Tag(von),
            Tag(bis)
        )))
}

/// Valuta `tt.mm.` ohne Jahr: das Jahr, mit dem sie dem Buchungsdatum am nächsten liegt.
fn valuta_nahe(t: &str, m: &str, buchung: NaiveDate) -> Result<NaiveDate> {
    use chrono::Datelike;
    let j = buchung.year();
    [j, j - 1, j + 1]
        .iter()
        .filter_map(|j| datum(t, m, &j.to_string()).ok())
        .min_by_key(|d| (*d - buchung).num_days().abs())
        .ok_or_else(|| anyhow!(t!("ungültiges Valutadatum {t}.{m}.", "invalid value date {t}.{m}.")))
}

pub fn lesen(pfad: &Path) -> Result<Auszug> {
    let name = pfad.file_name().unwrap_or_default().to_string_lossy().to_string();
    parse_text(&pdf_text(pfad)?, pfad).context(name)
}

pub fn parse_text(text: &str, pfad: &Path) -> Result<Auszug> {
    let zeilen: Vec<&str> = text.lines().collect();

    let z = zeilen.iter().find_map(|l| ZEITRAUM.captures(l)).ok_or_else(|| anyhow!(t!(
        "Zeitraum nicht gefunden – als PDF liest Belegbar nur Kontoauszüge von FYRST; bei anderen Banken bitte CAMT.053, MT940 oder CSV exportieren",
        "no statement period found – Belegbar only reads PDF statements from FYRST; with other banks please export CAMT.053, MT940 or CSV"
    )))?;
    let von = datum(&z[1], &z[2], &z[3])?;
    let bis = datum(&z[4], &z[5], &z[6])?;

    // Alter Saldo: Kopfzeile, Betrag am Ende der nächsten Zeile
    let i = zeilen.iter().position(|l| ALTER_SALDO.is_match(l)).ok_or_else(|| anyhow!(t!("alter Saldo fehlt", "the opening balance is missing")))?;
    let c = BETRAG_AM_ENDE.captures(zeilen.get(i + 1).unwrap_or(&"")).ok_or_else(|| anyhow!(t!("alter Saldo unlesbar", "can’t read the opening balance")))?;
    let alter_saldo = betrag(&c[1], &c[2]);

    let mut bewegungen: Vec<Bewegung> = Vec::new();
    let mut im_buchungsteil = false;
    let mut neuer_saldo = None;

    for (idx, zeile) in zeilen.iter().enumerate() {
        if !im_buchungsteil {
            // Buchungsteil beginnt (auch erneut nach einem Seitenumbruch) mit dem Spaltenkopf
            im_buchungsteil = SPALTENKOPF.is_match(zeile);
            continue;
        }
        if SEITENFUSS.is_match(zeile) {
            // Seitenumbruch: Fuß- und Kopfzeilen bis zum nächsten Spaltenkopf überspringen
            im_buchungsteil = false;
            continue;
        }
        if ENDE.is_match(zeile) {
            // Neuer Saldo steht ein paar Zeilen tiefer hinter „EUR"
            neuer_saldo = zeilen[idx..zeilen.len().min(idx + 12)]
                .iter()
                .find_map(|l| NEUER_SALDO.captures(l))
                .map(|c| betrag(&c[1], &c[2]));
            break;
        }
        if let Some(c) = BUCHUNGSZEILE.captures(zeile) {
            let vorgang = c[5].trim();
            // Jahr folgt in der nächsten Zeile; bis dahin (oder wenn sie fehlt) aus dem Zeitraum
            let tag = datum_im_zeitraum(&c[1], &c[2], von, bis)?;
            bewegungen.push(Bewegung {
                datum: tag,
                valuta: valuta_nahe(&c[3], &c[4], tag)?,
                betrag: betrag(&c[6], &c[7]),
                vorgang: if vorgang.starts_with("Verwendungszweck") { String::new() } else { vorgang.to_string() },
                zeilen: vec![],
            });
            continue;
        }
        let Some(akt) = bewegungen.last_mut() else { continue };
        if akt.zeilen.is_empty() {
            if let Some(j) = JAHRESZEILE.captures(zeile) {
                akt.datum = datum(&akt.datum.format("%d").to_string(), &akt.datum.format("%m").to_string(), &j[1])?;
                akt.valuta = datum(&akt.valuta.format("%d").to_string(), &akt.valuta.format("%m").to_string(), &j[2])?;
                if !j[3].trim().is_empty() {
                    akt.zeilen.push(j[3].trim().to_string());
                }
                continue;
            }
        }
        let t = zeile.trim();
        if !t.is_empty() && !RAUSCHEN.is_match(t) {
            akt.zeilen.push(t.to_string());
        }
    }

    let frueh = von - chrono::Duration::days(TOLERANZ_TAGE);
    if let Some(b) = bewegungen.iter().find(|b| b.datum < frueh || b.datum > bis) {
        bail!(t!(
            "Buchung vom {} liegt außerhalb des Auszugszeitraums {} – {}",
            "the transaction dated {} is outside the statement period {} – {}",
            Tag(b.datum),
            Tag(von),
            Tag(bis)
        ));
    }
    let neuer_saldo = neuer_saldo.ok_or_else(|| anyhow!(t!("neuer Saldo nicht gefunden", "the closing balance was not found")))?;
    let summe: Decimal = bewegungen.iter().map(|b| b.betrag).sum();
    if alter_saldo + summe != neuer_saldo {
        bail!(Text::neu(
            || format!("alter Saldo {alter_saldo} + Umsätze {summe} ≠ neuer Saldo {neuer_saldo}"),
            || format!("opening balance {} + transactions {} ≠ closing balance {}", Eur(alter_saldo), Eur(summe), Eur(neuer_saldo)),
        ));
    }
    let iban = zeilen.get(i + 1).and_then(|z| crate::bankdatei::ibans(z).into_iter().next());
    Ok(Auszug { pfad: pfad.to_path_buf(), iban, von, bis, alter_saldo, neuer_saldo, bewegungen })
}

/// Erfundener Auszug im Layout von `pdftotext -layout` (keine echten Daten), mit Seitenumbruch.
#[cfg(test)]
pub(crate) const BEISPIEL: &str = "                                                                          FYRST
                                   Firma
                                   Beispiel GmbH
                                   Musterstraße 1
                                   12345 Musterstadt

                                   Kontoauszug vom 31.01.2026 bis 27.02.2026
                                   Kontoinhaber: Beispiel GmbH

                                    Auszug             Seite     von    IBAN                                     Alter Saldo per 30.01.2026
                                    2                  1         2      DE00 0000 0000 0000 0000 00              EUR                            + 1.983,10

                                    Buchung   Valuta       Vorgang                                                            Soll                Haben

                                    04.02.    04.02.       SEPA Überweisung von                                                                 + 20,00
                                    2026      2026         FA MUSTERSTADT
                                                           Verwendungszweck/ Kundenreferenz
                                                           ERSTATT.12/345/67890 UMS.ST 4VJ.25 20,00 EUR
                                                           ABWA FA MUSTERSTADT
                                    05.02.    05.02.       SEPA Lastschrifteinzug von                                      - 1.011,90
                                    2026      2026         Software AG
                                                           Verwendungszweck/ Kundenreferenz
                                                           RE100002 Cloud Office Basis
                                                           Gläubiger-ID DE00ZZZ00000000000
                                                           Mand-ID 0000-0000
                                                           RCUR Wiederholungslastschrift




0000000001 / 00000000 / 20260228
                                        Auszug                     Seite        von         IBAN
                                        2                          2            2           DE00 0000 0000 0000 0000 00

                                        Buchung       Valuta           Vorgang                                                                                          Soll        Haben

                                        10.02.        10.02.           SEPA Überweisung an                                                                            - 3,00
                                        2026          2026             Muster Handel KG
                                                                       Verwendungszweck/ Kundenreferenz
                                                                       Bestellung 4711
                                        27.02.        02.03.           Verwendungszweck/ Kundenreferenz                                                               - 5,00
                                        2026          2026             Saldo der Abschlussposten

                                        Filialnummer                   Kontonummer                                                                      Neuer Saldo
                                        100                            0000000 00
                                                                                                                                                        EUR                    + 983,20

                                        Wichtige Hinweise
";

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::Decimal;

    fn d(j: i32, m: u32, t: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(j, m, t).unwrap()
    }

    #[test]
    fn liest_auszug_mit_seitenumbruch() {
        let a = parse_text(BEISPIEL, Path::new("auszug.pdf")).unwrap();
        assert_eq!((a.von, a.bis), (d(2026, 1, 31), d(2026, 2, 27)));
        assert_eq!(a.alter_saldo, Decimal::new(198310, 2));
        assert_eq!(a.neuer_saldo, Decimal::new(98320, 2));
        assert_eq!(a.bewegungen.len(), 4);

        let b = &a.bewegungen[0];
        assert_eq!(b.datum, d(2026, 2, 4));
        assert_eq!(b.betrag, Decimal::new(2000, 2));
        assert_eq!(b.vorgang, "SEPA Überweisung von");
        assert_eq!(b.gegenpartei(), "FA MUSTERSTADT");
        // „Verwendungszweck/ Kundenreferenz" und „ABWA …" sind Rauschen
        assert_eq!(b.text(), "FA MUSTERSTADT ERSTATT.12/345/67890 UMS.ST 4VJ.25 20,00 EUR");

        let b = &a.bewegungen[1];
        assert_eq!(b.betrag, Decimal::new(-101190, 2));
        assert_eq!(b.text(), "Software AG RE100002 Cloud Office Basis");

        // nach dem Seitenumbruch
        assert_eq!(a.bewegungen[2].text(), "Muster Handel KG Bestellung 4711");
        let b = &a.bewegungen[3];
        assert_eq!((b.datum, b.valuta), (d(2026, 2, 27), d(2026, 3, 2)));
        assert_eq!(b.vorgang, "");
        assert_eq!(b.text(), "Saldo der Abschlussposten");
    }

    #[test]
    fn jahr_aus_zeitraum_ohne_jahreszeile() {
        // ohne Jahreszeilen: Jahr aus dem Zeitraum, nicht das Jahr des Auszugsendes für alles
        let ohne_jahr = BEISPIEL.replace("2026      2026  ", "              ").replace("2026          2026    ", "                        ");
        assert!(!ohne_jahr.contains("    2026      2026"), "Jahreszeilen nicht entfernt");
        let a = parse_text(&ohne_jahr, Path::new("auszug.pdf")).unwrap();
        assert_eq!(a.bewegungen[0].datum, d(2026, 2, 4));
        assert_eq!((a.bewegungen[3].datum, a.bewegungen[3].valuta), (d(2026, 2, 27), d(2026, 3, 2)));

        // Auszug über den Jahreswechsel ohne Jahreszeilen
        let wechsel = ohne_jahr
            .replace("Kontoauszug vom 31.01.2026 bis 27.02.2026", "Kontoauszug vom 15.12.2025 bis 27.01.2026")
            .replace("04.02.    04.02.", "20.12.    20.12.")
            .replace("05.02.    05.02.", "05.01.    05.01.")
            .replace("10.02.        10.02.", "10.01.        10.01.")
            .replace("27.02.        02.03.", "27.01.        02.02.");
        let a = parse_text(&wechsel, Path::new("auszug.pdf")).unwrap();
        assert_eq!(a.bewegungen[0].datum, d(2025, 12, 20));
        assert_eq!(a.bewegungen[1].datum, d(2026, 1, 5));
        assert_eq!(a.bewegungen[3].valuta, d(2026, 2, 2));

        // Buchung außerhalb des Zeitraums (Jahreszeile mit falschem Jahr) → Fehler statt Buchung in der Zukunft
        let falsch = BEISPIEL.replacen("2026      2026         FA MUSTERSTADT", "2027      2027         FA MUSTERSTADT", 1);
        let e = parse_text(&falsch, Path::new("auszug.pdf")).unwrap_err();
        assert!(e.to_string().contains("außerhalb des Auszugszeitraums"), "{e}");
        // ohne Jahr, aber Tag weit außerhalb
        let e = parse_text(&ohne_jahr.replace("10.02.        10.02.", "10.06.        10.06."), Path::new("a.pdf")).unwrap_err();
        assert!(e.to_string().contains("außerhalb des Auszugszeitraums"), "{e}");
    }

    #[test]
    fn iban_aus_dem_kopf() {
        assert_eq!(parse_text(BEISPIEL, Path::new("a.pdf")).unwrap().iban, None, "ungültige Prüfziffer");
        let a = parse_text(&BEISPIEL.replace("DE00 0000 0000 0000 0000 00", "DE39 9999 9999 0012 3456 78"), Path::new("a.pdf")).unwrap();
        assert_eq!(a.iban.as_deref(), Some("DE39999999990012345678"));
    }

    #[test]
    fn saldenabgleich_schlaegt_fehl() {
        let falsch = BEISPIEL.replace("+ 983,20", "+ 983,21");
        let e = parse_text(&falsch, Path::new("auszug.pdf")).unwrap_err();
        assert!(e.to_string().contains("≠ neuer Saldo"), "{e}");
        assert!(parse_text("leer", Path::new("x.pdf")).is_err());
    }
}
