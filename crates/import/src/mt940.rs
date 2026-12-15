//! MT940 (SWIFT, in Deutschland DFÜ-Abkommen Anlage 3): `:20:`, `:25:`, `:28C:`, `:60F:`/`:60M:`, je Umsatz `:61:` und
//! `:86:`, am Ende `:62F:`/`:62M:`. Mehrere Auszüge je Datei werden aneinandergefügt.
//!
//! - `:61:` nennt zuerst die Wertstellung mit Jahr, dann das Buchungsdatum ohne Jahr (`MMTT`): Es gilt das Jahr, mit dem
//!   beide am nächsten beieinander liegen – auch über den Jahreswechsel.
//! - `C` und `RD` (Storno einer Belastung) erhöhen den Saldo, `D` und `RC` verringern ihn.
//! - `:86:` strukturiert (`?20`–`?29`, `?60`–`?63` Verwendungszweck, `?32`/`?33` Name) oder als freier Text.

use crate::bankdatei::{self, Einzelauszug, Format, Kontoauszug, Umsatz, cent, konto_normal, nur_euro, sauber};
use crate::fyrst::Bewegung;
use anyhow::{Result, anyhow, bail};
use belegbar_core::sprache::Tag;
use belegbar_core::t;
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;
use std::str::FromStr;
use std::sync::LazyLock;

static FELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^:(\d{2}[A-Z]?):(.*)$").unwrap());
static UMSATZ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{6})(\d{4})?(RC|RD|C|D)([A-Z])?(\d{1,12},\d{0,2})([NFS][A-Z0-9]{3})").unwrap());
static SALDO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([CD])(\d{6})([A-Z]{3})(\d{1,15},\d{0,2})\s*$").unwrap());
/// Kennungen im Verwendungszweck (SEPA)
static KENNUNG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(EREF|KREF|MREF|CRED|DEBT|SVWZ|ABWA|ABWE|COAM|OAMT|PURP|IBAN|BIC)\+").unwrap());

pub fn sieht_so_aus(text: &str) -> bool {
    let feld = |f: &str| text.lines().take(60).any(|z| z.trim_start().starts_with(f));
    feld(":20:") && (feld(":25:") || feld(":60F:") || feld(":60M:"))
}

pub fn lesen(daten: &[u8], iban: Option<&str>) -> Result<Kontoauszug> {
    bankdatei::verketten(Format::Mt940, "sta", auszuege(daten)?, iban)
}

/// `(Feld, Zeilen)`; Fortsetzungszeilen gehören zum Feld davor
fn felder(text: &str) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = Vec::new();
    let mut offen = false;
    for z in text.replace("@@", "\n").lines() {
        let z = z.trim_end_matches(['\r', '\u{3}', '\u{1}']);
        if let Some(c) = FELD.captures(z.trim_start_matches(['\u{1}', '\u{2}'])) {
            v.push((c[1].to_string(), vec![c[2].to_string()]));
            offen = true;
        } else if z.trim() == "-" || z.starts_with("-}") || z.starts_with('{') {
            offen = false; // Ende des Auszugs bzw. SWIFT-Umschlag
        } else if offen && let Some((_, zeilen)) = v.last_mut() {
            zeilen.push(z.to_string());
        }
    }
    v
}

fn jjmmtt(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(&format!("20{s}"), "%Y%m%d").map_err(|_| anyhow!(t!("ungültiges Datum: {s}", "invalid date: {s}")))
}

fn zahl(s: &str) -> Result<Decimal> {
    let t = s.replace(',', ".");
    cent(Decimal::from_str(t.trim_end_matches('.')).map_err(|_| anyhow!(t!("ungültiger Betrag: {s}", "invalid amount: {s}")))?, s)
}

fn saldo(feld: &str, s: &str) -> Result<(NaiveDate, Decimal)> {
    let c = SALDO.captures(s).ok_or_else(|| anyhow!(t!("Saldo in :{feld}: unlesbar: {s}", "can’t read the balance in :{feld}: {s}")))?;
    nur_euro(&c[3])?;
    let b = zahl(&c[4])?;
    Ok((jjmmtt(&c[2])?, if &c[1] == "C" { b } else { -b }))
}

/// Auszug, der gerade gelesen wird
#[derive(Default)]
struct Offen {
    konto: Option<String>,
    alt: Option<(NaiveDate, Decimal)>,
    neu: Option<(NaiveDate, Decimal)>,
    /// Zeile `:61:` mit dem zugehörigen `:86:`
    umsaetze: Vec<(String, Vec<String>)>,
}

