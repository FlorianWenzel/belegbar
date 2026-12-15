//! Belege (Rechnungen, Quittungen) im Datenverzeichnis und ihre Zuordnung zu Buchungen.
//!
//! ## Ablage
//!
//! - **Eingang** (noch nicht zugeordnet): `belege/eingang/<jahr>/<JJJJ-MM-TT>_<slug>.<pdf|jpg|png|xml>`
//! - **Zugeordnet**: `belege/rechnungen/<jahr>/<gleicher Name>` (Jahr der Buchung)
//!
//! Neben jeder Belegdatei liegt eine **Begleitdatei** `<gleicher Name ohne Endung>.toml`
//! ([`Begleit`]) mit den erfassten Daten (Datum, Brutto, Lieferant, Rechnungsnummer, USt, Quelle,
//! Erfassungszeit, Status, SHA-256). Der Slug endet mit den ersten 6 Hex-Ziffern des SHA-256 der
//! Datei: zwei Geräte, die gleichzeitig Belege ablegen, erzeugen so nie denselben Dateinamen
//! (gleicher Inhalt = gleicher Beleg wird ohnehin abgelehnt).
//!
//! ## Verknüpfung mit Buchungen (übersteht `import --force`)
//!
//! Importierte Buchungen stehen in Monatsdateien, die `import --force` neu erzeugt. Die
//! Verknüpfung steht deshalb **nicht** in der Buchung, sondern als Beancount-`document`-Direktive in
//! `journal/<jahr>/belege.beancount`:
//!
//! ```text
//! 2026-03-05 document Expenses:Lizenzen "../../belege/rechnungen/2026/2026-03-02_haufe-1a2b3c.pdf"
//!   buchung: "2026-03-05/-29.75/9f86d081"
//! ```
//!
//! `buchung` ist ein **stabiler Schlüssel** der Buchung ([`schluessel`]): Datum, Betrag auf dem
//! Bankkonto und die ersten 8 Hex-Ziffern des SHA-256 des Banktextes (Metadatum `bank`, ohne
//! Leerraum, klein geschrieben – unabhängig von pdftotext/interner Extraktion und von
//! Regeländerungen). Gleiche Schlüssel im selben Journal bekommen `#2`, `#3`, … in Dateireihenfolge.
//! Findet sich der Schlüssel nicht (z. B. geänderter Banktext), gilt ersatzweise die einzige Buchung
//! mit gleichem Datum und Betrag. Buchungen, die Belegbar selbst schreibt (private Auslagen), tragen
//! den Beleg direkt als Metadatum `beleg_datei`.

use crate::model::*;
use crate::sprache::{Eur, Text};
use crate::{Konfig, Ledger, konto_passt, t};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const EINGANG: &str = "belege/eingang";
pub const RECHNUNGEN: &str = "belege/rechnungen";
/// Erlaubte Dateiendungen für Belege
pub const ENDUNGEN: [&str; 5] = ["pdf", "jpg", "jpeg", "png", "xml"];

/// Wie ein Beleg in die Ablage kam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Herkunft {
    /// mit der Kamera gescannt (App)
    Scan,
    /// hochgeladen (Oberfläche, MCP, CLI)
    #[default]
    Upload,
    /// E-Rechnung im PDF (ZUGFeRD/Factur-X), Daten aus dem eingebetteten XML
    Zugferd,
    /// E-Rechnung als XML-Datei (XRechnung, UBL oder CII)
    Xrechnung,
    /// über „Teilen" an die App geschickt (z. B. Anhang einer E-Mail)
    EmailShare,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BelegStatus {
    #[default]
    Offen,
    Zugeordnet,
    Ignoriert,
}

/// Inhalt der Begleitdatei (`<beleg>.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Begleit {
    /// Rechnungs-/Belegdatum
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "crate::konfig::datum_lesen_opt")]
    pub datum: Option<NaiveDate>,
    /// Bruttobetrag
    #[serde(skip_serializing_if = "Option::is_none", with = "betrag_opt")]
    pub betrag: Option<Decimal>,
    pub waehrung: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lieferant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rechnungsnummer: Option<String>,
    /// Umsatzsteuersatz in Prozent (z. B. 19, 7, 0)
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "betrag_opt::satz", deserialize_with = "betrag_opt::deserialize")]
    pub ust_satz: Option<Decimal>,
    #[serde(skip_serializing_if = "Option::is_none", with = "betrag_opt")]
    pub ust_betrag: Option<Decimal>,
    pub quelle: Herkunft,
    /// Zeitpunkt der Erfassung (RFC 3339)
    pub erfasst: String,
    pub status: BelegStatus,
    /// SHA-256 der Belegdatei (hex) – gegen doppelte Ablage
    pub sha256: String,
    /// ursprünglicher Dateiname
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    /// Schlüssel der zugeordneten Buchung (siehe [`schluessel`])
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buchung: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notiz: Option<String>,
    /// von Hand ergänzte, Belegbar unbekannte Einträge – bleiben beim Schreiben erhalten
    #[serde(flatten)]
    pub weitere: BTreeMap<String, toml::Value>,
}

