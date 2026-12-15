//! Umsatzsteuer-Voranmeldung (vierteljährlich): Umsätze und Umsatzsteuer (Kz 81/86),
//! Vorsteuer (Kz 66), Vorauszahlung bzw. Erstattung (Kz 83) und die Abschlussbuchung, die alle
//! Umsatzsteuer- und Vorsteuerkonten des Quartals gegen eine Forderung (Erstattung) bzw.
//! Verbindlichkeit (Zahllast) gegenüber dem Finanzamt ausgleicht.
//!
//! Bemessungsgrundlagen: Summe der Erlöskonten (`Income:…`) des Quartals, deren `open`-Direktive
//! das Metadatum `ust: "19"` bzw. `ust: "7"` trägt (`"0"` oder `"frei"`: steuerfrei, zählt nicht).
//! Die Steuer selbst kommt aus den gebuchten Konten (`konten.ust_19`, `konten.ust_7`).

use crate::konfig::Konfig;
use crate::ledger::Ledger;
use crate::model::{geld, geld_text, konto_passt};
use crate::sprache::{self, Sprache, Text};
use crate::t;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Ustva {
    pub jahr: i32,
    pub quartal: u32,
    pub von: NaiveDate,
    pub bis: NaiveDate,
    /// Kz 81: Bemessungsgrundlage der steuerpflichtigen Umsätze zu 19 % (netto)
    #[serde(serialize_with = "geld")]
    pub kz81: Decimal,
    /// Umsatzsteuer 19 % laut Konto `konten.ust_19`
    #[serde(serialize_with = "geld")]
    pub ust81: Decimal,
    /// Kz 86: Bemessungsgrundlage der steuerpflichtigen Umsätze zu 7 % (netto)
    #[serde(serialize_with = "geld")]
    pub kz86: Decimal,
    /// Umsatzsteuer 7 % laut Konto `konten.ust_7`
    #[serde(serialize_with = "geld")]
    pub ust86: Decimal,
    /// Kz 66: Vorsteuerbeträge aus Rechnungen (19 % und 7 %)
    #[serde(serialize_with = "geld")]
    pub kz66: Decimal,
    /// Kz 83: verbleibende Vorauszahlung = Umsatzsteuer − Vorsteuer (negativ = Erstattung)
    #[serde(serialize_with = "geld")]
    pub kz83: Decimal,
    /// Abgabefrist (siehe [`crate::fristen::ustva_frist`])
    pub frist: Option<NaiveDate>,
    /// Abschlussbuchung (`ustva_abschluss: "<jahr>-Q<n>"`) existiert schon
    pub gebucht: bool,
    /// Nach der Abschlussbuchung hinzugekommene, noch nicht abgeschlossene Änderung von Kz 83
    /// (z. B. eine nachträglich gebuchte Rechnung des Quartals); 0, solange nicht verbucht.
    #[serde(serialize_with = "geld")]
    pub nachtrag: Decimal,
    /// Anzahl der schon gebuchten Korrekturen (`ustva_korrektur`)
    pub korrekturen: u32,
    /// Hinweise zur Plausibilität (z. B. Steuer ≠ Bemessungsgrundlage × Steuersatz)
    pub hinweise: Vec<Text>,
    /// Steuerkonten und der Betrag, den die (nächste) Abschluss- bzw. Korrekturbuchung ausgleicht
    #[serde(skip)]
    pub ausgleich: Vec<(String, Decimal)>,
}

impl Ustva {
    /// Kennung der Abschlussbuchung, z. B. `2026-Q4`
    pub fn kennung(&self) -> String {
        kennung(self.jahr, self.quartal)
    }

    /// Gibt es etwas zu verbuchen? Vor der Abschlussbuchung immer; danach nur, wenn
    /// Steuerkonten des Quartals wieder einen Rest haben (dann als Korrektur).
    pub fn zu_buchen(&self) -> bool {
        !self.gebucht || self.ausgleich.iter().any(|(_, b)| !b.is_zero())
    }
}

