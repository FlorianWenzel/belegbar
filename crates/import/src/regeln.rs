//! Buchungsregeln: ordnen einer Bankbewegung die Gegenkonten zu.
//!
//! Die Regeln stehen als `[[regel]]` in `belegbar.toml` und werden hier einmal kompiliert
//! (reguläre Ausdrücke, Vorlagen). Die erste passende Regel gewinnt. Jede Regel liefert die
//! Gegenbuchungen ohne die Bankseite (die ergänzt der Renderer). Was keine Regel erkennt,
//! landet mit Flag `!` auf dem Konto `konten.ungeklaert` und muss vor dem Abschluss geklärt werden
//! (siehe [`belegbar_core::klaerung`]; Entscheidungen zu einzelnen Buchungen gehen den Regeln vor).
//!
//! Vorlagen (payee, text, konto, meta) kennen die Platzhalter `{monat}` (MM/JJJJ des
//! Buchungsdatums), `{gegenpartei}`, `{zweck}` (die ersten 80 Zeichen des Banktextes), `{1}` … `{9}` (Gruppen aus `regex`), `{finanzamt}`, `{firma}` und
//! `{konten.<rolle>}`; `{{` und `}}` stehen für geschweifte Klammern.

use crate::fyrst::Bewegung;
use belegbar_core::sprache::Text;
use belegbar_core::{Buchung, t};
use belegbar_core::konfig::{Konfig, RegelDef, Richtung};
use regex::{Captures, Regex};
use rust_decimal::{Decimal, RoundingStrategy};

#[derive(Debug, Clone, PartialEq)]
pub struct Gegenbuchung {
    pub konto: String,
    /// Vorzeichen aus Sicht des Gegenkontos
    pub betrag: Decimal,
}

#[derive(Debug, Clone)]
pub struct Vorschlag {
    pub payee: String,
    pub text: String,
    pub buchungen: Vec<Gegenbuchung>,
    /// `false` → Flag `!` (prüfen)
    pub sicher: bool,
    pub meta: Vec<(String, String)>,
}

/// Teilt einen Bruttobetrag in Netto + Steuer (`satz` in Prozent). Der Nettobetrag wird kaufmännisch
/// (half away from zero) auf Cent gerundet, die Steuer ist die Differenz – wie auf der Rechnung.
pub fn brutto_aufteilen(brutto: Decimal, satz: u32, konto: &str, steuer_konto: &str) -> Vec<Gegenbuchung> {
    let netto = (brutto / Decimal::new(100 + satz as i64, 2)).round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    vec![
        Gegenbuchung { konto: konto.to_string(), betrag: netto },
        Gegenbuchung { konto: steuer_konto.to_string(), betrag: brutto - netto },
    ]
}

/// [`brutto_aufteilen`] mit 19 %
pub fn brutto_mit_vorsteuer(brutto: Decimal, konto: &str, vorsteuer_konto: &str) -> Vec<Gegenbuchung> {
    brutto_aufteilen(brutto, 19, konto, vorsteuer_konto)
}

/// So viele Zeichen des Banktextes werden zum Buchungstext, wenn keine Regel einen vorgibt
const ZWECK_ZEICHEN: usize = 80;

/// Buchungstext ohne Regel
pub fn zweck(banktext: &str) -> String {
    banktext.chars().take(ZWECK_ZEICHEN).collect()
}

/// Die Bankbewegung zu einer importierten Buchung, aus Datum, Bankbetrag und Metadatum `bank` (höchstens
/// 160 Zeichen). Die Gegenpartei ist der Payee, wenn der Banktext mit ihm beginnt (so schreibt ihn
/// der Import ohne Regel), sonst unbekannt. `None` ohne Metadatum `bank`.
pub fn bewegung_aus(b: &Buchung, bank: &str) -> Option<Bewegung> {
    let text = b.meta.get("bank")?;
    let zeilen = match text.strip_prefix(b.payee.as_str()) {
        _ if text.is_empty() => vec![],
        Some("") => vec![text.clone()],
        Some(rest) if !b.payee.is_empty() && rest.starts_with(' ') => vec![b.payee.clone(), rest[1..].to_string()],
        _ => vec![text.clone()],
    };
    // Bewegungen ohne Verwendungszweck nennen den Vorgang als Payee
    let vorgang = if text.is_empty() { b.payee.clone() } else { String::new() };
    Some(Bewegung { datum: b.datum, valuta: b.datum, betrag: b.betrag(bank), vorgang, zeilen })
}