/// Beträge in der Begleitdatei als String (`"29.75"`), wie in Beancount ohne Rundungsfehler;
/// beim Lesen auch als Zahl.
mod betrag_opt {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::str::FromStr;

    pub fn serialize<S: Serializer>(b: &Option<Decimal>, s: S) -> Result<S::Ok, S::Error> {
        match b {
            Some(b) => s.serialize_str(&crate::geld_text(*b)),
            None => s.serialize_none(),
        }
    }

    /// Steuersatz: ohne überflüssige Nachkommastellen (`"19"`)
    pub fn satz<S: Serializer>(b: &Option<Decimal>, s: S) -> Result<S::Ok, S::Error> {
        match b {
            Some(b) => s.serialize_str(&b.normalize().to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Decimal>, D::Error> {
        use serde::de::Error;
        match toml::Value::deserialize(d)? {
            toml::Value::String(s) if s.trim().is_empty() => Ok(None),
            toml::Value::String(s) => Decimal::from_str(s.trim().replace(',', ".").as_str()).map(Some).map_err(D::Error::custom),
            toml::Value::Integer(i) => Ok(Some(Decimal::from(i))),
            toml::Value::Float(f) => Decimal::try_from(f).map(Some).map_err(D::Error::custom),
            v => Err(D::Error::custom(crate::t!("Betrag erwartet, nicht {}", "expected an amount, not {}", v.type_str()))),
        }
    }
}

impl Begleit {
    pub fn lesen(pfad: &Path) -> Result<Begleit, Text> {
        let text = std::fs::read_to_string(pfad).map_err(|e| Text::roh(format!("{}: {e}", pfad.display())))?;
        Text::toml_lesen(&text).map_err(|e| Text::beide(|| format!("{}: {e}", pfad.display())))
    }

    pub fn als_text(&self) -> String {
        let mut b = self.clone();
        if b.waehrung.is_empty() {
            b.waehrung = "EUR".into();
        }
        format!("# Belegbar: Daten zum Beleg (Begleitdatei)\n{}", toml::to_string(&b).expect("Begleitdatei serialisierbar"))
    }
}

/// Ein Beleg in der Ablage.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Beleg {
    /// Belegdatei relativ zum Datenverzeichnis, z. B. `belege/eingang/2026/2026-03-02_haufe-1a2b3c.pdf`
    pub datei: String,
    /// Begleitdatei relativ zum Datenverzeichnis
    pub begleit: String,
    #[serde(flatten)]
    pub daten: Begleit,
    /// Begleitdatei vorhanden, aber nicht lesbar (wird dann nie überschrieben)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fehler: Option<Text>,
}

/// Begleitdatei zu einer Belegdatei: gleiche Stelle, Endung `.toml`.
pub fn begleit_pfad(datei: &str) -> String {
    match datei.rsplit_once('.') {
        Some((stamm, _)) if !stamm.ends_with('/') => format!("{stamm}.toml"),
        _ => format!("{datei}.toml"),
    }
}

/// SHA-256 als Hex-String.
pub fn sha256_hex(daten: &[u8]) -> String {
    Sha256::digest(daten).iter().map(|b| format!("{b:02x}")).collect()
}

/// Kurzer, dateinamentauglicher Name: klein, Umlaute umschrieben, sonst `-`, höchstens 40 Zeichen.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars().flat_map(char::to_lowercase) {
        let teil: &str = match c {
            'ä' => "ae",
            'ö' => "oe",
            'ü' => "ue",
            'ß' => "ss",
            'é' | 'è' | 'ê' => "e",
            'á' | 'à' | 'â' => "a",
            c if c.is_ascii_alphanumeric() => {
                out.push(c);
                continue;
            }
            _ => "-",
        };
        out.push_str(teil);
    }
    let mut s = String::new();
    for teil in out.split('-').filter(|t| !t.is_empty()) {
        if s.len() + teil.len() + 1 > 40 {
            break;
        }
        if !s.is_empty() {
            s.push('-');
        }
        s.push_str(teil);
    }
    if s.is_empty() { "beleg".into() } else { s }
}

/// Dateiname eines neuen Belegs: `<JJJJ-MM-TT>_<slug>-<sha6>.<endung>`.
pub fn dateiname(datum: NaiveDate, name: &str, sha256: &str, endung: &str) -> String {
    let endung = endung.to_ascii_lowercase();
    let endung = if endung == "jpeg" { "jpg".to_string() } else { endung };
    format!("{}_{}-{}.{endung}", datum.format("%Y-%m-%d"), slug(name), &sha256[..6.min(sha256.len())])
}

