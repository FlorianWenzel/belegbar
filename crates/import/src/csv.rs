//! CSV-Umsatzlisten. Jede Bank schreibt andere Spalten, deshalb ordnet der Nutzer sie einmal zu; die Zuordnung
//! ([`CsvFormat`]) steht als `[[import.csv]]` in `belegbar.toml`, und die nächste Datei wird an ihrer Kopfzeile erkannt.
//!
//! [`vorschlagen`] rät Trennzeichen, Kopfzeile, Spalten, Datums- und Zahlenformat – nur als Vorschlag für den Nutzer.
//! [`auswerten`] liest streng nach einer Zuordnung: Was nicht genau passt, ist ein Fehler mit Zeilennummer.

use crate::bankdatei::{self, Format, Kontoauszug, Salden, Saldoquelle, Umsatz, cent, konto_normal, sauber};
use crate::fyrst::Bewegung;
use anyhow::{Context, Result, anyhow, bail};
use belegbar_core::konfig::{CsvFormat, Datumsformat, Dezimal, Zeichensatz};
use belegbar_core::{Text, t};
use chrono::NaiveDate;
use regex::Regex;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::LazyLock;

/// So weit oben darf die Kopfzeile stehen (davor: Kontoangaben der Bank)
const KOPF_BIS: usize = 40;
const TRENNER: [&str; 4] = [";", ",", "\t", "|"];

/// Eine Zeile der Tabelle mit ihrer Zeilennummer in der Datei (ab 1)
#[derive(Debug, Clone)]
struct Zeile {
    nr: usize,
    zellen: Vec<String>,
}

impl Zeile {
    fn leer(&self) -> bool {
        self.zellen.iter().all(|z| z.trim().is_empty())
    }
    fn zelle(&self, i: usize) -> &str {
        self.zellen.get(i).map_or("", |z| z.trim())
    }
}

/// Zerlegt CSV nach RFC 4180: Felder in Anführungszeichen dürfen Trennzeichen und Zeilenumbrüche enthalten.
fn tabelle(text: &str, trenner: &str) -> Result<Vec<Zeile>> {
    let trenner = trenner.chars().next().unwrap_or(';');
    let (mut v, mut zellen, mut feld) = (Vec::new(), Vec::new(), String::new());
    let (mut nr, mut beginn, mut in_anfuehrung, mut war_anfuehrung) = (1, 1, false, false);
    let mut z = text.chars().peekable();
    while let Some(c) = z.next() {
        if in_anfuehrung {
            match c {
                '"' if z.peek() == Some(&'"') => {
                    z.next();
                    feld.push('"');
                }
                '"' => in_anfuehrung = false,
                c => {
                    nr += usize::from(c == '\n');
                    feld.push(c);
                }
            }
            continue;
        }
        match c {
            '"' if feld.trim().is_empty() && !war_anfuehrung => {
                feld.clear();
                (in_anfuehrung, war_anfuehrung) = (true, true);
            }
            '\r' if z.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                zellen.push(std::mem::take(&mut feld));
                v.push(Zeile { nr: beginn, zellen: std::mem::take(&mut zellen) });
                nr += 1;
                (beginn, war_anfuehrung) = (nr, false);
            }
            c if c == trenner => {
                zellen.push(std::mem::take(&mut feld));
                war_anfuehrung = false;
            }
            c => feld.push(c),
        }
    }
    if in_anfuehrung {
        bail!(t!("Zeile {beginn}: Anführungszeichen nicht geschlossen", "line {beginn}: quotation mark is not closed"));
    }
    if !feld.is_empty() || !zellen.is_empty() {
        zellen.push(feld);
        v.push(Zeile { nr: beginn, zellen });
    }
    Ok(v)
}

/// Eindeutige Spaltennamen: `Währung`, `Währung (2)`, ohne Namen `Spalte 5`
fn spaltennamen(z: &Zeile) -> Vec<String> {
    let mut zahl: HashMap<String, usize> = HashMap::new();
    z.zellen
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let n = sauber(n);
            let n = if n.is_empty() { format!("Spalte {}", i + 1) } else { n };
            let k = zahl.entry(n.clone()).or_insert(0);
            *k += 1;
            if *k == 1 { n } else { format!("{n} ({k})") }
        })
        .collect()
}

// ---------------------------------------------------------------- Werte

static KOMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d{1,3}(?:\.\d{3})+|\d+)(?:,\d{1,2})?$").unwrap());
static PUNKT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d{1,2})?$").unwrap());

/// Betrag mit Vorzeichen (vorn oder hinten); `€`/`EUR` ist erlaubt, andere Währungen nicht.
fn zahl(s: &str, d: Dezimal) -> Result<Decimal> {
    let falsch = || anyhow!(t!("„{s}\" ist kein Betrag in diesem Zahlenformat", "“{s}” is not an amount in this number format"));
    let mut z: String = s.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
    for w in ["EUR", "€"] {
        if let Some(r) = z.strip_suffix(w).or_else(|| z.strip_prefix(w)) {
            z = r.to_string();
            break;
        }
    }
    let (minus, z) = match (z.strip_prefix(['-', '+']), z.strip_suffix(['-', '+'])) {
        (Some(r), None) => (z.starts_with('-'), r),
        (None, Some(r)) => (z.ends_with('-'), r),
        (None, None) => (false, z.as_str()),
        _ => return Err(falsch()),
    };
    let (muster, tausend, komma) = if d == Dezimal::Komma { (&*KOMMA, '.', ',') } else { (&*PUNKT, ',', '.') };
    if !muster.is_match(z) {
        return Err(falsch());
    }
    let b = cent(Decimal::from_str(&z.replace(tausend, "").replace(komma, ".")).map_err(|_| falsch())?, s)?;
    Ok(if minus { -b } else { b })
}