impl Offen {
    fn fertig(self) -> Result<Einzelauszug> {
        let (Some((von, alt)), Some((bis, neu))) = (self.alt, self.neu) else {
            bail!(t!(
                "im Auszug fehlt der Anfangs- oder Schlusssaldo (:60F:, :62F:)",
                "the statement has no opening or closing balance (:60F:, :62F:)"
            ));
        };
        let umsaetze = self.umsaetze.iter().map(|(z, text)| umsatz(z, text, von, bis)).collect::<Result<Vec<_>>>()?;
        Ok(Einzelauszug { konto: self.konto, von: bankdatei::erster_tag(von, bis, &umsaetze), bis, alt, neu, umsaetze, vorgemerkt: 0 })
    }
}

pub fn auszuege(daten: &[u8]) -> Result<Vec<Einzelauszug>> {
    let (text, _) = bankdatei::dekodieren(daten)?;
    let (mut v, mut akt) = (Vec::new(), None::<Offen>);
    let doppelt = || anyhow!(t!("unerwarteter Aufbau der MT940-Datei", "the MT940 file has an unexpected structure"));
    for (feld, zeilen) in felder(&text) {
        if feld == "20" {
            if let Some(a) = akt.replace(Offen::default()) {
                v.push(a.fertig()?);
            }
            continue;
        }
        let a = akt.as_mut().ok_or_else(doppelt)?;
        match feld.as_str() {
            "25" => a.konto = Some(konto_normal(&zeilen[0]).unwrap_or_else(|| zeilen[0].trim().to_string())),
            "60F" | "60M" if a.alt.is_none() && a.umsaetze.is_empty() => a.alt = Some(saldo(&feld, &zeilen[0])?),
            "62F" | "62M" if a.neu.is_none() => a.neu = Some(saldo(&feld, &zeilen[0])?),
            "61" if a.neu.is_none() => a.umsaetze.push((zeilen[0].clone(), vec![])),
            // :86: nach dem Schlusssaldo ist eine Mitteilung zum ganzen Auszug
            "86" if a.neu.is_some() => {}
            "86" => {
                let u = a.umsaetze.last_mut().filter(|u| u.1.is_empty()).ok_or_else(doppelt)?;
                u.1 = zeilen;
            }
            "60F" | "60M" | "62F" | "62M" | "61" => return Err(doppelt()),
            _ => {} // :21:, :28C:, :64:, :65: …
        }
    }
    if let Some(a) = akt {
        v.push(a.fertig()?);
    }
    Ok(v)
}

fn umsatz(zeile: &str, text: &[String], von: NaiveDate, bis: NaiveDate) -> Result<Umsatz> {
    let c = UMSATZ.captures(zeile).ok_or_else(|| anyhow!(t!("Umsatz in :61: unlesbar: {zeile}", "can’t read the transaction in :61: {zeile}")))?;
    let valuta = jjmmtt(&c[1])?;
    let datum = match c.get(2) {
        Some(mmtt) => [valuta.year(), valuta.year() - 1, valuta.year() + 1]
            .iter()
            .filter_map(|j| NaiveDate::parse_from_str(&format!("{j}{}", mmtt.as_str()), "%Y%m%d").ok())
            .min_by_key(|d| (*d - valuta).num_days().abs())
            .ok_or_else(|| anyhow!(t!("ungültiges Buchungsdatum in :61: {zeile}", "invalid booking date in :61: {zeile}")))?,
        None if (von..=bis).contains(&valuta) => valuta,
        None => bail!(t!(
            "ein Umsatz mit Wertstellung {} hat kein Buchungsdatum und liegt außerhalb des Auszugs",
            "a transaction with value date {} has no booking date and is outside the statement period",
            Tag(valuta)
        )),
    };
    let betrag = zahl(&c[5])?;
    let betrag = if matches!(&c[3], "C" | "RD") { betrag } else { -betrag };
    let (vorgang, zeilen, referenz) = verwendung(text);
    Ok(Umsatz { b: Bewegung { datum, valuta, betrag, vorgang, zeilen }, referenz, einzel: vec![] })
}