// ---------------------------------------------------------------- Vorlagen

#[derive(Debug, Clone)]
enum Teil {
    Text(String),
    Monat,
    Gegenpartei,
    Zweck,
    Gruppe(usize),
}

#[derive(Debug, Clone)]
struct Vorlage(Vec<Teil>);

impl Vorlage {
    /// `gruppen` = Anzahl der Gruppen im regulären Ausdruck der Regel (0 ohne Ausdruck).
    fn neu(s: &str, k: &Konfig, gruppen: usize) -> Result<Vorlage, Text> {
        let mut teile = Vec::new();
        let mut text = String::new();
        let mut zeichen = s.chars().peekable();
        while let Some(c) = zeichen.next() {
            match c {
                '{' if zeichen.peek() == Some(&'{') => {
                    zeichen.next();
                    text.push('{');
                }
                '}' if zeichen.peek() == Some(&'}') => {
                    zeichen.next();
                    text.push('}');
                }
                '}' => return Err(t!("`}}` ohne `{{` in „{s}\" (als `}}}}` schreiben)", "`}}` without `{{` in “{s}” (write it as `}}}}`)")),
                '{' => {
                    let mut name = String::new();
                    loop {
                        match zeichen.next() {
                            Some('}') => break,
                            Some(ch) => name.push(ch),
                            None => return Err(t!("Platzhalter ohne `}}` in „{s}\"", "placeholder without `}}` in “{s}”")),
                        }
                    }
                    let wert = match name.as_str() {
                        "monat" => Err(Teil::Monat),
                        "gegenpartei" => Err(Teil::Gegenpartei),
                        "zweck" => Err(Teil::Zweck),
                        "finanzamt" => Ok(k.firma.finanzamt.clone()),
                        "firma" => Ok(k.firma.name.clone()),
                        "konten.bank" => Ok(k.konten.bank.clone()),
                        "konten.vorsteuer_19" => Ok(k.konten.vorsteuer_19.clone()),
                        "konten.ust_forderung" => Ok(k.konten.ust_forderung.clone()),
                        "konten.ust_verbindlichkeit" => Ok(k.konten.ust_verbindlichkeit.clone()),
                        "konten.ust_19" => Ok(k.konten.ust_19.clone()),
                        "konten.ungeklaert" => Ok(k.konten.ungeklaert.clone()),
                        n if n.parse::<usize>().is_ok() => {
                            let g: usize = n.parse().unwrap();
                            if g == 0 || g > gruppen {
                                return Err(t!(
                                    "Platzhalter {{{g}}} in „{s}\": der Ausdruck `regex` hat {gruppen} Gruppe(n)",
                                    "placeholder {{{g}}} in “{s}”: the expression `regex` has {gruppen} group(s)"
                                ));
                            }
                            if !text.is_empty() {
                                teile.push(Teil::Text(std::mem::take(&mut text)));
                            }
                            teile.push(Teil::Gruppe(g));
                            continue;
                        }
                        n => return Err(t!("unbekannter Platzhalter {{{n}}} in „{s}\"", "unknown placeholder {{{n}}} in “{s}”")),
                    };
                    match wert {
                        Ok(w) => text.push_str(&w),
                        Err(teil) => {
                            if !text.is_empty() {
                                teile.push(Teil::Text(std::mem::take(&mut text)));
                            }
                            teile.push(teil);
                        }
                    }
                }
                c => text.push(c),
            }
        }
        if !text.is_empty() {
            teile.push(Teil::Text(text));
        }
        Ok(Vorlage(teile))
    }