/// Alle Belege in `belege/eingang` und `belege/rechnungen` (Begleitdatei + Belegdatei), nach Pfad sortiert.
/// Belegdateien ohne Begleitdatei erscheinen mit leeren Daten (z. B. von Hand abgelegt).
pub fn alle(root: &Path) -> Vec<Beleg> {
    let mut v = Vec::new();
    for basis in [EINGANG, RECHNUNGEN] {
        let mut dateien = Vec::new();
        sammeln(&root.join(basis), &mut dateien);
        for pfad in dateien {
            let endung = pfad.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !ENDUNGEN.contains(&endung.as_str()) {
                continue;
            }
            let datei = relativ(root, &pfad);
            let begleit = begleit_pfad(&datei);
            let begleit_voll = root.join(&begleit);
            let mut fehler = None;
            let daten = begleit_voll
                .exists()
                .then(|| Begleit::lesen(&begleit_voll).map_err(|e| fehler = Some(e)).ok())
                .flatten()
                .unwrap_or_else(|| Begleit {
                    status: if basis == RECHNUNGEN { BelegStatus::Zugeordnet } else { BelegStatus::Offen },
                    waehrung: "EUR".into(),
                    ..Default::default()
                });
            v.push(Beleg { datei, begleit, daten, fehler });
        }
    }
    v.sort_by(|a, b| a.datei.cmp(&b.datei));
    v
}

