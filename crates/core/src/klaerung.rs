//! Ungeklärte Buchungen und ihre Klärung („Wofür war das?").
//!
//! ## Was „ungeklärt" heißt
//!
//! Eine Buchung ist ungeklärt, wenn sie das Flag `!` trägt **oder** auf `konten.ungeklaert` steht
//! ([`ist_ungeklaert`]). Beides zeigt die Oberfläche als denselben Zustand.
//!
//! ## Wo die Entscheidung steht
//!
//! 1. **Im Journal** – maßgeblich für alle Auswertungen. Geändert werden nur die Zeilen der einen
//!    Buchung ([`buchung_aendern`]): Flag, Text und die Postings außer dem Bankposting. Alles andere
//!    bleibt Byte für Byte gleich.
//! 2. **In `journal/<jahr>/klaerungen.toml`** – weil `import --force` die Monatsdateien neu schreibt.
//!    Je Buchung ein Eintrag mit dem stabilen Schlüssel ([`crate::belege::schluessel_alle`]) und dem
//!    vollständigen Ergebnis (Payee, Text, Gegenbuchungen). Beim Import hat der Eintrag **Vorrang vor
//!    den Buchungsregeln**. Er entfällt, wenn die Regeln ohnehin dasselbe ergeben („immer so").
//!
//! Beancount liest die Datei nicht; sie ist nur für den Import da. Gleiche Buchungen am selben Tag
//! unterscheidet der Schlüssel durch `#2`, `#3`, … in Journalreihenfolge.

use crate::model::*;
use crate::sprache::Text;
use crate::ustva::quote;
use crate::{Konfig, konto_passt, t};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Flag `!` oder Posting auf dem Sammelkonto
pub fn ist_ungeklaert(b: &Buchung, k: &Konfig) -> bool {
    b.flag == Flag::Pruefen || auf_sammelkonto(b, k)
}

/// Steht die Buchung (auch teilweise) auf `konten.ungeklaert`?
pub fn auf_sammelkonto(b: &Buchung, k: &Konfig) -> bool {
    b.postings.iter().any(|p| p.konto == k.konten.ungeklaert)
}

/// Eine Gegenbuchung (Vorzeichen aus Sicht des Gegenkontos)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Posten {
    pub konto: String,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
}

/// Entscheidung zu einer Buchung: das vollständige Ergebnis ohne das Bankposting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Klaerung {
    /// Schlüssel der Buchung, z. B. `2026-02-10/-3.00/1a2b3c4d` (Doppelte: `…#2`)
    pub buchung: String,
    pub payee: String,
    pub text: String,
    /// ausdrücklich wieder ungeklärt, obwohl eine Regel passt (Flag `!`)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offen: bool,
    pub posten: Vec<Posten>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Datei {
    version: u32,
    #[serde(default, rename = "klaerung")]
    klaerungen: Vec<Klaerung>,
}

/// Formatversion von `klaerungen.toml`
const VERSION: u32 = 1;

/// Datei mit den Klärungen eines Jahres (Jahr der Buchung), relativ zum Datenverzeichnis.
pub fn datei_rel(jahr: i32) -> String {
    format!("journal/{jahr}/klaerungen.toml")
}

pub fn aus_text(text: &str) -> Result<Vec<Klaerung>, Text> {
    let d: Datei = Text::toml_lesen(text)?;
    if d.version != VERSION {
        return Err(t!("Format {} – diese Belegbar-Version kennt nur {VERSION}", "format {} – this version of Belegbar only knows {VERSION}", d.version));
    }
    Ok(d.klaerungen)
}

/// Alle Klärungen des Datenverzeichnisses. Eine nicht lesbare Datei ist ein Fehler: sonst gingen
/// Entscheidungen beim Neuimport unbemerkt verloren.
pub fn alle(root: &Path) -> Result<Vec<Klaerung>, Text> {
    let mut v = Vec::new();
    let Ok(jahre) = std::fs::read_dir(root.join("journal")) else { return Ok(v) };
    let mut dateien: Vec<_> = jahre.flatten().map(|e| e.path().join("klaerungen.toml")).filter(|p| p.is_file()).collect();
    dateien.sort();
    for p in dateien {
        let rel = crate::belege::relativ(root, &p);
        let t = std::fs::read_to_string(&p).map_err(|e| Text::roh(format!("{rel}: {e}")))?;
        v.extend(aus_text(&t).map_err(|e| Text::beide(|| format!("{rel}: {e}")))?);
    }
    Ok(v)
}