fn datum(s: &str, f: Datumsformat) -> Option<NaiveDate> {
    // Uhrzeit dahinter ist erlaubt
    let s = s.split([' ', 'T']).next().unwrap_or("");
    let teile = |trenner: char, jahr: usize| -> Option<[u32; 3]> {
        let t: Vec<&str> = s.split(trenner).collect();
        let ok = t.len() == 3
            && t.iter().enumerate().all(|(i, x)| {
                x.bytes().all(|b| b.is_ascii_digit()) && if i == jahr { x.len() == 4 || (x.len() == 2 && trenner == '.') } else { (1..=2).contains(&x.len()) }
            });
        ok.then(|| [t[0].parse().unwrap_or(0), t[1].parse().unwrap_or(0), t[2].parse().unwrap_or(0)])
    };
    let (j, m, t) = match f {
        Datumsformat::Punkt => teile('.', 2).map(|[t, m, j]| (if j < 100 { j + 2000 } else { j }, m, t))?,
        Datumsformat::Iso => teile('-', 0).map(|[j, m, t]| (j, m, t))?,
        Datumsformat::TagMonat => teile('/', 2).map(|[t, m, j]| (j, m, t))?,
        Datumsformat::MonatTag => teile('/', 2).map(|[m, t, j]| (j, m, t))?,
        Datumsformat::Kompakt => return (s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit())).then(|| NaiveDate::parse_from_str(s, "%Y%m%d").ok()).flatten(),
    };
    NaiveDate::from_ymd_opt(j as i32, m, t).filter(|d| d.format("%Y").to_string() >= "1990".to_string())
}

fn soll_haben(s: &str) -> Option<bool> {
    match s.to_lowercase().as_str() {
        "s" | "soll" | "d" | "debit" | "dbit" | "belastung" => Some(false),
        "h" | "haben" | "c" | "credit" | "crdt" | "gutschrift" => Some(true),
        _ => None,
    }
}

#[derive(PartialEq)]
enum Status {
    Gebucht,
    Vorgemerkt,
}

fn status(s: &str) -> Option<Status> {
    let s = s.to_lowercase();
    let s = s.strip_prefix("umsatz ").unwrap_or(&s);
    match s {
        "gebucht" | "booked" | "book" | "abgeschlossen" | "completed" => Some(Status::Gebucht),
        "vorgemerkt" | "pending" | "pdng" | "offen" | "nicht gebucht" | "ausstehend" => Some(Status::Vorgemerkt),
        _ => None,
    }
}

// ---------------------------------------------------------------- Vorschlag

/// Wie die Datei zu lesen ist; fehlende Angaben rät [`vorschlagen`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Leseart {
    pub trennzeichen: Option<String>,
    pub zeichensatz: Option<Zeichensatz>,
    /// Zeilennummer der Kopfzeile (ab 1)
    pub kopfzeile: Option<usize>,
}

/// Geratene Zuordnung, die der Nutzer prüft
#[derive(Debug, Clone, Serialize)]
pub struct Vorschlag {
    pub format: CsvFormat,
    pub kopfzeile: usize,
    pub spalten: Vec<String>,
    /// Zeilen über der Kopfzeile
    pub vorspann: Vec<String>,
    /// die ersten Zeilen der Tabelle
    pub beispiel: Vec<Vec<String>>,
    /// Tag und Monat lassen sich nicht unterscheiden
    pub datum_mehrdeutig: bool,
}