fn sammeln(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sammeln(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// Pfad relativ zum Datenverzeichnis, immer mit `/`.
pub fn relativ(root: &Path, p: &Path) -> String {
    let r = p.strip_prefix(root).unwrap_or(p);
    r.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Ist `rel` ein sicherer Pfad unterhalb von `belege/` (kein `..`, nicht absolut)?
pub fn pfad_sicher(rel: &str) -> bool {
    rel.starts_with("belege/") && !rel.split('/').any(|t| t == ".." || t == "." || t.is_empty()) && !rel.contains('\\')
}

// ---------------------------------------------------------------- Buchungen

/// Betrag einer Buchung aus Sicht der Bank (`konten.bank`); ohne Bankposting (z. B. private Auslage
/// gegen das Verrechnungskonto) die negierte Summe der positiven Postings, also wie eine Zahlung.
pub fn zahlbetrag(b: &Buchung, bank: &str) -> Decimal {
    if b.postings.iter().any(|p| konto_passt(&p.konto, bank)) {
        return b.betrag(bank);
    }
    -b.postings.iter().filter_map(|p| p.betrag).filter(|x| *x > Decimal::ZERO).sum::<Decimal>()
}

/// Schlüssel (ohne Rücksicht auf Doppelte) aus Datum, Bankbetrag und Banktext (Metadatum `bank`).
pub fn schluessel_aus(datum: NaiveDate, betrag: Decimal, banktext: &str) -> String {
    format!("{datum}/{}/{}", crate::geld_text(betrag), text_hash(banktext))
}

fn text_hash(quelle: &str) -> String {
    let norm: String = quelle.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    sha256_hex(norm.as_bytes())[..8].to_string()
}

/// Stabiler Schlüssel einer Buchung ohne Rücksicht auf Doppelte: `<datum>/<bankbetrag>/<hash8>`.
pub fn schluessel_roh(b: &Buchung, bank: &str) -> String {
    let quelle = match b.meta.get("bank") {
        Some(t) => t.clone(),
        None => format!("{}|{}", b.payee, b.text),
    };
    schluessel_aus(b.datum, zahlbetrag(b, bank), &quelle)
}

/// Alle Buchungen mit ihrem eindeutigen Schlüssel (Doppelte bekommen `#2`, `#3`, … in Journalreihenfolge).
pub fn schluessel_alle<'a>(l: &'a Ledger, bank: &str) -> Vec<(String, &'a Buchung)> {
    let mut zaehler: HashMap<String, usize> = HashMap::new();
    l.buchungen()
        .map(|b| {
            let roh = schluessel_roh(b, bank);
            let n = zaehler.entry(roh.clone()).or_insert(0);
            *n += 1;
            (if *n == 1 { roh } else { format!("{roh}#{n}") }, b)
        })
        .collect()
}

/// Schlüssel einer einzelnen Buchung im Journal (mit `#n` bei Doppelten).
pub fn schluessel(l: &Ledger, b: &Buchung, bank: &str) -> String {
    schluessel_alle(l, bank).into_iter().find(|(_, x)| std::ptr::eq(*x, b)).map(|(k, _)| k).unwrap_or_else(|| schluessel_roh(b, bank))
}

/// Eine Verknüpfung Beleg ↔ Buchung.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Verknuepfung {
    /// Belegdatei relativ zum Datenverzeichnis
    pub datei: String,
    /// Schlüssel der Buchung (aus der Verknüpfung bzw. der Buchung)
    pub buchung: String,
    /// Fundstelle der `document`-Direktive (bzw. der Buchung bei `beleg_datei`)
    pub quelle: Quelle,
}

/// Datei einer `document`-Direktive relativ zum Datenverzeichnis (`../../belege/…` → `belege/…`).
fn dokument_rel(root: &Path, pfad: &Path) -> String {
    let mut teile: Vec<String> = Vec::new();
    for c in pfad.components() {
        match c {
            std::path::Component::ParentDir => {
                teile.pop();
            }
            std::path::Component::CurDir => {}
            c => teile.push(c.as_os_str().to_string_lossy().to_string()),
        }
    }
    let p: PathBuf = teile.iter().collect();
    let root_norm: PathBuf = root.components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect();
    // auf macOS ist /tmp → /private/tmp: beide Formen probieren
    let r = relativ(&root_norm, &p);
    if r.starts_with("belege/") {
        return r;
    }
    if let Ok(kanon) = root.canonicalize() {
        let r2 = relativ(&kanon, &p);
        if r2.starts_with("belege/") {
            return r2;
        }
    }
    r
}

/// Alle Verknüpfungen: `document`-Direktiven mit `buchung:` und Buchungen mit `beleg_datei:`.
pub fn verknuepfungen(root: &Path, l: &Ledger, bank: &str) -> Vec<Verknuepfung> {
    let mut v = Vec::new();
    for d in &l.direktiven {
        if let Direktive::Dokument { pfad, meta, quelle, .. } = d
            && let Some(k) = meta.get("buchung")
        {
            v.push(Verknuepfung { datei: dokument_rel(root, pfad), buchung: k.clone(), quelle: quelle.clone() });
        }
    }
    for (k, b) in schluessel_alle(l, bank) {
        if let Some(datei) = b.meta.get("beleg_datei") {
            v.push(Verknuepfung { datei: datei.clone(), buchung: k, quelle: b.quelle.clone() });
        }
    }
    v
}

/// Zuordnung Buchungsschlüssel → verknüpfte Belegdateien. Verknüpfungen, deren Schlüssel nicht
/// (mehr) existiert, werden über Datum und Betrag aufgelöst, wenn das eindeutig ist; sonst
/// erscheinen sie in `verwaist`.
#[derive(Debug, Default)]
pub struct Zuordnung {
    pub belege: BTreeMap<String, Vec<String>>,
    pub verwaist: Vec<Verknuepfung>,
}

pub fn zuordnung(root: &Path, l: &Ledger, bank: &str) -> Zuordnung {
    let alle = schluessel_alle(l, bank);
    let mut z = Zuordnung::default();
    for v in verknuepfungen(root, l, bank) {
        let ziel = if alle.iter().any(|(k, _)| *k == v.buchung) {
            Some(v.buchung.clone())
        } else {
            // Ersatz: gleiches Datum und gleicher Betrag, eindeutig
            let mut teile = v.buchung.split('/');
            let (datum, betrag) = (teile.next().unwrap_or(""), teile.next().unwrap_or(""));
            let passend: Vec<&String> = alle
                .iter()
                .filter(|(_, b)| b.datum.to_string() == datum && crate::geld_text(zahlbetrag(b, bank)) == betrag)
                .map(|(k, _)| k)
                .collect();
            if passend.len() == 1 { Some(passend[0].clone()) } else { None }
        };
        match ziel {
            Some(k) => z.belege.entry(k).or_default().push(v.datei),
            None => z.verwaist.push(v),
        }
    }
    z
}

/// Braucht die Buchung einen Beleg? Aufwandsbuchungen (ein Posting auf `Expenses:…`), außer mit
/// Metadatum `beleg_noetig: "nein"`/`"false"` oder wenn `regel_ohne_beleg` sie einer Regel mit
/// `beleg_noetig = false` zuordnet.
pub fn beleg_noetig(b: &Buchung, regel_ohne_beleg: impl Fn(&Buchung) -> bool) -> bool {
    if let Some(v) = b.meta.get("beleg_noetig") {
        return !matches!(v.trim().to_lowercase().as_str(), "nein" | "false" | "0");
    }
    b.postings.iter().any(|p| konto_passt(&p.konto, "Expenses") || p.konto.starts_with("Expenses:")) && !regel_ohne_beleg(b)
}

// ---------------------------------------------------------------- Vorschläge

/// Zuordnungsvorschlag: Buchung mit Punktzahl (0–100) und Begründungen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Vorschlag {
    pub buchung: String,
    pub datum: NaiveDate,
    pub payee: String,
    pub text: String,
    #[serde(serialize_with = "crate::geld")]
    pub betrag: Decimal,
    /// noch ungeklärt (siehe [`crate::klaerung`]): beim Zuordnen gleich fragen, wofür es war
    pub ungeklaert: bool,
    pub punkte: u32,
    pub gruende: Vec<Text>,
}