    fn fuellen(&self, b: &Bewegung, gruppen: Option<&Captures>) -> String {
        let mut out = String::new();
        for t in &self.0 {
            match t {
                Teil::Text(s) => out.push_str(s),
                Teil::Monat => out.push_str(&b.datum.format("%m/%Y").to_string()),
                Teil::Gegenpartei => out.push_str(b.gegenpartei()),
                Teil::Zweck => out.push_str(&zweck(&b.text())),
                Teil::Gruppe(g) => out.push_str(gruppen.and_then(|c| c.get(*g)).map_or("", |m| m.as_str())),
            }
        }
        out
    }
}

// ---------------------------------------------------------------- Regeln

#[derive(Debug, Clone)]
struct Regel {
    enthaelt: Vec<String>,
    richtung: Option<Richtung>,
    gegenpartei: Option<String>,
    regex: Option<Regex>,
    payee: Vorlage,
    text: Vorlage,
    konto: Vorlage,
    /// Steuersatz und Steuerkonto, wenn der Betrag aufgeteilt wird
    steuer: Option<(u32, String)>,
    meta: Vec<(String, Vorlage)>,
    meta_regex: Vec<(String, Regex)>,
    /// `beleg_noetig = false`
    ohne_beleg: bool,
}

fn kompilieren(muster: &str, wo: &str) -> Result<Regex, Text> {
    Regex::new(muster).map_err(|e| t!("{wo}: ungültiger Ausdruck: {e}", "{wo}: invalid expression: {e}"))
}

impl Regel {
    fn neu(d: &RegelDef, k: &Konfig) -> Result<Regel, Text> {
        let regex = d.regex.as_deref().map(|r| kompilieren(r, "regex")).transpose()?;
        let gruppen = regex.as_ref().map_or(0, |r| r.captures_len() - 1);
        let vorlage = |s: &str, feld: &str| Vorlage::neu(s, k, gruppen).map_err(|e| Text::beide(|| format!("{feld}: {e}")));
        let steuer = match (d.vorsteuer, d.ust_satz) {
            (Some(satz), _) => Some((satz, k.konten.vorsteuer_19.clone())),
            (None, Some(satz)) => Some((satz, k.konten.steuerkonto(&d.konto, satz)?.to_string())),
            (None, None) => None,
        };
        Ok(Regel {
            enthaelt: d.enthaelt.clone(),
            richtung: d.richtung,
            gegenpartei: d.gegenpartei.clone(),
            payee: vorlage(&d.payee, "payee")?,
            text: vorlage(&d.text, "text")?,
            konto: vorlage(&d.konto, "konto")?,
            steuer,
            ohne_beleg: d.beleg_noetig == Some(false),
            meta: d.meta.iter().map(|(n, v)| Ok((n.clone(), vorlage(v, &format!("meta.{n}"))?))).collect::<Result<_, Text>>()?,
            meta_regex: d
                .meta_regex
                .iter()
                .map(|(n, r)| Ok((n.clone(), kompilieren(r, &format!("meta_regex.{n}"))?)))
                .collect::<Result<_, Text>>()?,
            regex,
        })
    }

    fn anwenden(&self, b: &Bewegung) -> Option<Vorschlag> {
        let text = b.text();
        if !self.enthaelt.is_empty() && !self.enthaelt.iter().any(|t| text.contains(t.as_str())) {
            return None;
        }
        match self.richtung {
            Some(Richtung::Eingang) if b.betrag <= Decimal::ZERO => return None,
            Some(Richtung::Ausgang) if b.betrag >= Decimal::ZERO => return None,
            _ => {}
        }
        if let Some(g) = &self.gegenpartei
            && !b.gegenpartei().starts_with(g.as_str())
        {
            return None;
        }
        let gruppen = match &self.regex {
            Some(r) => Some(r.captures(&text)?),
            None => None,
        };
        let g = gruppen.as_ref();
        let konto = self.konto.fuellen(b, g);
        let buchungen = match &self.steuer {
            Some((satz, steuer_konto)) => brutto_aufteilen(-b.betrag, *satz, &konto, steuer_konto),
            None => vec![Gegenbuchung { konto, betrag: -b.betrag }],
        };
        let mut meta: Vec<(String, String)> = self.meta.iter().map(|(n, v)| (n.clone(), v.fuellen(b, g))).collect();
        for (n, r) in &self.meta_regex {
            if let Some(c) = r.captures(&text) {
                let m = c.get(1).or_else(|| c.get(0)).map_or("", |m| m.as_str());
                meta.push((n.clone(), m.to_string()));
            }
        }
        Some(Vorschlag { payee: self.payee.fuellen(b, g), text: self.text.fuellen(b, g), buchungen, sicher: true, meta })
    }
}

