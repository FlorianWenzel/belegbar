//! Fristen für Übersicht und Erinnerungen: vierteljährliche UStVA und eigene Termine aus `[fristen]`.
//!
//! Die UStVA ist am 10. Tag nach Quartalsende fällig (mit Dauerfristverlängerung einen Monat später).
//! Fällt der Tag auf ein Wochenende oder einen bundesweiten Feiertag, gilt der nächste Werktag
//! (§ 108 Abs. 3 AO); landesrechtliche Feiertage bleiben außer Acht – die Frist ist dann eher zu früh.

use crate::sprache::{Tag, Text};
use crate::{Konfig, Ledger, t, ustva};
use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, Weekday};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Art {
    Ustva,
    Eigene,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Frist {
    pub datum: NaiveDate,
    pub titel: Text,
    pub art: Art,
    /// Tag der Erinnerung
    pub erinnerung: NaiveDate,
    /// Tage bis zur Frist (negativ: überfällig)
    pub tage: i64,
}

/// Ostersonntag (gregorianisch, Gauß/Meeus)
fn ostern(j: i32) -> NaiveDate {
    let a = j % 19;
    let (b, c) = (j / 100, j % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    NaiveDate::from_ymd_opt(j, (n / 31) as u32, (n % 31 + 1) as u32).expect("Osterdatum")
}

/// Bundesweiter gesetzlicher Feiertag
fn feiertag(d: NaiveDate) -> bool {
    matches!((d.month(), d.day()), (1, 1) | (5, 1) | (10, 3) | (12, 25) | (12, 26))
        || [-2, 1, 39, 50].contains(&(d - ostern(d.year())).num_days())
}

fn naechster_werktag(mut d: NaiveDate) -> NaiveDate {
    while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) || feiertag(d) {
        d += Duration::days(1);
    }
    d
}

/// Abgabefrist der UStVA eines Quartals
pub fn ustva_frist(jahr: i32, quartal: u32, dauerfrist: bool) -> Option<NaiveDate> {
    let (_, bis) = ustva::grenzen(jahr, quartal)?;
    let zehnter = bis + Duration::days(10);
    Some(naechster_werktag(if dauerfrist { zehnter + Months::new(1) } else { zehnter }))
}

/// Kommende Fristen (nächste 4 UStVA-Termine, alle künftigen eigenen Termine) und kürzlich
/// verstrichene: eine UStVA bis 60 Tage nach der Frist, solange das Quartal Buchungen hat und nicht
/// verbucht ist; eigene Termine bis 7 Tage danach. Verbuchte Quartale entfallen. Nach Datum sortiert.
pub fn fristen(k: &Konfig, l: &Ledger, heute: NaiveDate) -> Vec<Frist> {
    let f = &k.fristen;
    let mut v = Vec::new();
    let mut neu = |datum: NaiveDate, titel: Text, art, vorlauf: u32| {
        // mehr als 10 Jahre Vorlauf ergibt keinen Sinn (und könnte überlaufen)
        let erinnerung = datum - Duration::days(i64::from(vorlauf.min(3650)));
        v.push(Frist { datum, titel, art, erinnerung, tage: (datum - heute).num_days() });
    };
    if f.ustva {
        let verbucht = |kennung: &str| l.buchungen().any(|b| b.meta.get("ustva_abschluss").is_some_and(|m| m == kennung));
        let mut kommende = 0;
        for i in 0.. {
            let (jahr, quartal) = (heute.year() - 1 + i / 4, i as u32 % 4 + 1);
            let (Some(datum), Some((von, bis))) = (ustva_frist(jahr, quartal, f.dauerfristverlaengerung), ustva::grenzen(jahr, quartal)) else {
                break;
            };
            if datum >= heute {
                kommende += 1;
                if kommende > 4 {
                    break;
                }
            } else if datum < heute - Duration::days(60) || !l.buchungen().any(|b| b.datum >= von && b.datum <= bis) {
                continue;
            }
            if !verbucht(&format!("{jahr}-Q{quartal}")) {
                neu(datum, t!("UStVA Q{quartal}/{jahr}", "VAT return (UStVA) Q{quartal} {jahr}"), Art::Ustva, f.vorlauf_tage);
            }
        }
    }
    for t in &f.termine {
        if t.datum >= heute - Duration::days(7) {
            neu(t.datum, Text::roh(&t.titel), Art::Eigene, t.vorlauf_tage.unwrap_or(f.vorlauf_tage));
        }
    }
    v.sort_by(|a, b| a.datum.cmp(&b.datum).then_with(|| a.titel.cmp(&b.titel)));
    v
}

/// Eine geplante Benachrichtigung (Ortszeit)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Erinnerung {
    pub wann: NaiveDateTime,
    pub titel: Text,
    pub text: Text,
}

/// Höchstzahl geplanter Benachrichtigungen (Android begrenzt die Alarme einer App)
pub const MAX_ERINNERUNGEN: usize = 60;