/// Name zum Vergleichen: klein, ohne Rechtsform und Satzzeichen, in Wörter zerlegt.
fn woerter(s: &str) -> Vec<String> {
    const RECHTSFORMEN: [&str; 14] =
        ["gmbh", "ag", "kg", "ug", "co", "mbh", "ohg", "gbr", "ev", "e", "v", "se", "haftungsbeschraenkt", "und"];
    slug(&s.replace(['&', '+'], " "))
        .split('-')
        .filter(|w| w.len() >= 2 && !RECHTSFORMEN.contains(w))
        .map(str::to_string)
        .collect()
}

/// Ähnlichkeit Lieferant ↔ Buchung (Payee, Text, Banktext): Anteil der Wörter des Lieferanten,
/// die dort vorkommen (Präfix ab 4 Zeichen genügt, z. B. „Telekom" ↔ „TELEKOM DEUTSCHLAND").
pub fn aehnlichkeit(lieferant: &str, b: &Buchung) -> f64 {
    let w = woerter(lieferant);
    if w.is_empty() {
        return 0.0;
    }
    let ziel: Vec<String> = [b.payee.as_str(), b.text.as_str(), b.meta.get("bank").map(String::as_str).unwrap_or("")]
        .iter()
        .flat_map(|t| woerter(t))
        .collect();
    let treffer = w
        .iter()
        .filter(|x| ziel.iter().any(|z| z == *x || (x.len() >= 4 && z.len() >= 4 && (z.starts_with(x.as_str()) || x.starts_with(z.as_str())))))
        .count();
    treffer as f64 / w.len() as f64
}

/// Vorschläge für einen Beleg: Buchungen ohne verknüpften Beleg mit gleichem Bruttobetrag (Betrag
/// laut Bank) und Datum im Fenster [Belegdatum − `tage_vorher`, Belegdatum + `tage_nachher`].
/// Punkte: Betrag 50, Datumsnähe bis 25, Lieferant bis 15, Rechnungsnummer im Banktext 10 (zusammen
/// höchstens 100). Höchstens 5, beste zuerst.
pub fn vorschlaege(beleg: &Begleit, l: &Ledger, k: &Konfig, verknuepft: &BTreeMap<String, Vec<String>>) -> Vec<Vorschlag> {
    let Some(betrag) = beleg.betrag else { return vec![] };
    if !matches!(beleg.waehrung.as_str(), "" | "EUR") {
        return vec![]; // Fremdwährung: der Bankbetrag in Euro sagt nichts aus
    }
    let bank = &k.konten.bank;
    let (vorher, nachher) = (k.belege.tage_vorher as i64, k.belege.tage_nachher as i64);
    let mut v: Vec<Vorschlag> = schluessel_alle(l, bank)
        .into_iter()
        .filter(|(key, _)| !verknuepft.contains_key(key))
        .filter_map(|(key, b)| {
            let zb = zahlbetrag(b, bank);
            if zb.abs() != betrag.abs() || zb.is_zero() {
                return None;
            }
            let mut punkte = 50.0;
            let mut gruende = vec![t!("Betrag {} stimmt", "same amount ({})", Eur(betrag.abs()))];
            if let Some(d) = beleg.datum {
                let diff = (b.datum - d).num_days();
                if diff < -vorher || diff > nachher {
                    return None;
                }
                let fenster = if diff < 0 { vorher.max(1) } else { nachher.max(1) } as f64;
                punkte += 25.0 * (1.0 - diff.abs() as f64 / (fenster + 1.0));
                gruende.push(match diff {
                    0 => t!("gleiches Datum", "same date"),
                    1 => t!("gebucht 1 Tag(e) nach dem Belegdatum", "paid 1 day after the receipt date"),
                    -1 => t!("gebucht 1 Tag(e) vor dem Belegdatum", "paid 1 day before the receipt date"),
                    d if d > 0 => t!("gebucht {d} Tag(e) nach dem Belegdatum", "paid {d} days after the receipt date"),
                    d => t!("gebucht {} Tag(e) vor dem Belegdatum", "paid {} days before the receipt date", -d),
                });
            }
            if let Some(lf) = beleg.lieferant.as_deref().filter(|s| !s.trim().is_empty()) {
                let a = aehnlichkeit(lf, b);
                if a > 0.0 {
                    punkte += 15.0 * a;
                    gruende.push(t!("Lieferant „{lf}\" passt zu „{}\"", "supplier “{lf}” matches “{}”", b.payee));
                }
            }
            if let Some(nr) = beleg.rechnungsnummer.as_deref().map(str::trim).filter(|s| s.len() >= 3) {
                let nr_l = nr.to_lowercase();
                if b.meta.values().chain([&b.text]).any(|t| t.to_lowercase().contains(&nr_l)) {
                    punkte += 10.0;
                    gruende.push(t!("Rechnungsnummer {nr} im Buchungstext", "invoice number {nr} is in the description"));
                }
            }
            Some(Vorschlag {
                buchung: key,
                datum: b.datum,
                payee: b.payee.clone(),
                text: b.text.clone(),
                betrag: zb,
                ungeklaert: crate::klaerung::ist_ungeklaert(b, k),
                punkte: (punkte.round() as u32).min(100),
                gruende,
            })
        })
        .collect();
    v.sort_by(|a, b| b.punkte.cmp(&a.punkte).then(a.datum.cmp(&b.datum)));
    v.truncate(5);
    v
}