pub fn kennung(jahr: i32, quartal: u32) -> String {
    format!("{jahr}-Q{quartal}")
}

/// Betrag in Meldungen zur UStVA: deutsch mit Punkt wie im Journal, englisch `€1,234.50`
struct Euro(Decimal);

impl std::fmt::Display for Euro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match sprache::ausgabe() {
            Sprache::De => write!(f, "{} €", geld_text(self.0)),
            Sprache::En => sprache::Eur(self.0).fmt(f),
        }
    }
}

/// Erster und letzter Tag eines Quartals; `None` bei Quartal außerhalb 1–4.
pub fn grenzen(jahr: i32, quartal: u32) -> Option<(NaiveDate, NaiveDate)> {
    if !(1..=4).contains(&quartal) {
        return None;
    }
    let start = NaiveDate::from_ymd_opt(jahr, 3 * quartal - 2, 1)?;
    let ende = if quartal == 4 {
        NaiveDate::from_ymd_opt(jahr, 12, 31)
    } else {
        NaiveDate::from_ymd_opt(jahr, 3 * quartal + 1, 1).and_then(|d| d.pred_opt())
    }?;
    Some((start, ende))
}

/// Gehört das Konto erkennbar zur Umsatzsteuer (ein Bestandteil enthält „Umsatzsteuer",
/// „Vorsteuer" oder ist „USt")?
fn sieht_nach_steuer_aus(konto: &str) -> bool {
    konto.split(':').skip(1).any(|t| {
        let t = t.to_lowercase();
        t.contains("umsatzsteuer") || t.contains("vorsteuer") || t == "ust" || t.starts_with("ust-")
    })
}

