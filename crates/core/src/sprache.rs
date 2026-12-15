//! Sprache der Meldungen, die die Oberfläche zeigt: Deutsch (Standard) und Englisch.
//!
//! Eine Meldung ist ein [`Text`]: Sie enthält **beide** Sprachen und entsteht mit [`t!`](crate::t) an der Stelle,
//! an der sie gebraucht wird; ohne englische Fassung übersetzt der Compiler das Programm nicht. Wer sie
//! anzeigt, entscheidet über die Sprache. Ohne weiteres Zutun ist das Deutsch – Journal,
//! Commit-Nachrichten, Kommandozeile und MCP bleiben deshalb immer deutsch. Nur die REST-API gibt
//! Meldungen mit [`in_sprache`] in der Sprache der jeweiligen Anfrage aus (siehe `belegbar_server::sprache`).
//!
//! ## Begriffe im Englischen
//!
//! Amtliche Begriffe bleiben erkennbar, weil sie so bei ELSTER und in Bescheiden stehen. Dieselbe Liste gilt
//! für die Oberfläche (`web/src/sprache/en.ts`).
//!
//! | Deutsch | Englisch |
//! |---|---|
//! | Buchung | transaction (Abschluss-/Korrekturbuchung: closing/correction entry) |
//! | ungeklärt, klären, geklärt | unexplained, explain, explained |
//! | Beleg | receipt (auch für Rechnungen) |
//! | zuordnen, Zuordnung lösen | match, unmatch |
//! | Eingang (Belege) | inbox |
//! | Kontoauszug | bank statement |
//! | Konto, Kontenplan | account, chart of accounts |
//! | Saldo | balance |
//! | verbuchen, verbucht | post, posted |
//! | Nachtrag | late change |
//! | UStVA | advance VAT return (UStVA), kurz: UStVA |
//! | Umsatzsteuer, Vorsteuer | VAT, input VAT (Vorsteuer) |
//! | Kz 66 | box 66 |
//! | Vorauszahlung, Erstattung | payment, refund |
//! | Finanzamt | tax office (Finanzamt) |
//! | Frist | deadline |
//! | private Auslage | expense paid privately |
//! | Regel | rule |

use crate::geld_text;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::fmt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sprache {
    #[default]
    De,
    En,
}

impl Sprache {
    /// `"de"` oder `"en"`
    pub fn aus_kuerzel(s: &str) -> Option<Sprache> {
        match s.trim() {
            "de" => Some(Sprache::De),
            "en" => Some(Sprache::En),
            _ => None,
        }
    }

    pub fn kuerzel(self) -> &'static str {
        match self {
            Sprache::De => "de",
            Sprache::En => "en",
        }
    }
}

thread_local! {
    /// Sprache, in der [`Text`] gerade ausgegeben wird; nur innerhalb von [`in_sprache`] nicht Deutsch.
    static AUSGABE: Cell<Sprache> = const { Cell::new(Sprache::De) };
}

/// Führt `f` aus und gibt Meldungen darin in `s` aus. Gilt nur für diesen Aufruf in diesem Thread:
/// gleichzeitige Anfragen in anderen Sprachen bleiben unberührt.
pub fn in_sprache<R>(s: Sprache, f: impl FnOnce() -> R) -> R {
    struct Zurueck(Sprache);
    impl Drop for Zurueck {
        fn drop(&mut self) {
            AUSGABE.set(self.0);
        }
    }
    let _zurueck = Zurueck(AUSGABE.replace(s));
    f()
}

thread_local! {
    /// gewünschte Sprache fremder Programme (git); `De` = wie im System eingestellt
    static PROGRAMME: Cell<Sprache> = const { Cell::new(Sprache::De) };
}

/// Führt `f` aus; mit Englisch melden sich darin aufgerufene Programme (git, ssh) auf Englisch. Ihre Ausgabe gibt es
/// anders als [`Text`]e nur einmal, deshalb muss die Sprache vorher feststehen. Gilt nur in diesem Thread.
pub fn mit_programmen_in<R>(s: Sprache, f: impl FnOnce() -> R) -> R {
    struct Zurueck(Sprache);
    impl Drop for Zurueck {
        fn drop(&mut self) {
            PROGRAMME.set(self.0);
        }
    }
    let _zurueck = Zurueck(PROGRAMME.replace(s));
    f()
}