/// Zeile(n) der `document`-Direktive für `journal/<jahr>/belege.beancount`.
pub fn dokument_zeilen(datum: NaiveDate, konto: &str, datei_rel: &str, schluessel: &str) -> String {
    format!(
        "{datum} document {konto} {}\n  buchung: {}\n",
        crate::ustva::quote(&format!("../../{datei_rel}")),
        crate::ustva::quote(schluessel)
    )
}

/// Konto, an dem der Beleg hängt: das erste Aufwandskonto der Buchung, sonst das erste Konto, das
/// nicht das Bankkonto ist, sonst das Bankkonto.
pub fn beleg_konto(b: &Buchung, bank: &str) -> String {
    b.postings
        .iter()
        .find(|p| p.konto.starts_with("Expenses:"))
        .or_else(|| b.postings.iter().find(|p| !konto_passt(&p.konto, bank)))
        .or_else(|| b.postings.first())
        .map(|p| p.konto.clone())
        .unwrap_or_else(|| bank.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn ledger(text: &str) -> (tempfile_lite::Dir, Ledger) {
        let dir = tempfile_lite::Dir::neu("belege");
        let konten = "2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Software\n2020-01-01 open Expenses:Bankgebuehren\n\
                      2020-01-01 open Assets:Vorsteuer\n2020-01-01 open Income:Erloese\n";
        std::fs::write(dir.0.join("main.beancount"), format!("{konten}{text}")).unwrap();
        let l = Ledger::load(&dir.0.join("main.beancount"));
        assert!(l.fehler.is_empty(), "{:?}", l.fehler);
        (dir, l)
    }

    /// Minimales temporäres Verzeichnis (core hat kein tempfile).
    mod tempfile_lite {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn neu(name: &str) -> Dir {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static N: AtomicUsize = AtomicUsize::new(0);
                let p = std::env::temp_dir().join(format!(
                    "belegbar-{name}-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::SeqCst)
                ));
                let _ = std::fs::remove_dir_all(&p);
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    const JOURNAL: &str = r#"
2026-03-05 * "Software AG" "Cloud Office 03/2026"
  bank: "Software AG RE100003 Cloud Office Basis"
  Expenses:Software      10.00 EUR
  Assets:Vorsteuer        1.90 EUR
  Assets:Bank           -11.90 EUR

2026-03-05 * "Software AG" "Cloud Office 03/2026"
  bank: "Software AG RE100003 Cloud Office Basis"
  Expenses:Software      10.00 EUR
  Assets:Vorsteuer        1.90 EUR
  Assets:Bank           -11.90 EUR

2026-03-20 * "Kunde KG" "Rechnung 7"
  bank: "Kunde KG Rechnung 7"
  Income:Erloese        -11.90 EUR
  Assets:Bank            11.90 EUR

2026-03-31 * "Bank" "Kontoführung"
  bank: "Saldo der Abschlussposten"
  Expenses:Bankgebuehren  5.00 EUR
  Assets:Bank            -5.00 EUR
"#;

    #[test]
    fn slug_und_dateiname() {
        assert_eq!(slug("Bürobedarf Müller & Söhne GmbH"), "buerobedarf-mueller-soehne-gmbh");
        assert_eq!(slug("  "), "beleg");
        assert_eq!(slug("Rechnung_2026-001.PDF"), "rechnung-2026-001-pdf");
        assert!(slug(&"x".repeat(30).repeat(3)).len() <= 40);
        assert_eq!(dateiname(d("2026-03-02"), "Haufe", "1a2b3c4d", "JPEG"), "2026-03-02_haufe-1a2b3c.jpg");
        assert_eq!(begleit_pfad("belege/eingang/2026/a.pdf"), "belege/eingang/2026/a.toml");
        assert!(pfad_sicher("belege/eingang/2026/a.pdf"));
        assert!(!pfad_sicher("belege/../main.beancount"));
        assert!(!pfad_sicher("/etc/passwd"));
        assert_eq!(sha256_hex(b"abc")[..8], *"ba7816bf");
    }

    #[test]
    fn begleitdatei_hin_und_zurueck() {
        let b = Begleit {
            datum: Some(d("2026-03-02")),
            betrag: Some(Decimal::from_str("29.75").unwrap()),
            waehrung: "EUR".into(),
            lieferant: Some("Haufe \"Service\"".into()),
            rechnungsnummer: Some("lx123".into()),
            ust_satz: Some(Decimal::from(19)),
            ust_betrag: Some(Decimal::from_str("4.75").unwrap()),
            quelle: Herkunft::EmailShare,
            erfasst: "2026-03-02T10:00:00+01:00".into(),
            status: BelegStatus::Offen,
            sha256: "ab".into(),
            ..Default::default()
        };
        let text = b.als_text();
        assert!(text.contains("betrag = \"29.75\""), "{text}");
        assert!(text.contains("quelle = \"email-share\""), "{text}");
        assert!(text.contains("status = \"offen\""), "{text}");
        let zurueck: Begleit = toml::from_str(&text).unwrap();
        assert_eq!(zurueck, b);
        // von Hand: Zahlen statt Strings, Komma
        let h: Begleit = toml::from_str("betrag = 12.5\nust_satz = 7\nust_betrag = \"0,82\"\nstatus = \"ignoriert\"").unwrap();
        assert_eq!(h.betrag, Some(Decimal::from_str("12.5").unwrap()));
        assert_eq!(h.ust_betrag, Some(Decimal::from_str("0.82").unwrap()));
        assert_eq!(h.status, BelegStatus::Ignoriert);
        // TOML-Datum und eigene Einträge bleiben erhalten
        let h: Begleit = toml::from_str("datum = 2026-03-02\nprojekt = \"A\"").unwrap();
        assert_eq!(h.datum, Some(d("2026-03-02")));
        assert!(h.als_text().contains("projekt = \"A\""), "{}", h.als_text());
    }

    #[test]
    fn schluessel_stabil_und_eindeutig() {
        let (_d, l) = ledger(JOURNAL);
        let s = schluessel_alle(&l, "Assets:Bank");
        assert_eq!(s.len(), 4);
        assert!(s[0].0.starts_with("2026-03-05/-11.90/"), "{}", s[0].0);
        assert_eq!(s[1].0, format!("{}#2", s[0].0));
        assert!(s[2].0.starts_with("2026-03-20/11.90/"));
        // Leerraum und Groß-/Kleinschreibung im Banktext ändern den Schlüssel nicht
        let (_d2, l2) = ledger(&JOURNAL.replace("Software AG RE100003 Cloud Office Basis", "SOFTWARE AG  RE100003 Cloud  Office Basis"));
        assert_eq!(schluessel_alle(&l2, "Assets:Bank")[0].0, s[0].0);
        assert_eq!(schluessel(&l, l.buchungen().nth(1).unwrap(), "Assets:Bank"), s[1].0);
    }

    #[test]
    fn verknuepfung_ueber_document_und_ersatz() {
        let (dir, l0) = ledger(JOURNAL);
        let k = schluessel_alle(&l0, "Assets:Bank")[2].0.clone();
        // Datei für die document-Direktive (sonst Fehler „Dokument fehlt")
        std::fs::create_dir_all(dir.0.join("belege/rechnungen/2026")).unwrap();
        std::fs::write(dir.0.join("belege/rechnungen/2026/r.pdf"), "x").unwrap();
        std::fs::write(dir.0.join("belege/rechnungen/2026/s.pdf"), "x").unwrap();
        let mut text = std::fs::read_to_string(dir.0.join("main.beancount")).unwrap();
        text.push_str(&dokument_zeilen(d("2026-03-20"), "Income:Erloese", "belege/rechnungen/2026/r.pdf", &k).replace("../../", ""));
        // veralteter Schlüssel (anderer Hash), aber eindeutig über Datum + Betrag
        text.push_str(&dokument_zeilen(d("2026-03-31"), "Expenses:Bankgebuehren", "belege/rechnungen/2026/s.pdf", "2026-03-31/-5.00/deadbeef").replace("../../", ""));
        // nicht auflösbar
        text.push_str(&dokument_zeilen(d("2026-03-05"), "Expenses:Software", "belege/rechnungen/2026/s.pdf", "2026-03-05/-11.90/00000000").replace("../../", ""));
        std::fs::write(dir.0.join("main.beancount"), text).unwrap();
        let l = Ledger::load(&dir.0.join("main.beancount"));
        assert!(l.fehler.is_empty(), "{:?}", l.fehler);
        let z = zuordnung(&dir.0, &l, "Assets:Bank");
        assert_eq!(z.belege.get(&k), Some(&vec!["belege/rechnungen/2026/r.pdf".to_string()]));
        let gebuehr = schluessel_alle(&l, "Assets:Bank")[3].0.clone();
        assert_eq!(z.belege.get(&gebuehr), Some(&vec!["belege/rechnungen/2026/s.pdf".to_string()]));
        assert_eq!(z.verwaist.len(), 1, "zwei Buchungen am 05.03. mit -11.90 → nicht eindeutig");
    }

    #[test]
    fn beleg_noetig_nach_konto_meta_und_regel() {
        let (_d, l) = ledger(JOURNAL);
        let b: Vec<&Buchung> = l.buchungen().collect();
        assert!(beleg_noetig(b[0], |_| false));
        assert!(!beleg_noetig(b[2], |_| false), "Erlös");
        assert!(beleg_noetig(b[3], |_| false));
        assert!(!beleg_noetig(b[3], |x| x.payee == "Bank"), "Regel mit beleg_noetig = false");
        let (_d2, l2) = ledger("2026-01-01 * \"A\" \"B\"\n  beleg_noetig: \"nein\"\n  Expenses:Software 1.00 EUR\n  Assets:Bank\n");
        assert!(!beleg_noetig(l2.buchungen().next().unwrap(), |_| false));
    }

    #[test]
    fn vorschlaege_nach_betrag_datum_und_lieferant() {
        let (_d, l) = ledger(JOURNAL);
        let k = Konfig { konten: crate::Konten { bank: "Assets:Bank".into(), ..Default::default() }, ..Default::default() };
        let beleg = Begleit {
            datum: Some(d("2026-03-01")),
            betrag: Some(Decimal::from_str("11.90").unwrap()),
            lieferant: Some("Software AG".into()),
            rechnungsnummer: Some("RE100003".into()),
            ..Default::default()
        };
        let v = vorschlaege(&beleg, &l, &k, &BTreeMap::new());
        // zwei Software-Buchungen und die Gutschrift (Betrag gleich, Vorzeichen egal)
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].payee, "Software AG");
        assert!(v[0].punkte > v[2].punkte, "{v:?}");
        assert_eq!(v[2].payee, "Kunde KG");
        assert!(v[0].gruende.iter().any(|g| g.contains("Rechnungsnummer")), "{:?}", v[0].gruende);
        assert!(v[0].gruende.iter().any(|g| g.contains("4 Tag(e) nach")), "{:?}", v[0].gruende);
        // schon verknüpfte Buchungen fallen weg
        let mut verkn = BTreeMap::new();
        verkn.insert(v[0].buchung.clone(), vec!["x".into()]);
        assert_eq!(vorschlaege(&beleg, &l, &k, &verkn).len(), 2);
        // außerhalb des Fensters (Beleg 40 Tage vor der Buchung, Standard +30)
        let alt = Begleit { datum: Some(d("2026-01-24")), ..beleg.clone() };
        assert!(vorschlaege(&alt, &l, &k, &BTreeMap::new()).is_empty());
        // Buchung 11 Tage vor dem Beleg: außerhalb von −10
        let spaet = Begleit { datum: Some(d("2026-03-16")), lieferant: None, rechnungsnummer: None, ..beleg.clone() };
        let v2 = vorschlaege(&spaet, &l, &k, &BTreeMap::new());
        assert_eq!(v2.len(), 1, "{v2:?}");
        assert_eq!(v2[0].payee, "Kunde KG");
        // anderer Betrag → nichts
        let anders = Begleit { betrag: Some(Decimal::from(12)), ..beleg };
        assert!(vorschlaege(&anders, &l, &k, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn lieferant_unscharf() {
        let (_d, l) = ledger("2026-01-01 * \"TELEKOM DEUTSCHLAND GMBH\" \"Rechnung\"\n  Expenses:Software 1.00 EUR\n  Assets:Bank\n");
        let b = l.buchungen().next().unwrap();
        assert_eq!(aehnlichkeit("Telekom Deutschland GmbH", b), 1.0);
        assert_eq!(aehnlichkeit("Deutsche Telekom AG", b), 0.5);
        assert_eq!(aehnlichkeit("Vodafone GmbH", b), 0.0);
    }

    #[test]
    fn ablage_lesen() {
        let dir = tempfile_lite::Dir::neu("ablage");
        let e = dir.0.join("belege/eingang/2026");
        std::fs::create_dir_all(&e).unwrap();
        std::fs::write(e.join("2026-03-02_a-123456.pdf"), "pdf").unwrap();
        let b = Begleit { betrag: Some(Decimal::from(5)), sha256: "123456".into(), ..Default::default() };
        std::fs::write(e.join("2026-03-02_a-123456.toml"), b.als_text()).unwrap();
        std::fs::write(e.join("notiz.txt"), "x").unwrap();
        std::fs::write(e.join("ohne.png"), "png").unwrap();
        let alle = alle(&dir.0);
        assert_eq!(alle.len(), 2);
        assert_eq!(alle[0].datei, "belege/eingang/2026/2026-03-02_a-123456.pdf");
        assert_eq!(alle[0].daten.betrag, Some(Decimal::from(5)));
        assert_eq!(alle[1].daten.status, BelegStatus::Offen);
        assert!(alle.iter().all(|b| b.fehler.is_none()));
        std::fs::write(e.join("ohne.toml"), "betrag = [").unwrap();
        assert!(super::alle(&dir.0)[1].fehler.is_some(), "kaputte Begleitdatei wird gemeldet");
    }
}
