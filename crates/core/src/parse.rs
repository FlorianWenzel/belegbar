//! Zeilenbasierter Parser für die Beancount-Teilmenge.

use crate::model::*;
use crate::sprache::Text;
use crate::t;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::path::{Path, PathBuf};
use std::str::FromStr;

#[derive(Debug, Clone)]
pub struct ParseFehler {
    pub quelle: Quelle,
    pub meldung: Text,
}

#[derive(Debug, Default)]
pub struct Ergebnis {
    /// alle `include`-Muster mit vollem Pfad
    pub includes: Vec<String>,
    pub direktiven: Vec<Direktive>,
    pub fehler: Vec<ParseFehler>,
}

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Wort(String),
}

/// Zerlegt eine Zeile in Wörter und Strings in Anführungszeichen; `;` beginnt einen Kommentar.
fn tokens(s: &str) -> Result<Vec<Tok>, Text> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() && !matches!(c, ' ' | '\t' | '\r') {
            let art = if c == '\u{a0}' { t!(" (geschütztes Leerzeichen)", " (non-breaking space)") } else { Text::roh("") };
            return Err(t!(
                "unzulässiges Leerzeichen U+{:04X}{art} – Beancount erlaubt zum Einrücken und Trennen nur Leerzeichen und Tabs",
                "invalid space U+{:04X}{art} – Beancount only allows spaces and tabs for indenting and separating",
                c as u32
            ));
        } else if c.is_whitespace() {
            chars.next();
        } else if c == ';' {
            break;
        } else if c == '"' {
            chars.next();
            let mut buf = String::new();
            loop {
                match chars.next() {
                    Some('\\') => buf.extend(chars.next()),
                    Some('"') => break,
                    Some(ch) => buf.push(ch),
                    None => return Err(t!("String ohne schließendes Anführungszeichen", "string without a closing quotation mark")),
                }
            }
            out.push(Tok::Str(buf));
        } else {
            let mut buf = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == ';' {
                    break;
                }
                buf.push(ch);
                chars.next();
            }
            out.push(Tok::Wort(buf));
        }
    }
    Ok(out)
}

fn kontoname_ungueltig(konto: &str) -> Text {
    t!(
        "ungültiger Kontoname: {konto} – Wurzel Assets/Liabilities/Equity/Income/Expenses, jeder weitere Bestandteil beginnt mit einem Großbuchstaben oder einer Ziffer",
        "invalid account name: {konto} – it starts with Assets/Liabilities/Equity/Income/Expenses, and every further part starts with a capital letter or a digit"
    )
}

/// Kontoname nach Beancount: Wurzel (`Assets`, …) und mindestens ein weiterer Bestandteil; jeder
/// Bestandteil beginnt mit einem Großbuchstaben oder einer Ziffer, danach Buchstaben, Ziffern oder `-`.
fn ist_konto(s: &str) -> bool {
    let wurzeln = ["Assets", "Liabilities", "Equity", "Income", "Expenses"];
    let mut teile = s.split(':');
    wurzeln.contains(&teile.next().unwrap_or("")) && s.contains(':')
        && teile.all(|t| {
            let mut c = t.chars();
            c.next().is_some_and(|e| e.is_uppercase() || e.is_ascii_digit())
                && c.all(|c| c.is_alphanumeric() || c == '-')
        })
}

/// Zahl nach Beancount-Teilmenge: optionales Vorzeichen, Ziffern, optional `.` und Nachkommastellen
/// (kein `_`, kein Exponent, keine Tausenderpunkte).
fn ist_zahl(s: &str) -> bool {
    let s = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (ganz, nach) = s.split_once('.').unwrap_or((s, ""));
    !ganz.is_empty() && ganz.bytes().all(|b| b.is_ascii_digit()) && nach.bytes().all(|b| b.is_ascii_digit())
}

fn betrag_eur(toks: &[Tok]) -> Result<Decimal, Text> {
    match toks {
        [Tok::Wort(zahl), Tok::Wort(w)] if w == "EUR" => {
            if !ist_zahl(zahl) {
                return Err(t!("ungültiger Betrag: {zahl} (erlaubt: z. B. 1000.00 oder -12.5)", "invalid amount: {zahl} (allowed: e.g. 1000.00 or -12.5)"));
            }
            Decimal::from_str(zahl).map_err(|_| t!("ungültiger Betrag: {zahl}", "invalid amount: {zahl}"))
        }
        [Tok::Wort(_), Tok::Wort(w)] => Err(t!("nur EUR unterstützt, nicht {w}", "only EUR is supported, not {w}")),
        _ => Err(t!("Betrag erwartet: <zahl> EUR", "expected an amount: <number> EUR")),
    }
}