fn schluessel(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

const DATUM: &[&str] = &["buchungstag", "buchungsdatum", "bookingdate", "buchung", "datum", "date", "tag"];
const VALUTA: &[&str] = &["valutadatum", "valuta", "wertstellung", "wertstellungsdatum", "wertstellungstag", "wert", "valuedate"];
const BETRAG: &[&str] = &["betrag", "betrageur", "betragineur", "umsatz", "umsatzineur", "umsatzeur", "amount", "amounteur", "amountineur"];
const SOLL: &[&str] = &["soll", "solleur", "belastung", "belastungen", "ausgang", "ausgaben", "debit", "lastschrift"];
const HABEN: &[&str] = &["haben", "habeneur", "gutschrift", "gutschriften", "eingang", "einnahmen", "credit"];
const SOLL_HABEN: &[&str] = &["sollhaben", "sh", "sollhabenkennzeichen", "kennzeichen", "vorzeichen", "debitcredit"];
const SALDO: &[&str] = &["saldonachbuchung", "saldo", "saldoeur", "saldoineur", "kontostand", "kontostandnachbuchung", "balance"];
const GEGEN: &[&str] = &[
    "namezahlungsbeteiligter",
    "beguenstigterzahlungspflichtiger",
    "begünstigterzahlungspflichtiger",
    "auftraggeberempfänger",
    "auftraggeberbegünstigter",
    "begünstigterauftraggeber",
    "empfängerauftraggeber",
    "zahlungsbeteiligter",
    "gegenpartei",
    "counterparty",
    "partnername",
    "name",
    "empfängerzahlungspflichtiger",
    "payee",
];
const ZAHLER: &[&str] = &["zahlungspflichtiger", "auftraggeber", "zahler", "payer"];
const EMPFAENGER: &[&str] = &["zahlungsempfängerin", "zahlungsempfänger", "empfänger", "begünstigter"];
const ZWECK: &[&str] = &["verwendungszweck", "vwz", "zweck", "paymentreference", "reference", "beschreibung", "description", "purpose"];
const VORGANG: &[&str] = &["buchungstext", "umsatztyp", "umsatzart", "vorgang", "transaktionstyp", "type", "art"];
const REFERENZ: &[&str] = &["kundenreferenzendtoend", "endezuendereferenz", "endtoendid", "endtoendreference", "kundenreferenz"];
const WAEHRUNG: &[&str] = &["währung", "waehrung", "currency"];
const STATUS: &[&str] = &["status", "info", "umsatzstatus", "state"];
const KONTO: &[&str] = &["auftragskonto", "ibanauftragskonto", "eigenesiban", "eigenekontonummer"];

fn finden(spalten: &[String], namen: &[&str]) -> Option<usize> {
    let k: Vec<String> = spalten.iter().map(|s| schluessel(s)).collect();
    namen.iter().find_map(|n| k.iter().position(|s| s == n))
}

/// Punkte einer Zeile als Kopfzeile: bekannte Spaltennamen
fn kopf_punkte(z: &Zeile) -> usize {
    let s = spaltennamen(z);
    let alle = [DATUM, VALUTA, BETRAG, SOLL, HABEN, SALDO, GEGEN, ZAHLER, EMPFAENGER, ZWECK, VORGANG, WAEHRUNG, STATUS, KONTO, REFERENZ];
    let n = alle.iter().filter(|l| finden(&s, l).is_some()).count();
    if finden(&s, DATUM).is_some() && (finden(&s, BETRAG).is_some() || finden(&s, SOLL).is_some()) { n + 10 } else { n }
}

/// Datenzeilen unter der Kopfzeile (Zeilennummer `kopf`)
fn daten(t: &[Zeile], kopf: usize) -> Vec<Zeile> {
    t.iter().filter(|z| z.nr > kopf && !z.leer()).cloned().collect()
}

pub fn vorschlagen(inhalt: &[u8], l: &Leseart) -> Result<Vorschlag> {
    let (text, z) = match l.zeichensatz {
        Some(z) => (bankdatei::dekodieren_als(inhalt, z)?, z),
        None => bankdatei::dekodieren(inhalt)?,
    };
    let trenner: Vec<&str> = match &l.trennzeichen {
        Some(t) => vec![TRENNER.into_iter().find(|x| x == t).ok_or_else(|| anyhow!(t!("Trennzeichen muss ; , | oder Tabulator sein", "the separator must be ; , | or a tab")))?],
        None => TRENNER.to_vec(),
    };
    // beste Kopfzeile über alle Trennzeichen; ohne bekannte Namen die erste, unter der gleich viele Spalten folgen
    let mut bestes: Option<(usize, &str, Vec<Zeile>, usize)> = None;
    for tr in trenner {
        let Ok(tab) = tabelle(&text, tr) else { continue };
        for (i, zeile) in tab.iter().enumerate().take(if l.kopfzeile.is_some() { usize::MAX } else { KOPF_BIS }) {
            if l.kopfzeile.is_some_and(|k| k != zeile.nr) || zeile.zellen.iter().filter(|z| !z.trim().is_empty()).count() < 2 {
                continue;
            }
            let passt = tab[i + 1..].iter().find(|z| !z.leer()).is_some_and(|n| n.zellen.len() == zeile.zellen.len());
            let hat_datum = zeile.zellen.iter().any(|z| FORMATE.iter().any(|f| datum(z.trim(), *f).is_some()));
            let p = if hat_datum { 0 } else { kopf_punkte(zeile) * 100 + usize::from(passt) * 50 + zeile.zellen.len().min(40) };
            let p = if l.kopfzeile.is_some() { p.max(1) } else { p }; // vom Nutzer gewählt
            // ohne Datenzeilen nur, wenn die Spalten eindeutig nach Umsätzen klingen
            let leer = p >= 1000 && tab[i + 1..].iter().all(Zeile::leer);
            if (passt || leer || l.kopfzeile.is_some()) && bestes.as_ref().is_none_or(|b| p > b.0) {
                bestes = Some((p, tr, tab.clone(), zeile.nr));
            }
        }
    }
    let Some((_, tr, tab, kopf)) = bestes.filter(|b| b.0 > 0) else {
        bail!(t!(
            "die Datei ist weder CAMT.053 noch MT940 noch eine CSV-Tabelle mit Kopfzeile",
            "the file is neither CAMT.053 nor MT940 nor a CSV table with a header row"
        ));
    };
    let kopfzeile = tab.iter().find(|z| z.nr == kopf).expect("gerade gefunden");
    let spalten = spaltennamen(kopfzeile);
    let zeilen = daten(&tab, kopf);
    let werte = |i: usize| zeilen.iter().map(move |z| z.zelle(i)).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    let name = |i: Option<usize>| i.map(|i| spalten[i].clone());

    // Datum: Format, das zu allen Werten passt (Fußzeilen ohne Ziffern ausgenommen)
    let i_datum = finden(&spalten, DATUM);
    let mut passend: Vec<Datumsformat> = Vec::new();
    if let Some(i) = i_datum {
        let w: Vec<&str> = werte(i).into_iter().filter(|w| w.contains(|c: char| c.is_ascii_digit())).collect();
        passend = FORMATE.into_iter().filter(|f| !w.is_empty() && w.iter().all(|w| datum(w, *f).is_some())).collect();
    }
    let datum_mehrdeutig = passend.len() > 1;

    let i_betrag = finden(&spalten, BETRAG);
    let (i_soll, i_haben) = (finden(&spalten, SOLL), finden(&spalten, HABEN));
    let zweispaltig = i_betrag.is_none() && i_soll.is_some() && i_haben.is_some();
    let geld: Vec<usize> = if zweispaltig { vec![i_soll, i_haben] } else { vec![i_betrag] }.into_iter().flatten().collect();
    let i_saldo = finden(&spalten, SALDO).filter(|i| !werte(*i).is_empty());
    let passt = |d: Dezimal| geld.iter().chain(&i_saldo).all(|i| werte(*i).iter().all(|w| zahl(w, d).is_ok()));
    let dezimal = if !passt(Dezimal::Komma) && passt(Dezimal::Punkt) { Dezimal::Punkt } else { Dezimal::Komma };
    let i_sh = finden(&spalten, SOLL_HABEN).or_else(|| (0..spalten.len()).find(|i| { let w = werte(*i); !w.is_empty() && w.iter().all(|w| matches!(*w, "S" | "H")) }));
    let i_gegen = finden(&spalten, GEGEN);
    let i_status = finden(&spalten, STATUS).filter(|i| { let w = werte(*i); !w.is_empty() && w.iter().all(|w| status(w).is_some()) });
    let i_zahler = finden(&spalten, ZAHLER).or_else(|| spalten.iter().position(|s| schluessel(s).starts_with("zahlungspflichtiger")));
    let i_empf = finden(&spalten, EMPFAENGER).or_else(|| spalten.iter().position(|s| schluessel(s).starts_with("zahlungsempfänger")));
    let (i_gegen, i_zahler, i_empf) = match (i_gegen, i_zahler, i_empf) {
        (Some(g), ..) => (Some(g), None, None),
        (None, Some(z), Some(e)) => (None, Some(z), Some(e)),
        (None, z, e) => (z.or(e), None, None),
    };
    let iban = bankdatei::ibans(&tab.iter().filter(|z| z.nr < kopf).map(|z| z.zellen.join(" ; ")).collect::<Vec<_>>().join("\n"));
    let format = CsvFormat {
        name: match iban.as_slice() {
            [i] => format!("Konto …{}", &i[i.len() - 4..]),
            _ => "Meine Bank".into(),
        },
        kopf: kopfzeile.zellen.iter().map(|z| sauber(z)).collect(),
        trennzeichen: tr.into(),
        zeichensatz: z,
        datumsformat: passend.first().copied().unwrap_or_default(),
        dezimal,
        datum: name(i_datum).unwrap_or_default(),
        valuta: name(finden(&spalten, VALUTA)),
        betrag: name(i_betrag),
        soll: name(i_soll.filter(|_| zweispaltig)),
        haben: name(i_haben.filter(|_| zweispaltig)),
        soll_haben: name(i_sh.filter(|_| i_betrag.is_some())),
        saldo: name(i_saldo),
        gegenpartei: name(i_gegen),
        zahler: name(i_zahler),
        empfaenger: name(i_empf),
        zweck: name(finden(&spalten, ZWECK)).into_iter().collect(),
        vorgang: name(finden(&spalten, VORGANG)),
        referenz: name(finden(&spalten, REFERENZ)),
        waehrung: name(finden(&spalten, WAEHRUNG)),
        status: name(i_status),
        konto: name(finden(&spalten, KONTO)),
    };
    Ok(Vorschlag {
        format,
        kopfzeile: kopf,
        vorspann: tab.iter().filter(|z| z.nr < kopf && !z.leer()).map(|z| sauber(&z.zellen.join("  "))).collect(),
        beispiel: zeilen.iter().take(5).map(|z| (0..spalten.len()).map(|i| z.zelle(i).to_string()).collect()).collect(),
        spalten,
        datum_mehrdeutig,
    })
}

const FORMATE: [Datumsformat; 5] = [Datumsformat::Punkt, Datumsformat::Iso, Datumsformat::TagMonat, Datumsformat::MonatTag, Datumsformat::Kompakt];

// ---------------------------------------------------------------- Lesen

fn kopf_suchen(tab: &[Zeile], f: &CsvFormat) -> Option<usize> {
    tab.iter().take(KOPF_BIS).find(|z| z.zellen.len() == f.kopf.len() && z.zellen.iter().zip(&f.kopf).all(|(a, b)| sauber(a) == sauber(b))).map(|z| z.nr)
}

/// Die gespeicherte Zuordnung, deren Kopfzeile in der Datei steht
pub fn bekannt<'a>(inhalt: &[u8], formate: &'a [CsvFormat]) -> Option<&'a CsvFormat> {
    let (text, _) = bankdatei::dekodieren(inhalt).ok()?;
    formate.iter().find(|f| tabelle(&text, &f.trennzeichen).is_ok_and(|t| kopf_suchen(&t, f).is_some()))
}