/// `:86:` → Vorgang, Zeilen (Name, Zweck), Referenz
fn verwendung(zeilen: &[String]) -> (String, Vec<String>, Option<String>) {
    let ganz: String = zeilen.concat();
    let strukturiert = ganz.len() > 6
        && ganz.is_char_boundary(3)
        && ganz[..3].bytes().all(|b| b.is_ascii_digit())
        && ganz[3..].chars().next().is_some_and(|c| !c.is_alphanumeric() && c != ' ');
    let trenner = ganz[if strukturiert { 3 } else { 0 }..].chars().next().unwrap_or('?');
    let teile: Vec<(u32, String)> = if strukturiert { unterfelder(&ganz[3..], trenner) } else { vec![] };
    if teile.is_empty() {
        let s = sepa(&[sauber(&zeilen.join(" "))]);
        return (String::new(), [s.zweck].into_iter().filter(|z| !z.is_empty()).collect(), s.referenz);
    }
    let auswahl = |f: fn(u32) -> bool| teile.iter().filter(|(n, _)| f(*n)).map(|(_, t)| t.clone()).collect::<Vec<_>>();
    let s = sepa(&auswahl(|n| (20..=29).contains(&n) || (60..=63).contains(&n)));
    let name = sauber(&verbinden(&auswahl(|n| n == 32 || n == 33)));
    let vorgang = sauber(&verbinden(&auswahl(|n| n == 0)));
    let mut z: Vec<String> = [name, s.zweck].into_iter().filter(|t| !t.is_empty()).collect();
    if z.is_empty() && !vorgang.is_empty() {
        z.push(vorgang.clone());
    }
    (vorgang, z, s.referenz)
}

/// `?20Text?21Text…` – ein Trenner ohne zwei Ziffern dahinter gehört zum Text
fn unterfelder(s: &str, trenner: char) -> Vec<(u32, String)> {
    let mut v: Vec<(u32, String)> = Vec::new();
    for (i, teil) in s.split(trenner).enumerate().skip(1) {
        let nummer = teil.get(..2).filter(|n| n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse().ok());
        match (nummer, v.last_mut()) {
            (Some(n), _) => v.push((n, teil[2..].to_string())),
            (None, Some((_, t))) => {
                t.push(trenner);
                t.push_str(teil);
            }
            (None, None) if i == 1 => return vec![],
            (None, None) => {}
        }
    }
    v
}

/// Länge eines Unterfelds; volle Felder gehen im nächsten ohne Leerzeichen weiter
const BREITE: usize = 27;

fn verbinden(teile: &[String]) -> String {
    let mut s = String::new();
    for (i, t) in teile.iter().enumerate() {
        s.push_str(t);
        if i + 1 < teile.len() && t.chars().count() < BREITE {
            s.push(' ');
        }
    }
    s
}

pub struct Sepa {
    pub zweck: String,
    pub referenz: Option<String>,
}

/// Zusatz für den abweichenden Auftraggeber bzw. Empfänger
pub fn abweichend(name: &str) -> String {
    format!("(abweichend: {name})")
}

/// Trennt die SEPA-Kennungen (`EREF+`, `SVWZ+`, …) vom Verwendungszweck. Eine Kennung steht am Anfang eines Unterfelds;
/// innerhalb zählt sie nur nach einem Leerzeichen, und nur vor `SVWZ+` (danach ist es Text des Absenders).
pub fn sepa(teile: &[String]) -> Sepa {
    let mut gruppen: Vec<(String, Vec<String>)> = vec![(String::new(), vec![])];
    for t in teile {
        let mut rest = t.as_str();
        loop {
            let im_zweck = gruppen.last().is_some_and(|g| g.0 == "SVWZ");
            let treffer = KENNUNG.captures_iter(rest).find(|c| {
                let i = c.get(0).unwrap().start();
                i == 0 || (!im_zweck && rest[..i].ends_with(' '))
            });
            let Some(c) = treffer else { break };
            let m = c.get(0).unwrap();
            if m.start() > 0 {
                gruppen.last_mut().unwrap().1.push(rest[..m.start()].trim_end().to_string());
            }
            gruppen.push((c[1].to_string(), vec![]));
            rest = &rest[m.end()..];
        }
        gruppen.last_mut().unwrap().1.push(rest.to_string());
    }
    let wert = |k: &str| {
        let w = gruppen.iter().filter(|g| g.0 == k).map(|g| sauber(&kennung_verbinden(k, &g.1))).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        (!w.is_empty()).then_some(w)
    };
    let mut zweck: Vec<String> = wert("").into_iter().chain(wert("SVWZ")).collect();
    zweck.extend(wert("ABWA").or_else(|| wert("ABWE")).map(|a| abweichend(&a)));
    Sepa { zweck: zweck.join(" "), referenz: wert("EREF").filter(|r| r != "NOTPROVIDED") }
}