/// Berechnet die UStVA eines Quartals; die eigenen Abschluss- und Korrekturbuchungen zählen nicht
/// zu den Kennzahlen. Fehler (statt falscher Zahlen), wenn Erlöse ohne `ust`-Metadatum, Erlöse zu
/// 7 % ohne `konten.ust_7`, Steuer ohne passende Erlöse (oder umgekehrt) oder Steuerkonten
/// bebucht sind, die keiner Rolle in `[konten]` entsprechen.
pub fn berechnen(l: &Ledger, k: &Konfig, jahr: i32, quartal: u32) -> Result<Ustva, Text> {
    let (von, bis) = grenzen(jahr, quartal).ok_or_else(|| t!("Quartal muss 1–4 sein", "the quarter must be 1–4"))?;
    let soll = kennung(jahr, quartal);
    let kt = &k.konten;
    let vorsteuer: Vec<&str> = std::iter::once(kt.vorsteuer_19.as_str()).chain(kt.vorsteuer_7.as_deref()).collect();
    let steuerkonten = kt.steuerkonten();
    let mut rollen = steuerkonten.clone();
    rollen.extend([kt.ust_forderung.as_str(), kt.ust_verbindlichkeit.as_str()]);

    let (mut kz81, mut ust81, mut kz86, mut ust86, mut kz66) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
    let mut gebucht = false;
    let mut korrekturen = 0;
    // je Steuerkonto: Bewegung im Quartal mit (rest) und ohne (bewegung) Abschlussbuchungen
    let mut rest: Vec<Decimal> = vec![Decimal::ZERO; steuerkonten.len()];
    let mut bewegung: Vec<Decimal> = vec![Decimal::ZERO; steuerkonten.len()];
    let mut ohne_ust: Vec<String> = Vec::new();
    let mut fremde: Vec<String> = Vec::new();

    for b in l.buchungen().filter(|b| b.datum >= von && b.datum <= bis) {
        for (i, konto) in steuerkonten.iter().enumerate() {
            rest[i] += b.betrag(konto);
        }
        if b.meta.get("ustva_abschluss") == Some(&soll) {
            gebucht = true;
            if b.meta.contains_key("ustva_korrektur") {
                korrekturen += 1;
            }
            continue;
        }
        for (i, konto) in steuerkonten.iter().enumerate() {
            bewegung[i] += b.betrag(konto);
        }
        for p in &b.postings {
            let betrag = p.betrag.unwrap_or_default();
            if vorsteuer.iter().any(|v| konto_passt(&p.konto, v)) {
                kz66 += betrag;
            } else if konto_passt(&p.konto, &kt.ust_19) {
                ust81 -= betrag;
            } else if kt.ust_7.as_deref().is_some_and(|u| konto_passt(&p.konto, u)) {
                ust86 -= betrag;
            } else if p.konto.starts_with("Income:") {
                match l.konten.get(&p.konto).and_then(|(_, m)| m.get("ust")).map(|s| s.trim()) {
                    Some("19") => kz81 -= betrag,
                    Some("7") => kz86 -= betrag,
                    Some("0" | "frei") => {}
                    _ => {
                        if !ohne_ust.contains(&p.konto) {
                            ohne_ust.push(p.konto.clone());
                        }
                    }
                }
            } else if sieht_nach_steuer_aus(&p.konto)
                && !rollen.iter().any(|r| konto_passt(&p.konto, r))
                && !fremde.contains(&p.konto)
            {
                fremde.push(p.konto.clone());
            }
        }
    }

    let q = t!("UStVA {soll}", "VAT return (UStVA) {soll}");
    if !ohne_ust.is_empty() {
        return Err(t!(
            "{q}: Erlöskonten mit Umsätzen im Quartal ohne Metadatum `ust` an der open-Direktive: {} –              `ust: \"19\"`, `ust: \"7\"` oder `ust: \"0\"` (steuerfrei) ergänzen",
            "{q}: these income accounts have sales in the quarter but no `ust` entry at their open directive: {} – add `ust: \"19\"`, `ust: \"7\"` or `ust: \"0\"` (tax-free)",
            ohne_ust.join(", ")
        ));
    }
    if !fremde.is_empty() {
        return Err(t!(
            "{q}: Steuerkonten mit Buchungen im Quartal, die in belegbar.toml [konten] keiner Rolle zugeordnet sind              (vorsteuer_19, vorsteuer_7, ust_19, ust_7, ust_forderung, ust_verbindlichkeit): {}",
            "{q}: these VAT accounts have transactions in the quarter but no role in belegbar.toml [konten] (vorsteuer_19, vorsteuer_7, ust_19, ust_7, ust_forderung, ust_verbindlichkeit): {}",
            fremde.join(", ")
        ));
    }
    if !kz86.is_zero() && kt.ust_7.is_none() {
        return Err(t!(
            "{q}: Umsätze zu 7 % ({}), aber in belegbar.toml ist [konten] ust_7 nicht gesetzt",
            "{q}: there are sales at 7% VAT ({}), but [konten] ust_7 is not set in belegbar.toml",
            Euro(kz86)
        ));
    }
    let mut hinweise = Vec::new();
    for (satz, basis, steuer, konto) in [
        (19, kz81, ust81, kt.ust_19.as_str()),
        (7, kz86, ust86, kt.ust_7.as_deref().unwrap_or("")),
    ] {
        if !basis.is_zero() && steuer.is_zero() {
            return Err(t!(
                "{q}: Umsätze zu {satz} % ({} netto), aber keine Umsatzsteuer auf {konto} gebucht –                  Konto in [konten] prüfen",
                "{q}: there are sales at {satz}% VAT ({} net), but no VAT on {konto} – check the account in [konten]",
                Euro(basis)
            ));
        }
        if basis.is_zero() && !steuer.is_zero() {
            return Err(t!(
                "{q}: Umsatzsteuer {satz} % auf {konto} ({}), aber keine Erlöse auf Konten mit `ust: \"{satz}\"` –                  Erlöskonten mit dem Metadatum kennzeichnen",
                "{q}: there is {satz}% VAT on {konto} ({}), but no income on accounts with `ust: \"{satz}\"` – add this entry to your income accounts",
                Euro(steuer)
            ));
        }
        let erwartet = (basis * Decimal::new(satz, 2)).round_dp(2);
        if (erwartet - steuer).abs() > Decimal::new(10, 2) {
            hinweise.push(t!(
                "Umsatzsteuer {satz} % gebucht {}, aus der Bemessungsgrundlage {} errechnet {} – das Finanzamt                  rechnet mit der Bemessungsgrundlage",
                "the books have {} of {satz}% VAT, but net sales of {} give {} – the tax office (Finanzamt) calculates from the net sales",
                Euro(steuer),
                Euro(basis),
                Euro(erwartet)
            ));
        }
    }
    let kz83 = ust81 + ust86 - kz66;
    // Ausgleich: vor dem Abschluss die Quartalsbewegungen ohne Abschluss, danach der Rest
    let ausgleich: Vec<(String, Decimal)> =
        steuerkonten.iter().zip(if gebucht { &rest } else { &bewegung }).map(|(k, b)| (k.to_string(), *b)).collect();
    let nachtrag = if gebucht { -ausgleich.iter().map(|(_, b)| *b).sum::<Decimal>() } else { Decimal::ZERO };
    let frist = crate::fristen::ustva_frist(jahr, quartal, k.fristen.dauerfristverlaengerung);
    Ok(Ustva { frist, jahr, quartal, von, bis, kz81, ust81, kz86, ust86, kz66, kz83, gebucht, nachtrag, korrekturen, hinweise, ausgleich })
}