/// Wie [`vorschlagen`], aber mit der Zuordnung `f` statt einer geratenen
pub fn beschreiben(inhalt: &[u8], f: &CsvFormat) -> Result<Vorschlag> {
    let tab = tabelle(&bankdatei::dekodieren_als(inhalt, f.zeichensatz)?, &f.trennzeichen)?;
    let l = Leseart { trennzeichen: Some(f.trennzeichen.clone()), zeichensatz: Some(f.zeichensatz), kopfzeile: kopf_suchen(&tab, f) };
    Ok(Vorschlag { format: f.clone(), datum_mehrdeutig: false, ..vorschlagen(inhalt, &l)? })
}

/// Liest die Datei nach der Zuordnung `f`. Die Salden fehlen, wenn es keine Saldospalte gibt.
pub fn auswerten(inhalt: &[u8], f: &CsvFormat) -> Result<Kontoauszug> {
    f.pruefen().map_err(|e| anyhow!(e))?;
    let text = bankdatei::dekodieren_als(inhalt, f.zeichensatz)?;
    let tab = tabelle(&text, &f.trennzeichen)?;
    let kopf = kopf_suchen(&tab, f).ok_or_else(|| anyhow!(t!("die Kopfzeile passt nicht zur Zuordnung „{}\"", "the header row doesn’t match the mapping “{}”", f.name)))?;
    let spalten = spaltennamen(tab.iter().find(|z| z.nr == kopf).expect("gerade gefunden"));
    let nummer = |n: &str| spalten.iter().position(|s| s == n).ok_or_else(|| anyhow!(t!("die Spalte „{n}\" gibt es nicht", "there is no column “{n}”")));
    let wahl = |n: &Option<String>| n.as_deref().map(nummer).transpose();
    let i_datum = nummer(&f.datum)?;
    let (valuta, betrag, soll, haben, sh, saldo) =
        (wahl(&f.valuta)?, wahl(&f.betrag)?, wahl(&f.soll)?, wahl(&f.haben)?, wahl(&f.soll_haben)?, wahl(&f.saldo)?);
    let (gegen, zahler, empfaenger) = (wahl(&f.gegenpartei)?, wahl(&f.zahler)?, wahl(&f.empfaenger)?);
    let (vorgang, referenz, waehrung, i_status, konto) = (wahl(&f.vorgang)?, wahl(&f.referenz)?, wahl(&f.waehrung)?, wahl(&f.status)?, wahl(&f.konto)?);
    let zweck = f.zweck.iter().map(|z| nummer(z)).collect::<Result<Vec<_>>>()?;
    let mut hinweise = Vec::new();

    // andere Währung schon in der Überschrift, z. B. „Betrag (USD)"
    for i in [betrag, soll, haben, saldo].into_iter().flatten() {
        static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(USD|CHF|GBP|JPY|SEK|NOK|DKK|PLN|CZK|HUF|CAD|AUD)\b|[$£]").unwrap());
        if let Some(m) = CODE.find(&spalten[i]) {
            bankdatei::nur_euro(m.as_str())?;
        }
    }

    let mut zeilen = daten(&tab, kopf);
    // Summen- und Saldenzeilen am Ende: statt eines Datums steht dort Text
    let ohne_datum = |z: &Zeile| !z.zelle(i_datum).contains(|c: char| c.is_ascii_digit());
    let ende = zeilen.iter().rposition(|z| !ohne_datum(z)).map_or(0, |i| i + 1);
    for z in zeilen.drain(ende..) {
        let inhalt = sauber(&z.zellen.join(" "));
        hinweise.push(t!("Zeile {} am Ende wurde nicht als Umsatz gelesen: {inhalt}", "Line {} at the end was not read as a transaction: {inhalt}", z.nr));
    }
    if zeilen.is_empty() {
        bail!(t!("die Datei enthält keine Umsätze", "the file contains no transactions"));
    }

    struct Gelesen {
        u: Umsatz,
        saldo: Option<Decimal>,
    }
    let mut gelesen: Vec<Gelesen> = Vec::new();
    let (mut vorgemerkt, mut soll_minus, mut soll_plus, mut konten) = (0, false, false, Vec::<String>::new());
    for z in &zeilen {
        let mut lesen = || -> Result<()> {
            if z.zellen.len() > spalten.len() && z.zellen[spalten.len()..].iter().any(|c| !c.trim().is_empty()) {
                bail!(t!("mehr Felder als die Kopfzeile", "more fields than the header row"));
            }
            let noetig = [Some(i_datum), betrag, soll, haben, saldo].into_iter().flatten().max().unwrap_or(0);
            if z.zellen.len() <= noetig {
                bail!(t!("zu wenige Felder", "too few fields"));
            }
            if let Some(i) = i_status {
                match status(z.zelle(i)) {
                    Some(Status::Gebucht) => {}
                    Some(Status::Vorgemerkt) => {
                        vorgemerkt += 1;
                        return Ok(());
                    }
                    None => bail!(t!("unbekannter Buchungsstatus: {}", "unknown booking status: {}", z.zelle(i))),
                }
            } else if z.zellen.iter().any(|c| status(c.trim()) == Some(Status::Vorgemerkt)) {
                bail!(t!(
                    "ein Umsatz ist nur vorgemerkt – bitte die Spalte mit dem Status zuordnen",
                    "a transaction is only pending – please choose the column with the status"
                ));
            }
            if let Some(i) = waehrung {
                bankdatei::nur_euro(z.zelle(i))?;
            }
            if let Some(i) = konto {
                let k = z.zelle(i);
                let k = konto_normal(k).unwrap_or_else(|| sauber(k));
                if !k.is_empty() && !konten.contains(&k) {
                    konten.push(k);
                }
            }
            let tag = |i: usize| {
                let w = z.zelle(i);
                datum(w, f.datumsformat).ok_or_else(|| anyhow!(t!("„{w}\" ist kein Datum in diesem Format", "“{w}” is not a date in this format")))
            };
            let datum_ = tag(i_datum)?;
            let valuta = valuta.filter(|i| !z.zelle(*i).is_empty()).map(tag).transpose()?.unwrap_or(datum_);
            let wert = match (betrag, soll, haben) {
                (Some(i), ..) => {
                    let b = zahl(z.zelle(i), f.dezimal)?;
                    match sh.map(|s| z.zelle(s)) {
                        None => b,
                        Some(k) => {
                            let gut = soll_haben(k).ok_or_else(|| anyhow!(t!("„{k}\" ist weder Soll noch Haben", "“{k}” is neither debit nor credit")))?;
                            if b.is_sign_negative() && !b.is_zero() && gut {
                                bail!(t!("negativer Betrag mit Kennzeichen Haben", "negative amount marked as credit"));
                            }
                            if gut { b } else { -b.abs() }
                        }
                    }
                }
                (None, Some(s), Some(h)) => {
                    let w = |i: usize| if z.zelle(i).is_empty() { Ok(Decimal::ZERO) } else { zahl(z.zelle(i), f.dezimal) };
                    let (s, h) = (w(s)?, w(h)?);
                    if (z.zelle(soll.unwrap_or(0)).is_empty() && z.zelle(haben.unwrap_or(0)).is_empty()) || (!s.is_zero() && !h.is_zero()) {
                        bail!(t!("genau eines von Soll und Haben muss ausgefüllt sein", "exactly one of debit and credit must be filled in"));
                    }
                    soll_minus |= s < Decimal::ZERO;
                    soll_plus |= s > Decimal::ZERO;
                    if (soll_minus && soll_plus) || h < Decimal::ZERO {
                        bail!(t!("die Vorzeichen in Soll und Haben sind nicht eindeutig", "the signs in debit and credit are ambiguous"));
                    }
                    h - s.abs()
                }
                _ => unreachable!("von CsvFormat::pruefen geprüft"),
            };
            let saldo = saldo
                .map(|i| {
                    let w = z.zelle(i);
                    if w.is_empty() {
                        bail!(t!("der Saldo fehlt", "the balance is missing"));
                    }
                    zahl(w, f.dezimal)
                })
                .transpose()?;
            let name = gegen.or(if wert >= Decimal::ZERO { zahler } else { empfaenger }).map(|i| sauber(z.zelle(i))).unwrap_or_default();
            let text = zweck.iter().map(|i| sauber(z.zelle(*i))).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
            let s = if text.contains("SVWZ+") { crate::mt940::sepa(&[text]) } else { crate::mt940::Sepa { zweck: text, referenz: None } };
            let vorgang = vorgang.map(|i| sauber(z.zelle(i))).unwrap_or_default();
            let mut teile: Vec<String> = [name, s.zweck].into_iter().filter(|t| !t.is_empty()).collect();
            if teile.is_empty() && !vorgang.is_empty() {
                teile.push(vorgang.clone());
            }
            let referenz = referenz.map(|i| sauber(z.zelle(i))).filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case("NOTPROVIDED")).or(s.referenz);
            gelesen.push(Gelesen { u: Umsatz { b: Bewegung { datum: datum_, valuta, betrag: wert, vorgang, zeilen: teile }, referenz, einzel: vec![] }, saldo });
            Ok(())
        };
        lesen().with_context(|| t!("Zeile {}", "line {}", z.nr))?;
    }
    if vorgemerkt > 0 {
        hinweise.push(bankdatei::vorgemerkt_hinweis(vorgemerkt));
    }
    if gelesen.is_empty() {
        bail!(t!("die Datei enthält keine gebuchten Umsätze", "the file contains no booked transactions"));
    }

    // Reihenfolge: meist neueste zuerst. Mit Saldospalte entscheidet, welche Richtung aufgeht.
    let steigend = gelesen.windows(2).all(|w| w[0].u.b.datum <= w[1].u.b.datum);
    let fallend = gelesen.windows(2).all(|w| w[0].u.b.datum >= w[1].u.b.datum);
    let mut salden = None;
    if saldo.is_some() {
        let s = |i: usize| gelesen[i].saldo.unwrap_or_default();
        let auf = (1..gelesen.len()).all(|i| s(i - 1) + gelesen[i].u.b.betrag == s(i));
        let ab = (1..gelesen.len()).all(|i| s(i) + gelesen[i - 1].u.b.betrag == s(i - 1));
        let umdrehen = match (auf, ab) {
            (false, false) => bail!(t!(
                "die Salden in der Spalte „{}\" passen nicht zu den Umsätzen",
                "the balances in the column “{}” don’t match the transactions",
                f.saldo.as_deref().unwrap_or("")
            )),
            (true, true) if gelesen.len() > 1 && steigend && fallend => bail!(t!(
                "die Reihenfolge der Umsätze ist nicht eindeutig – bitte ohne Saldospalte lesen",
                "the order of the transactions is ambiguous – please read the file without the balance column"
            )),
            (true, true) => !steigend,
            (auf, _) => !auf,
        };
        if umdrehen {
            gelesen.reverse();
        }
        let erster = &gelesen[0];
        let neu = gelesen.last().and_then(|g| g.saldo).unwrap_or_default();
        salden = Some(Salden { alt: erster.saldo.unwrap_or_default() - erster.u.b.betrag, neu, quelle: Saldoquelle::Datei });
    } else if fallend && !steigend {
        gelesen.reverse();
    }

    let vorspann = tab.iter().filter(|z| z.nr < kopf).map(|z| z.zellen.join(" ; ")).collect::<Vec<_>>().join("\n");
    let konto = match konten.as_slice() {
        [] => match bankdatei::ibans(&vorspann).as_slice() {
            [i] => Some(i.clone()),
            _ => None,
        },
        [k] => Some(k.clone()),
        viele => {
            let liste = viele.join(", ");
            bail!(t!("die Datei enthält mehrere Konten: {liste}", "the file contains several accounts: {liste}"));
        }
    };
    let euro = waehrung.is_some()
        || [betrag, soll].into_iter().flatten().any(|i| spalten[i].contains("EUR") || spalten[i].contains('€') || zeilen.iter().any(|z| z.zelle(i).contains("EUR") || z.zelle(i).contains('€')));
    if !euro {
        hinweise.push(t!("Die Datei nennt keine Währung; Belegbar nimmt Euro an.", "The file doesn’t name a currency; Belegbar assumes euros."));
    }
    let umsaetze: Vec<Umsatz> = gelesen.into_iter().map(|g| g.u).collect();
    if umsaetze.len() > 1 && umsaetze.iter().all(|u| u.b.betrag > Decimal::ZERO) {
        hinweise.push(t!(
            "Alle Beträge sind Eingänge. Stimmt das, oder steht das Vorzeichen in einer anderen Spalte?",
            "All amounts are incoming. Is that right, or is the sign in another column?"
        ));
    }
    let (von, bis) = (umsaetze.iter().map(|u| u.b.datum).min().unwrap(), umsaetze.iter().map(|u| u.b.datum).max().unwrap());
    let mut k = Kontoauszug { format: Format::Csv, endung: "csv", konto, von, bis, salden, umsaetze, hinweise };
    bankdatei::ordnen(&mut k)?;
    Ok(k)
}