/// Das erste Unterfeld einer Gruppe ist um die Kennung kürzer
fn kennung_verbinden(k: &str, teile: &[String]) -> String {
    let mut s = String::new();
    for (i, t) in teile.iter().enumerate() {
        s.push_str(t);
        let laenge = t.chars().count() + if i == 0 && !k.is_empty() { k.len() + 1 } else { 0 };
        if i + 1 < teile.len() && laenge < BREITE {
            s.push(' ');
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(t: &str) -> Result<Kontoauszug> {
        lesen(t.as_bytes(), None)
    }

    const KOPF: &str = ":20:STARTUMS\r\n:25:99999999/0012345678EUR\r\n:28C:00001/001\r\n";

    #[test]
    fn strukturiert() {
        let t = format!(
            "{KOPF}:60F:C260227EUR1000,00\r\n\
:61:2603030302DR11,90NDDTNONREF//ABC\r\nweitere Angaben\r\n\
:86:105?00SEPA-LASTSCHRIFT?10931?20EREF+SW-2026-03?21MREF+M-1?22CRED+DE98ZZZ09999999999?23SVWZ+RE100003 Cloud Office?24 Basis und ein sehr langer V?25erwe\r\nndungszweck?26ABWA+Cloud SE?30COBADEFFXXX?31DE12?32Software und Beratung für a?33lle AG\r\n\
:61:2603100310RC3,00NMSCNONREF\r\n:86:166?00STORNO?20Ganz alter Text ohne?21Kennung?32Muster Handel KG\r\n\
:61:2603100310RD3,N051NONREF\r\n:86:Freier Text, zwei\r\nZeilen\r\n\
:61:2603310331D5,00NCHGNONREF\r\n:86:805?00ABSCHLUSS\r\n\
:62F:C260331EUR983,10\r\n:64:C260331EUR983,10\r\n:86:Mitteilung zum Auszug\r\n-\r\n"
        );
        let k = l(&t).unwrap();
        let z: Vec<(String, String)> = k.umsaetze.iter().map(|u| (u.b.betrag.to_string(), u.b.text())).collect();
        let z: Vec<(&str, &str)> = z.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(z, [
            ("-11.9", "Software und Beratung für alle AG RE100003 Cloud Office Basis und ein sehr langer Verwendungszweck (abweichend: Cloud SE)"),
            ("-3", "Muster Handel KG Ganz alter Text ohne Kennung"),
            ("3", "Freier Text, zwei Zeilen"),
            ("-5", "ABSCHLUSS"),
        ]);
        let u = &k.umsaetze[0];
        assert_eq!((u.referenz.as_deref(), u.b.datum.to_string().as_str(), u.b.valuta.to_string().as_str()), (Some("SW-2026-03"), "2026-03-02", "2026-03-03"));
        assert_eq!((k.von.to_string().as_str(), k.konto.as_deref()), ("2026-02-28", Some("99999999/0012345678")));
        // Windows-1252 ergibt dasselbe
        let cp: Vec<u8> = t.chars().map(|c| c as u8).collect();
        assert_eq!(lesen(&cp, None).unwrap().umsaetze[0].b.text(), u.b.text());
    }

    #[test]
    fn jahreswechsel_und_mehrere_auszuege() {
        let a = format!("{KOPF}:60F:C251230EUR10,00\n:61:2601021230C1,00NTRFX\n:86:a\n:61:2512310102C1,00NTRFX\n:86:b\n:62M:C260102EUR12,00\n-\n");
        let b = format!("{KOPF}:60M:C260102EUR12,00\n:62F:C260105EUR12,00\n-}}\n");
        let k = l(&format!("{{1:F01}}{{4:\n{b}{a}")).unwrap();
        assert_eq!(k.umsaetze.iter().map(|u| u.b.datum.to_string()).collect::<Vec<_>>(), ["2025-12-30", "2026-01-02"]);
        assert_eq!(k.bis.to_string(), "2026-01-05");
        assert!(l(&format!("{a}{}", b.replace("EUR12,00", "EUR13,00"))).unwrap_err().to_string().contains("fehlt ein Auszug"));
    }

    #[test]
    fn ablehnen() {
        let gut = format!("{KOPF}:60F:C260301EUR10,00\n:61:2603020302D5,00NTRFX\n:86:a\n:62F:C260303EUR5,00\n");
        assert!(l(&gut).is_ok());
        let f = |von: &str, nach: &str| {
            assert!(gut.contains(von));
            l(&gut.replace(von, nach)).map(|_| ()).unwrap_err().to_string()
        };
        assert!(f("EUR5,00", "EUR5,01").contains("≠ neuer Saldo"));
        assert!(f("C260301EUR", "C260301USD").contains("Währung USD"));
        assert!(f(":62F:C260303EUR5,00\n", "").contains("fehlt der Anfangs- oder Schlusssaldo"));
        assert!(f("0302D5,00", "0302ED5,00").contains("unlesbar"));
        assert!(f("2603020302D", "260240D").contains("ungültiges Datum"));
        assert!(f("2603020302D", "260402D").contains("kein Buchungsdatum"));
        assert!(f("2603020302D", "2603020309D").contains("nach dem Schlusssaldo"));
        assert!(f(":86:a\n", ":86:a\n:86:b\n").contains("unerwarteter Aufbau"));
    }
}