/// Abgeschlossene Quartale, deren Steuerkonten nach der Abschlussbuchung wieder einen Rest
/// haben (Kennung, Nachtrag) – für `pruefen`.
pub fn offene_nachtraege(l: &Ledger, k: &Konfig) -> Vec<(String, Decimal)> {
    let mut quartale: Vec<(i32, u32)> = l
        .buchungen()
        .filter_map(|b| b.meta.get("ustva_abschluss"))
        .filter_map(|s| {
            let (j, q) = s.split_once("-Q")?;
            Some((j.parse().ok()?, q.parse().ok()?))
        })
        .collect();
    quartale.sort();
    quartale.dedup();
    quartale
        .into_iter()
        .filter_map(|(j, q)| berechnen(l, k, j, q).ok())
        .filter(|u| u.gebucht && u.zu_buchen())
        .map(|u| (u.kennung(), u.nachtrag))
        .collect()
}

/// Relativer Pfad der Datei mit den Abschlussbuchungen eines Jahres.
pub fn datei_rel(jahr: i32) -> String {
    format!("journal/{jahr}/ustva.beancount")
}

/// Text der Abschluss- bzw. Korrekturbuchung (Payee `firma.finanzamt`): gleicht die Steuerkonten
/// aus (`Ustva::ausgleich`) gegen `konten.ust_forderung` (Erstattung) bzw.
/// `konten.ust_verbindlichkeit` (Zahllast).
pub fn abschlussbuchung(u: &Ustva, k: &Konfig) -> String {
    let eur = |b: Decimal| format!("{} EUR", geld_text(b));
    let summe: Decimal = u.ausgleich.iter().map(|(_, b)| *b).sum();
    let mut konten: Vec<&(String, Decimal)> = u.ausgleich.iter().filter(|(_, b)| !b.is_zero()).collect();
    if konten.is_empty() {
        konten.extend(u.ausgleich.first());
    }
    let ust = u.ausgleich.iter().any(|(konto, b)| !b.is_zero() && !konto_passt(konto, &k.konten.vorsteuer_19)
        && !k.konten.vorsteuer_7.as_deref().is_some_and(|v| konto_passt(konto, v)));
    let (gegen, text) = if summe < Decimal::ZERO {
        (&k.konten.ust_verbindlichkeit, "Umsatzsteuer-Vorauszahlung")
    } else if ust {
        (&k.konten.ust_forderung, "Vorsteuerüberhang als Erstattungsanspruch")
    } else {
        (&k.konten.ust_forderung, "Vorsteuer als Erstattungsanspruch")
    };
    let (text, korrektur) = if u.gebucht {
        ("Korrektur", format!("  ustva_korrektur: \"{}\"\n", u.korrekturen + 1))
    } else {
        (text, String::new())
    };
    let mut out = format!(
        "\n{} * {} \"UStVA Q{}/{} — {text}\"\n  ustva_abschluss: \"{}\"\n{korrektur}  {:<40} {:>14}\n",
        u.bis,
        quote(&k.firma.finanzamt),
        u.quartal,
        u.jahr,
        u.kennung(),
        gegen,
        eur(summe),
    );
    for (konto, b) in konten {
        out.push_str(&format!("  {:<40} {:>14}\n", konto, eur(-*b)));
    }
    out
}