/// Ergänzt die Salden aus dem eingegebenen Schlusssaldo
pub fn schlusssaldo(k: &mut Kontoauszug, neu: Decimal) -> Result<(), Text> {
    if k.salden.is_some() {
        return Err(t!("die Datei enthält schon Salden, ein Schlusssaldo ist nicht nötig", "the file already contains balances, so no closing balance is needed"));
    }
    k.salden = Some(Salden { alt: neu - k.summe(), neu, quelle: Saldoquelle::Eingabe });
    Ok(())
}

/// Betrag aus einer Eingabe: `1.234,56`, `1234,56` oder `1234.56`
pub fn eingabe(s: &str) -> Result<Decimal, Text> {
    zahl(s.trim(), Dezimal::Komma).or_else(|_| zahl(s.trim(), Dezimal::Punkt)).map_err(|_| t!("„{s}\" ist kein Betrag (z. B. 1234,56)", "“{s}” is not an amount (e.g. 1234.56)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raten(t: &str) -> Vorschlag {
        vorschlagen(t.as_bytes(), &Leseart::default()).unwrap()
    }

    fn lies(t: &str) -> Result<Kontoauszug> {
        auswerten(t.as_bytes(), &raten(t).format)
    }

    fn zeilen(k: &Kontoauszug) -> Vec<String> {
        k.umsaetze.iter().map(|u| format!("{} {} {}", u.b.datum, u.b.betrag, u.b.text())).collect()
    }

    const MIT_SALDO: &str = "Umsatzanzeige;Stand 01.04.2026\n\nIBAN;DE39 9999 9999 0012 3456 78\nKunde;Beispiel GmbH\n\n\
Buchung;Valuta;Auftraggeber/Empfänger;Buchungstext;Verwendungszweck;Saldo;Währung;Betrag;Währung\n\
31.03.2026;31.03.2026;;Abschluss;Kontoführung;1.177,10;EUR;-5,00;EUR\n\
10.03.2026;10.03.2026;\"Müller; \"\"Söhne\"\"\";Gutschrift;\"Rechnung\n17\";1.182,10;EUR;1.190,00;EUR\n\
02.03.2026;03.03.2026;Software AG;Lastschrift;RE1 Cloud;-7,90;EUR;-11,90;EUR\n";

    #[test]
    fn vorspann_absteigend_mit_saldo() {
        let v = raten(MIT_SALDO);
        assert_eq!((v.kopfzeile, v.vorspann.len(), v.format.trennzeichen.as_str()), (6, 3, ";"));
        assert_eq!(v.spalten[8], "Währung (2)");
        let f = &v.format;
        assert_eq!((f.datum.as_str(), f.betrag.as_deref(), f.saldo.as_deref(), f.gegenpartei.as_deref()), ("Buchung", Some("Betrag"), Some("Saldo"), Some("Auftraggeber/Empfänger")));
        let k = lies(MIT_SALDO).unwrap();
        assert_eq!(zeilen(&k), ["2026-03-02 -11.9 Software AG RE1 Cloud", "2026-03-10 1190 Müller; \"Söhne\" Rechnung 17", "2026-03-31 -5 Kontoführung"]);
        let s = k.salden.unwrap();
        assert_eq!((s.alt.to_string().as_str(), s.neu.to_string().as_str(), k.konto.as_deref()), ("4.0", "1177.1", Some("DE39999999990012345678")));
        assert!(lies(&MIT_SALDO.replace("1.182,10", "1.182,11")).unwrap_err().to_string().contains("passen nicht zu den Umsätzen"));
        // gespeichertes Format wird an der Kopfzeile erkannt, auch mit anderem Vorspann
        assert!(bekannt(MIT_SALDO.replace("Kunde;Beispiel GmbH\n", "").as_bytes(), std::slice::from_ref(f)).is_some());
        assert!(bekannt(MIT_SALDO.replace(";Saldo;", ";Stand;").as_bytes(), std::slice::from_ref(f)).is_none());
        // Windows-1252
        let cp: Vec<u8> = MIT_SALDO.chars().map(|c| c as u8).collect();
        let v = vorschlagen(&cp, &Leseart::default()).unwrap();
        assert_eq!(v.format.zeichensatz, Zeichensatz::Windows1252);
        assert_eq!(zeilen(&auswerten(&cp, &v.format).unwrap()), zeilen(&k));
    }

    #[test]
    fn soll_und_haben_status_und_fusszeile() {
        let t = "Datum,Payer,Description,Debit,Credit,State\n\
2026-03-01,Shop,\"Paper, A4\",\"1,011.90\",,completed\n\
2026-03-02,Client,Invoice,,20.00,completed\n\
2026-03-03,Client,Later,,1.00,pending\n\
Summe,,,\"1,011.90\",21.00,\n";
        let k = lies(t).unwrap();
        assert_eq!(zeilen(&k), ["2026-03-01 -1011.9 Shop Paper, A4", "2026-03-02 20 Client Invoice"]);
        assert!(k.salden.is_none());
        let h = k.hinweise.iter().map(|h| h.to_string()).collect::<Vec<_>>().join("|");
        assert!(h.contains("Zeile 5 am Ende") && h.contains("1 vorgemerkte") && h.contains("keine Währung"), "{h}");
        assert!(lies(&t.replace(",,20.00", ",2.00,20.00")).unwrap_err().to_string().contains("Zeile 3"));
        let ohne_status = CsvFormat { status: None, ..raten(t).format };
        assert!(format!("{:#}", auswerten(t.as_bytes(), &ohne_status).unwrap_err()).contains("nur vorgemerkt"));
    }

    #[test]
    fn kennzeichen_und_zwei_parteien() {
        let t = "Buchungstag;Zahlungspflichtige*r;Zahlungsempfänger*in;Verwendungszweck;Umsatz;S/H\n\
01.03.26;Beispiel GmbH;Shop;a;3,00;S\n02.03.26;Kundin;Beispiel GmbH;b;4,00 EUR;H\n";
        let k = lies(t).unwrap();
        assert_eq!(zeilen(&k), ["2026-03-01 -3 Shop a", "2026-03-02 4 Kundin b"]);
        assert!(format!("{:#}", lies(&t.replace(";S\n", ";X\n")).unwrap_err()).contains("X"));
    }

    #[test]
    fn mehrdeutiges_und_kaputtes() {
        let t = "Date,Name,Amount\n03/04/2026,A,1.00\n05/06/2026,B,-2.00\n";
        let v = raten(t);
        assert!(v.datum_mehrdeutig && v.format.dezimal == Dezimal::Punkt);
        assert!(!raten(&t.replace("05/06", "05/16")).datum_mehrdeutig);
        assert_eq!(raten(&t.replace("05/06", "05/16")).format.datumsformat, Datumsformat::MonatTag);
        let f = |t: &str| format!("{:#}", lies(t).unwrap_err());
        let g = "Datum;Name;Betrag\n01.03.2026;A;1,00\n02.03.2026;B;-2,00\n";
        assert!(lies(g).is_ok());
        assert!(f(&g.replace("-2,00", "-2,00 USD")).contains("Zeile 3"));
        let dollar = g.replace("Betrag", "Betrag (USD)");
        let fd = CsvFormat { betrag: Some("Betrag (USD)".into()), ..raten(&dollar).format };
        assert!(auswerten(dollar.as_bytes(), &fd).unwrap_err().to_string().contains("Währung USD"));
        assert!(f(&g.replace("-2,00", "-2.00")).contains("kein Betrag"));
        assert!(f(&g.replace("02.03.2026", "31.02.2026")).contains("kein Datum"));
        assert!(f(&g.replace("02.03.2026", "02.03.2199")).contains("Zukunft"));
        assert!(f(&g.replace("B;-2,00", "B;-2,00;x")).contains("mehr Felder"));
        assert!(f(&g.replace("-2,00", "")).contains("Zeile 3"));
        assert!(vorschlagen(b"Hallo Welt\nkein CSV", &Leseart::default()).is_err());
        assert!(f("Datum;Name;Betrag\n").contains("keine Umsätze"));
        for (s, d, soll) in [("1.234,5", Dezimal::Komma, Some("1234.5")), ("12,34-", Dezimal::Komma, Some("-12.34")), ("\u{2212}3 €", Dezimal::Komma, Some("-3")), ("+1,234.56", Dezimal::Punkt, Some("1234.56")), ("1.234", Dezimal::Punkt, None), ("12.34,5", Dezimal::Komma, None), ("--1", Dezimal::Komma, None), ("1,234", Dezimal::Komma, None), ("", Dezimal::Komma, None)] {
            assert_eq!(zahl(s, d).ok().map(|b| b.to_string()).as_deref(), soll, "{s}");
        }
    }
}