/// Liest eine Datei samt `include`s (Glob-Muster relativ zur einbindenden Datei).
pub fn datei(pfad: &Path, erg: &mut Ergebnis) {
    let quelle0 = |zeile| Quelle { datei: pfad.to_path_buf(), zeile };
    let text = match std::fs::read_to_string(pfad) {
        Ok(t) => t,
        Err(e) => {
            erg.fehler.push(ParseFehler { quelle: quelle0(0), meldung: t!("nicht lesbar: {e}", "can’t be read: {e}") });
            return;
        }
    };
    let basis = pfad.parent().unwrap_or(Path::new(".")).to_path_buf();

    // Die gerade offene Direktive, an die eingerückte Zeilen angehängt werden
    let mut offen: Option<Direktive> = None;

    let abschliessen = |d: Option<Direktive>, erg: &mut Ergebnis| {
        if let Some(d) = d {
            erg.direktiven.push(d);
        }
    };

    for (i, roh) in text.lines().enumerate() {
        let zeile = i + 1;
        let quelle = quelle0(zeile);
        let fehler = |erg: &mut Ergebnis, m: Text| erg.fehler.push(ParseFehler { quelle: quelle.clone(), meldung: m });

        let eingerueckt = roh.starts_with(' ') || roh.starts_with('\t');
        let toks = match tokens(roh) {
            Ok(t) => t,
            Err(m) => {
                fehler(erg, m);
                continue;
            }
        };
        if toks.is_empty() {
            if !eingerueckt {
                abschliessen(offen.take(), erg);
            }
            continue;
        }

        if eingerueckt {
            let Some(d) = offen.as_mut() else {
                fehler(erg, t!("eingerückte Zeile ohne Direktive", "indented line without a directive"));
                continue;
            };
            match (&toks[0], d) {
                // Metadaten: key: value
                (Tok::Wort(k), d) if k.ends_with(':') && !ist_konto(k.trim_end_matches(':')) => {
                    let key = k.trim_end_matches(':').to_string();
                    let wert = match toks.get(1) {
                        Some(Tok::Str(s)) | Some(Tok::Wort(s)) => s.clone(),
                        None => String::new(),
                    };
                    match d {
                        Direktive::Buchung(b) => { b.meta.insert(key, wert); }
                        Direktive::Eroeffnung { meta, .. } | Direktive::Dokument { meta, .. } => { meta.insert(key, wert); }
                        _ => {}
                    }
                }
                // Posting: Konto [Betrag EUR]
                (Tok::Wort(konto), Direktive::Buchung(b)) if ist_konto(konto) => {
                    let betrag = if toks.len() == 1 {
                        None
                    } else {
                        match betrag_eur(&toks[1..]) {
                            Ok(v) => Some(v),
                            Err(m) => {
                                fehler(erg, m);
                                continue;
                            }
                        }
                    };
                    b.postings.push(Posting { konto: konto.clone(), betrag });
                }
                (Tok::Wort(konto), Direktive::Buchung(_)) if konto.contains(':') && !konto.ends_with(':') => {
                    fehler(erg, kontoname_ungueltig(konto))
                }
                _ => fehler(erg, t!("unbekannte Zeile: {}", "unknown line: {}", roh.trim())),
            }
            continue;
        }

        // Neue Direktive auf oberster Ebene
        abschliessen(offen.take(), erg);

        match &toks[..] {
            [Tok::Wort(w), ..] if w == "option" || w == "plugin" => {}
            [Tok::Wort(w), Tok::Str(muster)] if w == "include" => {
                let voll = basis.join(muster);
                erg.includes.push(voll.to_string_lossy().into_owned());
                match glob::glob(&voll.to_string_lossy()) {
                    Ok(treffer) => {
                        let mut pfade: Vec<PathBuf> = treffer.filter_map(Result::ok).collect();
                        pfade.sort();
                        for p in pfade {
                            datei(&p, erg);
                        }
                    }
                    Err(e) => fehler(erg, t!("include-Muster ungültig: {e}", "invalid include pattern: {e}")),
                }
            }
            [Tok::Wort(d), Tok::Wort(art), rest @ ..] if d.len() == 10 && d.as_bytes()[4] == b'-' => {
                let Ok(datum) = NaiveDate::parse_from_str(d, "%Y-%m-%d") else {
                    fehler(erg, t!("ungültiges Datum: {d}", "invalid date: {d}"));
                    continue;
                };
                match (art.as_str(), rest) {
                    ("open", [Tok::Wort(konto), ..]) if ist_konto(konto) => {
                        offen = Some(Direktive::Eroeffnung { datum, konto: konto.clone(), meta: Meta::new(), quelle });
                    }
                    ("balance", [Tok::Wort(konto), betrag @ ..]) if ist_konto(konto) => match betrag_eur(betrag) {
                        Ok(betrag) => offen = Some(Direktive::Saldo { datum, konto: konto.clone(), betrag, quelle }),
                        Err(m) => fehler(erg, m),
                    },
                    ("document", [Tok::Wort(konto), Tok::Str(p)]) if ist_konto(konto) => {
                        offen = Some(Direktive::Dokument { datum, konto: konto.clone(), pfad: basis.join(p), meta: Meta::new(), quelle });
                    }
                    ("*" | "!" | "txn", strings) => {
                        let s: Vec<&String> = strings
                            .iter()
                            .filter_map(|t| if let Tok::Str(s) = t { Some(s) } else { None })
                            .collect();
                        let (payee, text) = match s.as_slice() {
                            [p, n] => ((*p).clone(), (*n).clone()),
                            [n] => (String::new(), (*n).clone()),
                            [] => (String::new(), String::new()),
                            _ => {
                                fehler(erg, t!("zu viele Strings im Buchungskopf", "too many strings in the first line of the transaction"));
                                continue;
                            }
                        };
                        offen = Some(Direktive::Buchung(Buchung {
                            datum,
                            flag: if art == "!" { Flag::Pruefen } else { Flag::Ok },
                            payee,
                            text,
                            meta: Meta::new(),
                            postings: vec![],
                            quelle,
                        }));
                    }
                    ("open" | "balance" | "document", [Tok::Wort(konto), ..]) if konto.contains(':') => {
                        fehler(erg, kontoname_ungueltig(konto))
                    }
                    _ => fehler(erg, t!("unbekannte Direktive: {}", "unknown directive: {}", roh.trim())),
                }
            }
            _ => fehler(erg, t!("unbekannte Zeile: {}", "unknown line: {}", roh.trim())),
        }
    }
    abschliessen(offen.take(), erg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zerlegt_strings_und_kommentare() {
        let t = tokens(r#"2026-01-01 * "Software AG" "Abo \"L\"" ; Kommentar"#).unwrap();
        assert_eq!(t.len(), 4);
        assert_eq!(t[3], Tok::Str("Abo \"L\"".into()));
    }

    #[test]
    fn kontonamen() {
        assert!(ist_konto("Assets:Bank:Giro"));
        assert!(ist_konto("Assets:Vorsteuer:Satz19"));
        assert!(ist_konto("Expenses:2026-Sonder"));
        assert!(ist_konto("Expenses:Gebühren"));
        assert!(!ist_konto("beleg"));
        assert!(!ist_konto("Assets"));
        assert!(!ist_konto("Assets:bank"));
        assert!(!ist_konto("Assets:Bank:giro"));
        assert!(!ist_konto("Assets:-Bank"));
    }

    /// Lädt `text` als Datei und liefert die Fehlermeldungen.
    fn fehler_von(name: &str, text: &str) -> Vec<Text> {
        let dir = std::env::temp_dir().join(format!("belegbar-parse-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let datei = dir.join("main.beancount");
        std::fs::write(&datei, text).unwrap();
        let l = crate::Ledger::load(&datei);
        std::fs::remove_dir_all(&dir).unwrap();
        l.fehler.into_iter().map(|f| f.meldung).collect()
    }

    #[test]
    fn lehnt_nicht_beancount_syntax_ab() {
        let konten = "2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Software\n";
        let buchung = |a: &str| format!("{konten}2026-01-05 * \"X\" \"Y\"\n  Expenses:Software  {a} EUR\n  Assets:Bank\n");
        assert_eq!(fehler_von("ok", &buchung("1000.00")), Vec::<Text>::new());
        for zahl in ["1_000", "1e3", "1,000.00", "1.000,00", ".5"] {
            let f = fehler_von("zahl", &buchung(zahl));
            assert!(f.iter().any(|m| m.contains("ungültiger Betrag")), "{zahl}: {f:?}");
        }
        // Kontobestandteil klein geschrieben
        let f = fehler_von("klein", &format!("{konten}2026-01-01 open Assets:bank\n"));
        assert!(f.iter().any(|m| m.contains("ungültiger Kontoname: Assets:bank")), "{f:?}");
        let f = fehler_von("klein2", &format!("{konten}2026-01-05 * \"X\" \"Y\"\n  Expenses:software  1.00 EUR\n  Assets:Bank\n"));
        assert!(f.iter().any(|m| m.contains("ungültiger Kontoname: Expenses:software")), "{f:?}");
        // doppelt eröffnet
        let f = fehler_von("doppelt", &format!("{konten}2021-01-01 open Assets:Bank\n"));
        assert!(f.iter().any(|m| m.contains("Assets:Bank") && m.contains("doppelt eröffnet")), "{f:?}");
        // Einrückung mit geschütztem Leerzeichen
        let nbsp = format!("{konten}2026-01-05 * \"X\" \"Y\"\n\u{a0}\u{a0}Expenses:Software  1.00 EUR\n  Assets:Bank\n");
        let f = fehler_von("nbsp", &nbsp);
        assert!(f.iter().any(|m| m.contains("U+00A0") && m.contains("geschütztes Leerzeichen")), "{f:?}");
        // im String bleibt es erlaubt
        assert_eq!(fehler_von("nbsp-string", &format!("{konten}2026-01-05 * \"X\u{a0}Y\" \"Z\"\n  Expenses:Software  1.00 EUR\n  Assets:Bank\n")), Vec::<Text>::new());
    }
}