/// Inhalt von `klaerungen.toml`, nach Schlüssel sortiert (so stören sich zwei Geräte selten).
pub fn als_text(klaerungen: &[Klaerung]) -> String {
    let s = |t: &str| toml::Value::String(t.to_string()).to_string();
    let mut liste: Vec<&Klaerung> = klaerungen.iter().collect();
    liste.sort_by(|a, b| a.buchung.cmp(&b.buchung));
    let mut out = format!(
        "# Belegbar: Entscheidungen zu einzelnen Buchungen. Der Import übernimmt sie, wenn ein Kontoauszug\n\
         # erneut eingelesen wird. Diese Datei schreibt Belegbar; eigene Kommentare bleiben nicht erhalten.\n\
         version = {VERSION}\n"
    );
    for k in liste {
        out.push_str(&format!("\n[[klaerung]]\nbuchung = {}\npayee = {}\ntext = {}\n", s(&k.buchung), s(&k.payee), s(&k.text)));
        if k.offen {
            out.push_str("offen = true\n");
        }
        out.push_str("posten = [\n");
        for p in &k.posten {
            out.push_str(&format!("  {{ konto = {}, betrag = {} }},\n", s(&p.konto), s(&geld_text(p.betrag))));
        }
        out.push_str("]\n");
    }
    out
}

// ---------------------------------------------------------------- Journal ändern

/// Posting-Zeile im Format des Imports
pub fn posting_zeile(konto: &str, betrag: Decimal) -> String {
    format!("  {konto:<40} {:>14}", format!("{betrag:.2} EUR"))
}

/// Neuer Inhalt einer Buchung; `None` lässt den Teil unverändert.
#[derive(Debug, Default)]
pub struct Neu<'a> {
    pub flag: Option<Flag>,
    pub payee: Option<&'a str>,
    pub text: Option<&'a str>,
    /// ersetzt alle Postings außer denen auf dem Bankkonto
    pub posten: Option<&'a [Posten]>,
}

/// Ändert im Text einer Journaldatei genau die Buchung, deren Kopf in Zeile `zeile` (ab 1) steht.
/// Metadaten, Kommentare, Bankposting und alle anderen Zeilen bleiben Byte für Byte erhalten.
pub fn buchung_aendern(text: &str, zeile: usize, bank: &str, neu: &Neu) -> Result<String, Text> {
    let zeilen: Vec<&str> = text.split_inclusive('\n').collect();
    let i = zeile.checked_sub(1).filter(|i| *i < zeilen.len()).ok_or_else(|| t!("Buchung nicht gefunden", "transaction not found"))?;
    let mut out: String = zeilen[..i].concat();
    out.push_str(&kopf_aendern(zeilen[i], neu)?);
    // wie der Parser: eingerückte Zeilen gehören dazu (auch leere); alles andere beendet die Buchung
    let ende = i + 1 + zeilen[i + 1..].iter().take_while(|z| z.starts_with([' ', '\t'])).count();
    let mut posten = neu.posten;
    let mut gefunden = posten.is_none();
    for z in &zeilen[i + 1..ende] {
        let konto = z.split_whitespace().next().unwrap_or("");
        let gegen = ["Assets:", "Liabilities:", "Equity:", "Income:", "Expenses:"].iter().any(|w| konto.starts_with(w) && konto.len() > w.len())
            && !konto_passt(konto, bank);
        if neu.posten.is_none() || !gegen {
            out.push_str(z);
            continue;
        }
        if let Some(p) = posten.take() {
            let umbruch = if z.ends_with("\r\n") { "\r\n" } else { "\n" };
            let block = p.iter().map(|p| posting_zeile(&p.konto, p.betrag)).collect::<Vec<_>>().join(umbruch);
            out.push_str(&block);
            gefunden = true;
        } else {
            continue;
        }
        // Zeilenende der ersten ersetzten Zeile; fehlt es (Dateiende), folgt höchstens noch eine ersetzte Zeile
        out.push_str(if z.ends_with("\r\n") { "\r\n" } else { "\n" });
    }
    if !gefunden {
        return Err(t!("die Buchung hat kein Gegenkonto", "the transaction has no other account besides the bank account"));
    }
    out.push_str(&zeilen[ende..].concat());
    Ok(out)
}

