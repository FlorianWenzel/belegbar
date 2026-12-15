use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

/// Fundstelle einer Direktive, für Fehlermeldungen.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Quelle {
    pub datei: PathBuf,
    pub zeile: usize,
}

impl fmt::Display for Quelle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.datei.display(), self.zeile)
    }
}

pub type Meta = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Posting {
    pub konto: String,
    /// Betrag in EUR. `None` = vom Parser auszugleichen (in Beancount erlaubt, einmal pro Buchung).
    pub betrag: Option<Decimal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Flag {
    /// `*` – geprüft
    Ok,
    /// `!` – noch zu prüfen
    Pruefen,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Buchung {
    pub datum: NaiveDate,
    pub flag: Flag,
    pub payee: String,
    pub text: String,
    pub meta: Meta,
    pub postings: Vec<Posting>,
    pub quelle: Quelle,
}

impl Buchung {
    /// Betrag eines Postings; nach `Ledger::load` immer gesetzt.
    pub fn betrag(&self, konto_praefix: &str) -> Decimal {
        self.postings
            .iter()
            .filter(|p| konto_passt(&p.konto, konto_praefix))
            .filter_map(|p| p.betrag)
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Direktive {
    Eroeffnung { datum: NaiveDate, konto: String, meta: Meta, quelle: Quelle },
    Buchung(Buchung),
    Saldo { datum: NaiveDate, konto: String, betrag: Decimal, quelle: Quelle },
    /// `document`-Direktive; `meta` z. B. `buchung:` (Verknüpfung eines Belegs mit einer Buchung)
    Dokument { datum: NaiveDate, konto: String, pfad: PathBuf, meta: Meta, quelle: Quelle },
}

impl Direktive {
    pub fn datum(&self) -> NaiveDate {
        match self {
            Direktive::Eroeffnung { datum, .. }
            | Direktive::Saldo { datum, .. }
            | Direktive::Dokument { datum, .. } => *datum,
            Direktive::Buchung(b) => b.datum,
        }
    }
}

/// `Assets:Bank` passt auf `Assets:Bank` und `Assets:Bank:Giro`, nicht auf `Assets:Banking`.
pub fn konto_passt(konto: &str, praefix: &str) -> bool {
    konto == praefix || (konto.starts_with(praefix) && konto[praefix.len()..].starts_with(':'))
}

/// Serialisiert Beträge als String mit genau zwei Nachkommastellen und `.` (z. B. `"-8.32"`).
/// Verwendung: `#[serde(serialize_with = "belegbar_core::geld")]`.
pub fn geld<S: serde::Serializer>(b: &Decimal, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&geld_text(*b))
}

/// Betrag als Text mit genau zwei Nachkommastellen, ohne „-0.00“.
pub fn geld_text(b: Decimal) -> String {
    let b = b.round_dp(2);
    if b.is_zero() { "0.00".into() } else { format!("{b:.2}") }
}