/// Umgebungsvariablen dafür: GNU gettext nimmt `LANGUAGE` vor allen `LC_*`; Zeichensatz und Formate bleiben.
pub(crate) fn programm_umgebung() -> Option<(&'static str, &'static str)> {
    (PROGRAMME.get() == Sprache::En).then_some(("LANGUAGE", "en"))
}

/// Sprache, in der gerade ausgegeben wird (für eigene `Display`-Umsetzungen)
pub(crate) fn ausgabe() -> Sprache {
    AUSGABE.get()
}

/// Eine Meldung auf Deutsch und Englisch. Wie ein `&str` benutzt (`contains`, `==`, …) ist sie deutsch.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Text {
    de: String,
    en: String,
}

/// Trennt die Sprachen in [`Text::packen`]
const TRENNER: char = '\u{1f}';

impl Text {
    pub fn neu(de: impl FnOnce() -> String, en: impl FnOnce() -> String) -> Text {
        Text { de: in_sprache(Sprache::De, de), en: in_sprache(Sprache::En, en) }
    }

    /// Derselbe Ausdruck in beiden Sprachen, z. B. um eine Meldung mit einem Dateinamen zu ergänzen.
    pub fn beide(f: impl Fn() -> String) -> Text {
        Text::neu(&f, &f)
    }

    /// Liest TOML. Eine Fehlermeldung (auch aus eigenen `Deserialize`-Umsetzungen mit [`t!`](crate::t)) gibt es
    /// in beiden Sprachen.
    pub(crate) fn toml_lesen<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, Text> {
        toml::from_str(text).map_err(|_| Text::beide(|| toml::from_str::<T>(text).err().map(|e| e.to_string()).unwrap_or_default()))
    }

    /// Nicht übersetzbarer Text: Daten des Nutzers oder Meldungen fremder Programme und Bibliotheken.
    pub fn roh(s: impl fmt::Display) -> Text {
        Text::beide(|| s.to_string())
    }

    pub fn in_sprache(&self, s: Sprache) -> &str {
        match s {
            Sprache::De => &self.de,
            Sprache::En => &self.en,
        }
    }

    /// Immer deutsch, auch innerhalb von [`in_sprache`]
    pub fn as_str(&self) -> &str {
        &self.de
    }

    /// Beide Sprachen in einem String, um durch fremden Code (libgit2) hindurchzukommen.
    #[cfg_attr(not(feature = "libgit2"), allow(dead_code))]
    pub(crate) fn packen(&self) -> String {
        format!("{}{TRENNER}{}", self.de, self.en)
    }

    /// Gegenstück zu [`Text::packen`]; anderer Text bleibt, wie er ist.
    #[cfg_attr(not(feature = "libgit2"), allow(dead_code))]
    pub(crate) fn auspacken(s: &str) -> Text {
        match s.split_once(TRENNER) {
            Some((de, en)) => Text { de: de.into(), en: en.into() },
            None => Text::roh(s),
        }
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.de
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.in_sprache(ausgabe()))
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.de, f)
    }
}

impl std::error::Error for Text {}

impl Serialize for Text {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.in_sprache(ausgabe()))
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, s: &str) -> bool {
        self.de == s
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, s: &&str) -> bool {
        self.de == *s
    }
}

/// Eine Meldung in beiden Sprachen: `t!("Konto {k} fehlt", "account {k} is missing")`, auch mit Argumenten wie bei
/// `format!` (beide Fassungen müssen dann alle benutzen). Eingesetzte [`Text`]e, [`Eur`] und [`Tag`] passen
/// sich der Sprache an.
#[macro_export]
macro_rules! t {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        $crate::sprache::Text::neu(|| format!($de $(, $arg)*), || format!($en $(, $arg)*))
    };
}

/// Betrag in Euro: `1234,50 €` bzw. `€1,234.50`
#[derive(Debug, Clone, Copy)]
pub struct Eur(pub Decimal);

impl fmt::Display for Eur {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match ausgabe() {
            Sprache::De => write!(f, "{} €", format!("{:.2}", self.0).replace('.', ",")),
            Sprache::En => {
                let z = englisch(self.0);
                match z.strip_prefix('-') {
                    Some(b) => write!(f, "-€{b}"),
                    None => write!(f, "€{z}"),
                }
            }
        }
    }
}