/// Kopfzeile: `<datum> <flag> ["payee"] "text" …`
fn kopf_aendern(z: &str, neu: &Neu) -> Result<String, Text> {
    let b = z.as_bytes();
    let kein_kopf = || t!("keine Buchung in dieser Zeile: {}", "no transaction in this line: {}", z.trim());
    if b.len() < 12 || !b[..4].iter().all(u8::is_ascii_digit) || !z.is_char_boundary(10) {
        return Err(kein_kopf());
    }
    let start = 10 + b[10..].iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
    let laenge = b[start..].iter().take_while(|c| !c.is_ascii_whitespace()).count();
    let flag = start..start + laenge;
    if !matches!(&z[flag.clone()], "*" | "!" | "txn") {
        return Err(kein_kopf());
    }
    // Strings in Anführungszeichen (Bytepositionen samt Anführungszeichen)
    let mut strings = Vec::new();
    let mut p = flag.end;
    while p < b.len() && b[p] != b';' {
        if b[p] != b'"' {
            p += 1;
            continue;
        }
        let von = p;
        p += 1;
        while p < b.len() && b[p] != b'"' {
            p += if b[p] == b'\\' { 2 } else { 1 };
        }
        p = (p + 1).min(b.len());
        strings.push(von..p);
    }
    let mut ersetzen: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    if let Some(f) = neu.flag {
        ersetzen.push((flag, if f == Flag::Ok { "*".into() } else { "!".into() }));
    }
    if let Some(t) = neu.payee {
        let [payee, _] = strings.as_slice() else { return Err(t!("Buchung ohne Empfänger", "transaction without a payee")) };
        ersetzen.push((payee.clone(), quote(t)));
    }
    if let Some(t) = neu.text {
        ersetzen.push((strings.last().ok_or_else(|| t!("Buchung ohne Text", "transaction without a description"))?.clone(), quote(t)));
    }
    let mut out = z.to_string();
    for (wo, was) in ersetzen.into_iter().rev() {
        out.replace_range(wo, &was);
    }
    Ok(out)
}

/// Setzt in der `document`-Direktive in Zeile `zeile` (ab 1) ein anderes Konto ein.
pub fn dokument_konto(text: &str, zeile: usize, alt: &str, neu: &str) -> Result<String, Text> {
    let mut zeilen: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let z = zeile.checked_sub(1).and_then(|i| zeilen.get_mut(i)).ok_or_else(|| t!("Verknüpfung nicht gefunden", "link not found"))?;
    if !z.contains(&format!(" {alt} ")) {
        return Err(t!("keine Verknüpfung am Konto {alt} in Zeile {zeile}", "no link for account {alt} in line {zeile}"));
    }
    *z = z.replacen(&format!(" {alt} "), &format!(" {neu} "), 1);
    Ok(zeilen.concat())
}

// ---------------------------------------------------------------- Neues Konto