/// Benachrichtigungen um 9 Uhr am Erinnerungstag und am Tag der Frist selbst, soweit noch in der
/// Zukunft (höchstens 400 Tage voraus und [`MAX_ERINNERUNGEN`] Stück).
pub fn erinnerungen(fristen: &[Frist], jetzt: NaiveDateTime) -> Vec<Erinnerung> {
    let mut v = Vec::new();
    for f in fristen {
        let mut tage = vec![f.erinnerung, f.datum];
        tage.dedup();
        for tag in tage {
            let wann = tag.and_hms_opt(9, 0, 0).expect("9 Uhr");
            if wann > jetzt && wann <= jetzt + Duration::days(400) {
                let text = if tag == f.datum { t!("Heute fällig", "Due today") } else { t!("Fällig am {}", "Due on {}", Tag(f.datum)) };
                v.push(Erinnerung { wann, titel: f.titel.clone(), text });
            }
        }
    }
    v.sort();
    v.truncate(MAX_ERINNERUNGEN);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(j: i32, m: u32, t: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(j, m, t).unwrap()
    }

    #[test]
    fn werktage_und_feiertage() {
        assert_eq!((ostern(2026), ostern(2027), ostern(2024)), (d(2026, 4, 5), d(2027, 3, 28), d(2024, 3, 31)));
        assert_eq!(ustva_frist(2026, 1, false), Some(d(2026, 4, 10)));
        assert_eq!(ustva_frist(2026, 2, false), Some(d(2026, 7, 10)));
        assert_eq!(ustva_frist(2026, 3, false), Some(d(2026, 10, 12)), "10.10.2026 ist ein Samstag");
        assert_eq!(ustva_frist(2026, 4, false), Some(d(2027, 1, 11)), "10.01.2027 ist ein Sonntag");
        assert_eq!(ustva_frist(2026, 4, true), Some(d(2027, 2, 10)));
        assert_eq!(ustva_frist(2023, 1, false), Some(d(2023, 4, 11)), "10.04.2023 war Ostermontag");
        assert_eq!(ustva_frist(2026, 5, false), None);
    }

    #[test]
    fn kommende_ueberfaellige_und_eigene() {
        let dir = std::env::temp_dir().join(format!("belegbar-fristen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let datei = dir.join("main.beancount");
        let laden = |t: &str| {
            std::fs::write(&datei, format!("2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:X\n{t}")).unwrap();
            Ledger::load(&datei)
        };
        let buchung = "2026-08-05 * \"a\" \"b\"\n  Expenses:X 1.00 EUR\n  Assets:Bank\n";
        let abschluss = "2026-09-30 * \"a\" \"b\"\n  ustva_abschluss: \"2026-Q3\"\n  Expenses:X 1.00 EUR\n  Assets:Bank\n";
        let k = Konfig::aus_text(
            "[fristen]\nvorlauf_tage = 5\ntermine = [{ datum = 2027-05-31, titel = \"Abschluss\", vorlauf_tage = 30 }, { datum = 2026-01-01, titel = \"alt\" }]",
        )
        .unwrap();
        let f = fristen(&k, &laden(buchung), d(2026, 10, 20));
        let titel: Vec<&str> = f.iter().map(|f| f.titel.as_str()).collect();
        assert_eq!(titel, ["UStVA Q3/2026", "UStVA Q4/2026", "UStVA Q1/2027", "Abschluss", "UStVA Q2/2027", "UStVA Q3/2027"]);
        assert_eq!((f[0].tage, f[0].erinnerung), (-8, d(2026, 10, 7)));
        assert_eq!(f[3].erinnerung, d(2027, 5, 1));
        // verbucht → weg; ohne Buchungen im Quartal nicht überfällig
        assert_eq!(fristen(&k, &laden(abschluss), d(2026, 10, 20))[0].titel, "UStVA Q4/2026");
        assert_eq!(fristen(&k, &laden(""), d(2026, 10, 20))[0].titel, "UStVA Q4/2026");
        // abgeschaltet
        let aus = Konfig::aus_text("[fristen]\nustva = false").unwrap();
        assert!(fristen(&aus, &laden(buchung), d(2026, 10, 20)).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn erinnerungen_am_vorabend_und_am_tag() {
        let frist = |datum, erinnerung, titel: &str| Frist { datum, titel: Text::roh(titel), art: Art::Eigene, erinnerung, tage: 0 };
        let jetzt = d(2027, 1, 8).and_hms_opt(12, 0, 0).unwrap();
        let e = erinnerungen(
            &[
                frist(d(2027, 1, 11), d(2027, 1, 8), "UStVA"), // Erinnerungstag heute schon vorbei (9 Uhr)
                frist(d(2027, 1, 20), d(2027, 1, 10), "B"),
                frist(d(2027, 1, 15), d(2027, 1, 15), "ohne Vorlauf"),
                frist(d(2030, 1, 1), d(2029, 12, 1), "zu weit"),
                frist(d(2027, 1, 1), d(2026, 12, 1), "vorbei"),
            ],
            jetzt,
        );
        let kurz: Vec<String> = e.iter().map(|e| format!("{} {}: {}", e.wann.format("%d.%m. %H:%M"), e.titel, e.text)).collect();
        assert_eq!(
            kurz,
            ["10.01. 09:00 B: Fällig am 20.01.2027", "11.01. 09:00 UStVA: Heute fällig", "15.01. 09:00 ohne Vorlauf: Heute fällig", "20.01. 09:00 B: Heute fällig"]
        );
    }

    #[test]
    fn eingebunden_erkennt_muster() {
        let dir = std::env::temp_dir().join(format!("belegbar-include-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let datei = dir.join("main.beancount");
        std::fs::write(&datei, "include \"journal/*/[0-9]*.beancount\"\ninclude \"journal/*/belege.beancount\"\n").unwrap();
        let l = Ledger::load(&datei);
        assert!(l.eingebunden(&dir.join("journal/2026/belege.beancount")));
        assert!(!l.eingebunden(&dir.join("journal/2026/auslagen.beancount")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