/// Gegenkonto der Abschluss- bzw. Korrekturbuchung (muss eröffnet sein).
pub fn gegenkonto<'a>(u: &Ustva, k: &'a Konfig) -> &'a str {
    if u.ausgleich.iter().map(|(_, b)| *b).sum::<Decimal>() < Decimal::ZERO {
        &k.konten.ust_verbindlichkeit
    } else {
        &k.konten.ust_forderung
    }
}

/// Beancount-String in Anführungszeichen (`"` wird zu `'`).
pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "'"))
}

/// Hängt die Abschlussbuchung an `journal/<jahr>/ustva.beancount` an.
/// Prüft nicht, ob sie schon existiert.
pub fn buchen(root: &Path, u: &Ustva, k: &Konfig) -> std::io::Result<()> {
    let datei = root.join(datei_rel(u.jahr));
    if let Some(dir) = datei.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&datei)?;
    f.write_all(abschlussbuchung(u, k).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quartalsgrenzen() {
        let d = |m, t| NaiveDate::from_ymd_opt(2026, m, t).unwrap();
        assert_eq!(grenzen(2026, 1), Some((d(1, 1), d(3, 31))));
        assert_eq!(grenzen(2026, 2), Some((d(4, 1), d(6, 30))));
        assert_eq!(grenzen(2026, 4), Some((d(10, 1), d(12, 31))));
        assert_eq!(grenzen(2026, 5), None);
        assert_eq!(grenzen(2026, 0), None);
    }

    /// Lädt ein Journal aus `text` (mit Kontenplan) aus einem eigenen Temp-Verzeichnis.
    fn ledger(name: &str, text: &str) -> Ledger {
        let dir = std::env::temp_dir().join(format!("belegbar-ustva-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let datei = dir.join("main.beancount");
        std::fs::write(&datei, text).unwrap();
        let l = Ledger::load(&datei);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(l.fehler.is_empty(), "{:?}", l.fehler);
        l
    }

    const KONTEN: &str = r#"2020-01-01 open Assets:Bank
2020-01-01 open Assets:Vorsteuer:Satz19
2020-01-01 open Assets:Vorsteuer:Satz7
2020-01-01 open Assets:Forderungen:Umsatzsteuer
2020-01-01 open Liabilities:Umsatzsteuer:Satz19
2020-01-01 open Liabilities:Umsatzsteuer:Satz7
2020-01-01 open Liabilities:Verbindlichkeiten:Umsatzsteuer
2020-01-01 open Income:Erloese19
  ust: "19"
2020-01-01 open Income:Erloese7
  ust: "7"
2020-01-01 open Income:Zinsen
  ust: "frei"
2020-01-01 open Income:Sonstiges
2020-01-01 open Expenses:Software
"#;

    fn buchung(datum: &str, postings: &[(&str, &str)]) -> String {
        let mut s = format!("\n{datum} * \"X\" \"Y\"\n");
        for (k, b) in postings {
            s.push_str(&format!("  {k}  {b} EUR\n"));
        }
        s
    }

    fn konfig_7() -> Konfig {
        let mut k = Konfig::default();
        k.konten.ust_7 = Some("Liabilities:Umsatzsteuer:Satz7".into());
        k.konten.vorsteuer_7 = Some("Assets:Vorsteuer:Satz7".into());
        k
    }

    #[test]
    fn abschlussbuchung_mit_finanzamt_aus_konfig() {
        let mut k = Konfig::default();
        k.firma.finanzamt = "Finanzamt Musterstadt".into();
        let text = format!(
            "{KONTEN}{}",
            buchung("2026-11-05", &[("Expenses:Software", "43.79"), ("Assets:Vorsteuer:Satz19", "8.32"), ("Assets:Bank", "-52.11")])
        );
        let u = berechnen(&ledger("abschluss", &text), &k, 2026, 4).unwrap();
        assert_eq!((u.kz66, u.kz81, u.kz83, u.nachtrag), (Decimal::new(832, 2), Decimal::ZERO, Decimal::new(-832, 2), Decimal::ZERO));
        // unverändert gegenüber den bisherigen Abschlussbuchungen (nur Vorsteuer)
        assert_eq!(
            abschlussbuchung(&u, &k),
            format!(
                "\n2026-12-31 * \"Finanzamt Musterstadt\" \"UStVA Q4/2026 — Vorsteuer als Erstattungsanspruch\"\n  ustva_abschluss: \"2026-Q4\"\n  {:<40} {:>14}\n  {:<40} {:>14}\n",
                "Assets:Forderungen:Umsatzsteuer", "8.32 EUR", "Assets:Vorsteuer:Satz19", "-8.32 EUR"
            )
        );
    }

    #[test]
    fn ustva_mit_umsatzsteuer_und_zahllast() {
        let k = konfig_7();
        let mut text = KONTEN.to_string();
        text += &buchung("2026-04-10", &[("Income:Erloese19", "-1000.00"), ("Liabilities:Umsatzsteuer:Satz19", "-190.00"), ("Assets:Bank", "1190.00")]);
        text += &buchung("2026-05-10", &[("Income:Erloese7", "-100.00"), ("Liabilities:Umsatzsteuer:Satz7", "-7.00"), ("Assets:Bank", "107.00")]);
        text += &buchung("2026-05-11", &[("Income:Zinsen", "-1.00"), ("Assets:Bank", "1.00")]);
        text += &buchung("2026-06-01", &[("Expenses:Software", "200.00"), ("Assets:Vorsteuer:Satz19", "38.00"), ("Assets:Bank", "-238.00")]);
        text += &buchung("2026-06-02", &[("Expenses:Software", "100.00"), ("Assets:Vorsteuer:Satz7", "7.00"), ("Assets:Bank", "-107.00")]);
        // anderes Quartal zählt nicht
        text += &buchung("2026-07-01", &[("Income:Erloese19", "-50.00"), ("Liabilities:Umsatzsteuer:Satz19", "-9.50"), ("Assets:Bank", "59.50")]);
        let u = berechnen(&ledger("zahllast", &text), &k, 2026, 2).unwrap();
        let d = |c| Decimal::new(c, 2);
        assert_eq!((u.kz81, u.ust81, u.kz86, u.ust86, u.kz66, u.kz83), (d(100000), d(19000), d(10000), d(700), d(4500), d(15200)));
        assert!(u.hinweise.is_empty(), "{:?}", u.hinweise);
        let a = abschlussbuchung(&u, &k);
        assert!(a.contains("— Umsatzsteuer-Vorauszahlung"), "{a}");
        assert!(a.contains(&format!("  {:<40} {:>14}\n", "Liabilities:Verbindlichkeiten:Umsatzsteuer", "-152.00 EUR")), "{a}");
        assert!(a.contains(&format!("  {:<40} {:>14}\n", "Liabilities:Umsatzsteuer:Satz19", "190.00 EUR")), "{a}");
        assert!(a.contains(&format!("  {:<40} {:>14}\n", "Assets:Vorsteuer:Satz7", "-7.00 EUR")), "{a}");
        assert_eq!(gegenkonto(&u, &k), "Liabilities:Verbindlichkeiten:Umsatzsteuer");
        // nach der Abschlussbuchung: alle Steuerkonten des Quartals ausgeglichen
        let l = ledger("zahllast2", &(text + &a));
        let u2 = berechnen(&l, &k, 2026, 2).unwrap();
        assert!(u2.gebucht && !u2.zu_buchen());
        assert_eq!(u2.kz83, u.kz83);
        for konto in k.konten.steuerkonten() {
            assert_eq!(l.summe(konto, u.von, u.bis), Decimal::ZERO, "{konto}");
        }
        assert!(offene_nachtraege(&l, &k).is_empty());
    }

    #[test]
    fn ustva_verweigert_statt_falscher_zahlen() {
        let k = Konfig::default();
        let fall = |name: &str, postings: &[(&str, &str)], k: &Konfig| {
            berechnen(&ledger(name, &format!("{KONTEN}{}", buchung("2026-02-01", postings))), k, 2026, 1).unwrap_err()
        };
        let e = fall("ohne-ust", &[("Income:Sonstiges", "-10.00"), ("Assets:Bank", "10.00")], &k);
        assert!(e.contains("Income:Sonstiges") && e.contains("`ust`"), "{e}");
        let e = fall("sieben", &[("Income:Erloese7", "-100.00"), ("Liabilities:Umsatzsteuer:Satz7", "-7.00"), ("Assets:Bank", "107.00")], &k);
        assert!(e.contains("ust_7") || e.contains("Liabilities:Umsatzsteuer:Satz7"), "{e}");
        let e = fall("ohne-steuer", &[("Income:Erloese19", "-100.00"), ("Assets:Bank", "100.00")], &k);
        assert!(e.contains("keine Umsatzsteuer"), "{e}");
        let e = fall("ohne-erloes", &[("Liabilities:Umsatzsteuer:Satz19", "-19.00"), ("Assets:Bank", "19.00")], &k);
        assert!(e.contains("keine Erlöse"), "{e}");
        // Vorsteuer 7 % gebucht, aber nicht konfiguriert
        let e = fall("vst7", &[("Expenses:Software", "100.00"), ("Assets:Vorsteuer:Satz7", "7.00"), ("Assets:Bank", "-107.00")], &k);
        assert!(e.contains("Assets:Vorsteuer:Satz7") && e.contains("keiner Rolle"), "{e}");
    }

    #[test]
    fn nachtrag_nach_abschluss_wird_korrigiert() {
        let k = Konfig::default();
        let mut text = KONTEN.to_string();
        text += &buchung("2026-02-01", &[("Expenses:Software", "10.00"), ("Assets:Vorsteuer:Satz19", "1.90"), ("Assets:Bank", "-11.90")]);
        let u = berechnen(&ledger("nachtrag1", &text), &k, 2026, 1).unwrap();
        text += &abschlussbuchung(&u, &k);
        // nach dem Abschluss: weitere Rechnung des Quartals
        text += &buchung("2026-03-15", &[("Expenses:Software", "20.00"), ("Assets:Vorsteuer:Satz19", "3.80"), ("Assets:Bank", "-23.80")]);
        let l = ledger("nachtrag2", &text);
        let u = berechnen(&l, &k, 2026, 1).unwrap();
        assert!(u.gebucht && u.zu_buchen());
        assert_eq!((u.kz66, u.nachtrag), (Decimal::new(570, 2), Decimal::new(-380, 2)));
        assert_eq!(offene_nachtraege(&l, &k), [("2026-Q1".to_string(), Decimal::new(-380, 2))]);
        let korrektur = abschlussbuchung(&u, &k);
        assert!(korrektur.contains("\"UStVA Q1/2026 — Korrektur\"\n  ustva_abschluss: \"2026-Q1\"\n  ustva_korrektur: \"1\"\n"), "{korrektur}");
        assert!(korrektur.contains(&format!("  {:<40} {:>14}\n", "Assets:Forderungen:Umsatzsteuer", "3.80 EUR")), "{korrektur}");
        let l = ledger("nachtrag3", &(text + &korrektur));
        let u = berechnen(&l, &k, 2026, 1).unwrap();
        assert!(!u.zu_buchen() && u.nachtrag.is_zero() && u.korrekturen == 1);
        assert!(offene_nachtraege(&l, &k).is_empty());
    }
}