/// Die kompilierten Regeln eines Datenverzeichnisses.
#[derive(Debug, Clone)]
pub struct Regelwerk {
    regeln: Vec<Regel>,
    ungeklaert: String,
}

impl Regelwerk {
    pub fn neu(k: &Konfig) -> Result<Regelwerk, Text> {
        let regeln = k
            .regeln
            .iter()
            .enumerate()
            .map(|(i, d)| Regel::neu(d, k).map_err(|e| t!("Regel {}: {e}", "rule {}: {e}", d.bezeichnung(i))))
            .collect::<Result<_, _>>()?;
        Ok(Regelwerk { regeln, ungeklaert: k.konten.ungeklaert.clone() })
    }

    pub fn anzahl(&self) -> usize {
        self.regeln.len()
    }

    /// Stammt die importierte Buchung aus einer Regel mit `beleg_noetig = false`? Die Regel wird aus
    /// Datum, Bankbetrag und Banktext (Metadatum `bank`, höchstens 160 Zeichen) neu bestimmt – so gilt
    /// eine geänderte Regel sofort, ohne die Auszüge erneut zu importieren.
    pub fn ohne_beleg(&self, b: &Buchung, bank: &str) -> bool {
        let Some(text) = b.meta.get("bank") else { return false };
        let bewegung = Bewegung {
            datum: b.datum,
            valuta: b.datum,
            betrag: b.betrag(bank),
            vorgang: String::new(),
            zeilen: vec![text.clone()],
        };
        self.erste(&bewegung).is_some_and(|i| self.regeln[i].ohne_beleg)
    }

    /// Nummer (ab 0) der ersten passenden Regel
    pub fn erste(&self, b: &Bewegung) -> Option<usize> {
        self.regeln.iter().position(|r| r.anwenden(b).is_some())
    }