/// Kontobestandteil nach Beancount aus einem Namen: Umlaute umschrieben, Wörter zusammengezogen
/// („Büro & Porto" → `BueroPorto`). `None`, wenn nichts Brauchbares übrig bleibt.
pub fn kontobestandteil(name: &str) -> Option<String> {
    let mut out = String::new();
    let mut wortanfang = true;
    for c in name.chars() {
        let einzeln = [c as u8];
        let t: &str = match c {
            'ä' => "ae",
            'ö' => "oe",
            'ü' => "ue",
            'Ä' => "Ae",
            'Ö' => "Oe",
            'Ü' => "Ue",
            'ß' => "ss",
            'é' | 'è' | 'ê' | 'É' => "e",
            'á' | 'à' | 'â' => "a",
            'ó' | 'ò' | 'ô' => "o",
            'ç' => "c",
            'ñ' => "n",
            c if c.is_ascii_alphanumeric() => std::str::from_utf8(&einzeln).expect("ASCII"),
            _ => {
                wortanfang = true;
                continue;
            }
        };
        if out.len() + t.len() > 40 {
            break;
        }
        if wortanfang {
            out.push(t.as_bytes()[0].to_ascii_uppercase() as char);
            out.push_str(&t[1..]);
        } else {
            out.push_str(t);
        }
        wortanfang = false;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posten(v: &[(&str, &str)]) -> Vec<Posten> {
        v.iter().map(|(k, b)| Posten { konto: k.to_string(), betrag: b.parse().unwrap() }).collect()
    }

    const VORHER: &str = "; Kopf mit „Umlaut“\r\n\
2026-02-10 ! \"Muster Handel KG\" \"Alt \\\\ ; Text\" ; Notiz\n\
\x20 bank: \"Muster Handel KG\"\n\
\x20 ; Kommentar bleibt\n\
\tExpenses:Ungeklaert    3.00 EUR\n\
\x20 Assets:Bank:Giro      -3.00 EUR ; Bank\n\
\n\
2026-02-11 ! \"B\" \"b\"\n\
\x20 Expenses:Ungeklaert    1.00 EUR\n\
\x20 Assets:Bank:Giro";

    #[test]
    fn aendert_nur_die_buchung() {
        let p = posten(&[("Expenses:Buero", "2.52"), ("Assets:Vorsteuer:Satz19", "0.48")]);
        let neu = Neu { flag: Some(Flag::Ok), text: Some("Papier \"A4\""), posten: Some(&p), payee: None };
        let t = buchung_aendern(VORHER, 2, "Assets:Bank:Giro", &neu).unwrap();
        let erwartet = VORHER
            .replacen("2026-02-10 ! ", "2026-02-10 * ", 1)
            .replace("\"Alt \\\\ ; Text\"", "\"Papier 'A4'\"")
            .replacen(
                "\tExpenses:Ungeklaert    3.00 EUR\n",
                "  Expenses:Buero                                 2.52 EUR\n  Assets:Vorsteuer:Satz19                        0.48 EUR\n",
                1,
            );
        assert_eq!(t, erwartet);
        // nur bestätigen: genau ein Zeichen
        let t = buchung_aendern(VORHER, 8, "Assets:Bank:Giro", &Neu { flag: Some(Flag::Ok), ..Default::default() }).unwrap();
        assert_eq!(t, VORHER.replace("2026-02-11 !", "2026-02-11 *"));
        assert!(buchung_aendern(VORHER, 1, "Assets:Bank:Giro", &neu).is_err());
        assert!(buchung_aendern(VORHER, 99, "Assets:Bank:Giro", &neu).is_err());
    }

    #[test]
    fn aufteilung_wird_ersetzt() {
        let t = "2026-01-01 * \"A\" \"a\"\n  Assets:Bank  -3.00 EUR\n  Expenses:X  1.00 EUR\n  note: \"n\"\n  Expenses:Y  2.00 EUR\n";
        let n = buchung_aendern(t, 1, "Assets:Bank", &Neu { posten: Some(&posten(&[("Expenses:Z", "3")])), ..Default::default() }).unwrap();
        assert_eq!(n, format!("2026-01-01 * \"A\" \"a\"\n  Assets:Bank  -3.00 EUR\n{}\n  note: \"n\"\n", posting_zeile("Expenses:Z", "3".parse().unwrap())));
    }

    #[test]
    fn datei_hin_und_zurueck() {
        let a = Klaerung {
            buchung: "2026-02-10/-3.00/1a2b3c4d#2".into(),
            payee: "A \"B\" \\ C".into(),
            text: "Ümlaut".into(),
            offen: false,
            posten: posten(&[("Expenses:Buero", "2.52"), ("Assets:Vorsteuer:Satz19", "0.48")]),
        };
        let b = Klaerung { buchung: "2026-01-10/-3.00/1a2b3c4d".into(), offen: true, ..a.clone() };
        let t = als_text(&[a.clone(), b.clone()]);
        assert_eq!(aus_text(&t).unwrap(), [b, a]);
        assert!(aus_text(&t.replace("version = 1", "version = 2")).unwrap_err().contains("nur 1"));
        assert!(aus_text(&t.replace("payee", "empfaenger")).is_err());
    }

    #[test]
    fn kontobestandteile() {
        for (name, soll) in [
            ("Büromaterial", "Bueromaterial"),
            ("Öl & Überführung", "OelUeberfuehrung"),
            ("1&1 Hosting", "11Hosting"),
            ("Reise-kosten (groß)", "ReiseKostenGross"),
        ] {
            assert_eq!(kontobestandteil(name).as_deref(), Some(soll), "{name}");
        }
        assert_eq!(kontobestandteil(" – "), None);
    }
}