/// Zahl ohne Währung: `1234,50` bzw. `1,234.50`
#[derive(Debug, Clone, Copy)]
pub struct Zahl(pub Decimal);

impl fmt::Display for Zahl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match ausgabe() {
            Sprache::De => f.write_str(&format!("{:.2}", self.0).replace('.', ",")),
            Sprache::En => f.write_str(&englisch(self.0)),
        }
    }
}

/// `-1234.5` → `-1,234.50`
fn englisch(b: Decimal) -> String {
    let t = geld_text(b);
    let (vorzeichen, rest) = t.strip_prefix('-').map_or(("", t.as_str()), |r| ("-", r));
    let (ganz, cent) = rest.split_once('.').unwrap_or((rest, "00"));
    let mut aus = String::new();
    for (i, z) in ganz.chars().enumerate() {
        if i > 0 && (ganz.len() - i).is_multiple_of(3) {
            aus.push(',');
        }
        aus.push(z);
    }
    format!("{vorzeichen}{aus}.{cent}")
}

/// Datum: `24.11.2026` bzw. `24 Nov 2026`
#[derive(Debug, Clone, Copy)]
pub struct Tag(pub NaiveDate);

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match ausgabe() {
            Sprache::De => write!(f, "{}", self.0.format("%d.%m.%Y")),
            Sprache::En => write!(f, "{}", self.0.format("%-d %b %Y")),
        }
    }
}

/// `n` mit dem passenden englischen Wort: `1 commit`, `2 commits`
pub fn anzahl(n: impl fmt::Display, eins: &str, mehrere: &str) -> String {
    let n = n.to_string();
    let wort = if n == "1" { eins } else { mehrere };
    format!("{n} {wort}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Sprache::{De, En};

    #[test]
    fn deutsch_ist_der_standard() {
        let t = t!("Konto {} fehlt", "account {} is missing", "X");
        assert_eq!((t.to_string().as_str(), serde_json_text(&t)), ("Konto X fehlt", "\"Konto X fehlt\"".to_string()));
        in_sprache(En, || {
            assert_eq!((t.to_string().as_str(), serde_json_text(&t)), ("account X is missing", "\"account X is missing\"".to_string()));
            in_sprache(De, || assert_eq!(t.to_string(), "Konto X fehlt"));
            assert_eq!(t.to_string(), "account X is missing");
            // in anderen Threads gilt weiter Deutsch
            std::thread::scope(|s| s.spawn(|| assert_eq!(t.to_string(), "Konto X fehlt")).join().unwrap());
        });
        // auch nach einem Absturz
        let _ = std::panic::catch_unwind(|| in_sprache(En, || std::panic::resume_unwind(Box::new(()))));
        assert_eq!(t.to_string(), "Konto X fehlt");
    }

    fn serde_json_text(t: &Text) -> String {
        toml::Value::try_from(t).unwrap().to_string()
    }

    #[test]
    fn verschachtelt_mit_betrag_und_datum() {
        let grund = t!("zu spät", "too late");
        let betrag = Eur("-1234.5".parse().unwrap());
        let tag = Tag(NaiveDate::from_ymd_opt(2026, 9, 4).unwrap());
        let m = t!("{grund}: {betrag} am {tag}", "{grund}: {betrag} on {tag}");
        assert_eq!(m.in_sprache(De), "zu spät: -1234,50 € am 04.09.2026");
        assert_eq!(m.in_sprache(En), "too late: -€1,234.50 on 4 Sep 2026");
        let e = |s: &str| in_sprache(En, || Eur(s.parse().unwrap()).to_string());
        assert_eq!((e("0"), e("999.99"), e("1000"), e("1234567.891")), ("€0.00".into(), "€999.99".into(), "€1,000.00".into(), "€1,234,567.89".into()));
    }

    #[test]
    fn sprache_fremder_programme() {
        assert_eq!(programm_umgebung(), None, "unverändert wie im System");
        mit_programmen_in(En, || assert_eq!(programm_umgebung(), Some(("LANGUAGE", "en"))));
        assert_eq!(programm_umgebung(), None);
    }

    #[test]
    fn packen_und_auspacken() {
        let m = t!("eins", "one");
        assert_eq!(Text::auspacken(&m.packen()), m);
        assert_eq!(Text::auspacken("fatal: x").in_sprache(En), "fatal: x");
    }
}