    /// Erste passende Regel; sonst Flag `!` und Konto `konten.ungeklaert`.
    pub fn vorschlag(&self, b: &Bewegung) -> Vorschlag {
        self.regeln.iter().find_map(|r| r.anwenden(b)).unwrap_or_else(|| {
            let text = b.text();
            Vorschlag {
                payee: if b.gegenpartei().is_empty() { b.vorgang.clone() } else { b.gegenpartei().to_string() },
                text: zweck(&text),
                buchungen: vec![Gegenbuchung { konto: self.ungeklaert.clone(), betrag: -b.betrag }],
                sicher: false,
                meta: vec![],
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn bewegung(datum: &str, betrag: i64, zeilen: &[&str]) -> Bewegung {
        let d = NaiveDate::parse_from_str(datum, "%Y-%m-%d").unwrap();
        Bewegung {
            datum: d,
            valuta: d,
            betrag: Decimal::new(betrag, 2),
            vorgang: "SEPA Überweisung".into(),
            zeilen: zeilen.iter().map(|s| s.to_string()).collect(),
        }
    }

    const KONFIG: &str = r#"
[firma]
name = "Beispiel GmbH"
finanzamt = "Finanzamt Musterstadt"

[konten]
bank = "Assets:Bank:Giro"

[[regel]]
name = "Software-Abo"
enthaelt = ["Cloud Office", "cloudoffice"]
richtung = "ausgang"
payee = "Software AG"
text = "Cloud Office {monat}"
konto = "Expenses:Software"
vorsteuer = 19
meta_regex = { rechnung = '\b(RE\d{6})\b' }

[[regel]]
name = "USt-Erstattung"
regex = 'ERSTATT\.\S+ UMS\.ST (\d)VJ\.(\d{2})'
payee = "{finanzamt}"
text = "USt-Erstattung Q{1}/20{2}"
konto = "{konten.ust_forderung}"
meta = { ustva = "20{2}-Q{1}" }

[[regel]]
name = "Einlage"
richtung = "eingang"
gegenpartei = "Erika Mustermann"
payee = "Erika Mustermann"
text = "Einlage {{Gesellschafterin}}"
konto = "Equity:Kapitalruecklage"
meta = { art = "Einlage" }
"#;

    fn regelwerk() -> Regelwerk {
        Regelwerk::neu(&Konfig::aus_text(KONFIG).unwrap()).unwrap()
    }

    #[test]
    fn vorsteuer_wie_auf_der_rechnung() {
        let b = brutto_mit_vorsteuer(Decimal::new(2606, 2), "Expenses:Software", "Assets:Vorsteuer:Satz19");
        assert_eq!(b[0].betrag, Decimal::new(2190, 2));
        assert_eq!(b[1].betrag, Decimal::new(416, 2));
        let b = brutto_mit_vorsteuer(Decimal::new(4915, 2), "Expenses:Abgaben", "Assets:Vorsteuer:Satz19");
        assert_eq!(b[0].betrag, Decimal::new(4130, 2));
        assert_eq!(b[1].betrag, Decimal::new(785, 2));
        // Erstattung (negativer Bruttobetrag): Rundung weg von null
        let b = brutto_mit_vorsteuer(Decimal::new(-2606, 2), "Expenses:Software", "Assets:Vorsteuer:Satz19");
        assert_eq!(b[0].betrag, Decimal::new(-2190, 2));
        assert_eq!(b[1].betrag, Decimal::new(-416, 2));
    }

    #[test]
    fn abo_mit_vorsteuer_und_rechnungsnummer() {
        let v = regelwerk().vorschlag(&bewegung("2026-03-04", -1190, &["Software AG", "RE123456 Cloud Office Basis"]));
        assert!(v.sicher);
        assert_eq!(v.payee, "Software AG");
        assert_eq!(v.text, "Cloud Office 03/2026");
        assert_eq!(v.buchungen[0], Gegenbuchung { konto: "Expenses:Software".into(), betrag: Decimal::new(1000, 2) });
        assert_eq!(v.buchungen[1], Gegenbuchung { konto: "Assets:Vorsteuer:Satz19".into(), betrag: Decimal::new(190, 2) });
        assert_eq!(v.meta, vec![("rechnung".to_string(), "RE123456".to_string())]);
        // Richtung passt nicht → ungeklärt
        let v = regelwerk().vorschlag(&bewegung("2026-03-04", 1190, &["Software AG", "Cloud Office Gutschrift"]));
        assert!(!v.sicher);
    }

    #[test]
    fn ust_erstattung_mit_gruppen() {
        let v = regelwerk().vorschlag(&bewegung(
            "2026-04-22",
            1248,
            &["FA MUSTERSTADT", "ERSTATT.12/345/67890 UMS.ST 1VJ.26 12,48 EUR"],
        ));
        assert_eq!(v.payee, "Finanzamt Musterstadt");
        assert_eq!(v.text, "USt-Erstattung Q1/2026");
        assert_eq!(v.buchungen, vec![Gegenbuchung { konto: "Assets:Forderungen:Umsatzsteuer".into(), betrag: Decimal::new(-1248, 2) }]);
        assert_eq!(v.meta, vec![("ustva".to_string(), "2026-Q1".to_string())]);
    }

    #[test]
    fn gegenpartei_und_richtung() {
        let w = regelwerk();
        let v = w.vorschlag(&bewegung("2026-02-17", 100000, &["Erika Mustermann", "abc123"]));
        assert!(v.sicher);
        assert_eq!(v.text, "Einlage {Gesellschafterin}");
        assert_eq!(v.buchungen[0].konto, "Equity:Kapitalruecklage");
        let v = w.vorschlag(&bewegung("2026-02-17", -100000, &["Erika Mustermann", "Rückzahlung"]));
        assert!(!v.sicher);
        assert_eq!(v.payee, "Erika Mustermann");
        assert_eq!(v.buchungen, vec![Gegenbuchung { konto: "Expenses:Ungeklaert".into(), betrag: Decimal::new(100000, 2) }]);
        // ohne Gegenpartei → Vorgang als Payee
        let v = w.vorschlag(&bewegung("2026-02-18", -500, &[]));
        assert_eq!(v.payee, "SEPA Überweisung");
    }

    #[test]
    fn steuersatz_und_platzhalter_der_festen_zuordnung() {
        let regel = |konto: &str, satz: u32| {
            let t = format!(
                "[konten]\nvorsteuer_7 = \"Assets:V7\"\nust_7 = \"Liabilities:U7\"\n[[regel]]\ngegenpartei = \"Verlag\"\n\
                 payee = \"{{gegenpartei}}\"\ntext = \"{{zweck}}\"\nkonto = \"{konto}\"\nust_satz = {satz}"
            );
            Regelwerk::neu(&Konfig::aus_text(&t).unwrap())
        };
        let b = bewegung("2026-03-04", -1070, &["Verlag Nord", "Buch 7"]);
        let v = regel("Expenses:Buecher", 7).unwrap().vorschlag(&b);
        assert_eq!((v.payee.as_str(), v.text.as_str()), ("Verlag Nord", "Verlag Nord Buch 7"));
        assert_eq!(v.buchungen[1], Gegenbuchung { konto: "Assets:V7".into(), betrag: Decimal::new(70, 2) });
        // Einnahme: Umsatzsteuer, im Haben
        let b = bewegung("2026-03-04", 11900, &["Verlag Nord"]);
        let v = regel("Income:Erloese", 19).unwrap().vorschlag(&b);
        assert_eq!(v.buchungen[1], Gegenbuchung { konto: "Liabilities:Umsatzsteuer:Satz19".into(), betrag: Decimal::new(-1900, 2) });
        let v = regel("Income:Erloese", 7).unwrap().vorschlag(&b);
        assert_eq!((v.buchungen[0].betrag, v.buchungen[1].konto.as_str()), (Decimal::new(-11121, 2), "Liabilities:U7"));
        assert!(regel("Equity:X", 7).unwrap_err().contains("keine Umsatzsteuer"));
    }

    #[test]
    fn beispielkonfiguration_ist_gueltig() {
        let k = Konfig::aus_text(include_str!("../../../beispiel/belegbar.toml")).unwrap();
        let w = Regelwerk::neu(&k).unwrap();
        assert_eq!(w.anzahl(), 2);
        let v = w.vorschlag(&bewegung("2026-01-30", -500, &["Saldo der Abschlussposten"]));
        assert_eq!((v.payee.as_str(), v.text.as_str()), ("Bank", "Kontoführung 01/2026"));
    }

    #[test]
    fn fehlerhafte_regeln() {
        let fehler = |regel: &str| {
            let k = Konfig::aus_text(&format!("[[regel]]\nname = \"x\"\n{regel}")).unwrap();
            Regelwerk::neu(&k).unwrap_err()
        };
        assert!(fehler("payee = \"a\"\ntext = \"{2}\"\nkonto = \"b\"\nregex = '(a)'").contains("1 Gruppe"));
        assert!(fehler("payee = \"{wer}\"\ntext = \"t\"\nkonto = \"b\"").contains("unbekannter Platzhalter"));
        assert!(fehler("payee = \"a\"\ntext = \"t\"\nkonto = \"b\"\nregex = '('").contains("ungültiger Ausdruck"));
        assert!(fehler("payee = \"a\"\ntext = \"t}\"\nkonto = \"b\"").contains("Regel „x\""));
    }
}
