//! Konfiguration eines Datenverzeichnisses (`belegbar.toml`) und dessen Suche.
//!
//! Das Datenverzeichnis enthält `main.beancount`, die Journale, die Belege und optional
//! `belegbar.toml` mit Firmendaten, Kontenzuordnung und Buchungsregeln.

use crate::sprache::Text;
use crate::t;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DATEINAME: &str = "belegbar.toml";
pub const HAUPTDATEI: &str = "main.beancount";
/// Umgebungsvariable mit dem Datenverzeichnis
pub const UMGEBUNG: &str = "BELEGBAR_DATEN";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Konfig {
    #[serde(default)]
    pub firma: Firma,
    #[serde(default)]
    pub konten: Konten,
    /// Buchungsregeln für den Import, in dieser Reihenfolge geprüft
    #[serde(default, rename = "regel")]
    pub regeln: Vec<RegelDef>,
    /// Versionierung mit git (`[git]`)
    #[serde(default)]
    pub git: crate::git::GitKonfig,
    /// Belege: Zuordnung zu Buchungen (`[belege]`)
    #[serde(default)]
    pub belege: BelegeKonfig,
    /// Fristen und Erinnerungen (`[fristen]`)
    #[serde(default)]
    pub fristen: FristenKonfig,
    /// Import von Kontoumsätzen (`[import]`)
    #[serde(default, skip_serializing_if = "ImportKonfig::ist_leer")]
    pub import: ImportKonfig,
}

/// `[import]`: eigenes Konto und einmal zugeordnete CSV-Formate (`[[import.csv]]`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ImportKonfig {
    /// IBAN des Bankkontos; Dateien eines anderen Kontos werden abgelehnt
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iban: Option<String>,
    /// CSV-Formate, erkannt an ihrer Kopfzeile
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub csv: Vec<CsvFormat>,
}

impl ImportKonfig {
    fn ist_leer(&self) -> bool {
        *self == ImportKonfig::default()
    }
}

/// Wie Belegbar die CSV-Datei einer Bank liest. Spalten heißen wie in der Kopfzeile; kommt ein Name mehrfach vor,
/// heißt die zweite Spalte `Name (2)`, eine Spalte ohne Namen `Spalte 5`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CsvFormat {
    /// Bezeichnung, z. B. der Name der Bank
    pub name: String,
    /// Kopfzeile der Datei; daran wird das Format erkannt
    pub kopf: Vec<String>,
    /// `;`, `,`, `|` oder Tabulator
    pub trennzeichen: String,
    pub zeichensatz: Zeichensatz,
    pub datumsformat: Datumsformat,
    pub dezimal: Dezimal,
    /// Buchungsdatum
    pub datum: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valuta: Option<String>,
    /// Betrag mit Vorzeichen – oder `soll` und `haben`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub betrag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soll: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub haben: Option<String>,
    /// Spalte mit S/H (Soll/Haben), wenn `betrag` kein Vorzeichen hat
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soll_haben: Option<String>,
    /// Kontostand nach der Buchung
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saldo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gegenpartei: Option<String>,
    /// statt `gegenpartei`, wenn Zahler und Empfänger in zwei Spalten stehen
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zahler: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empfaenger: Option<String>,
    /// Verwendungszweck, auch aus mehreren Spalten
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub zweck: Vec<String>,
    /// Art der Buchung, z. B. „Lastschrift"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vorgang: Option<String>,
    /// Ende-zu-Ende-Referenz
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referenz: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waehrung: Option<String>,
    /// gebucht oder vorgemerkt; Vorgemerktes wird nicht importiert
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// eigenes Konto (IBAN), zum Vergleich mit `[import] iban`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub konto: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Zeichensatz {
    #[default]
    #[serde(rename = "utf-8")]
    Utf8,
    /// auch für ISO-8859-1
    #[serde(rename = "windows-1252")]
    Windows1252,
    #[serde(rename = "utf-16")]
    Utf16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Datumsformat {
    /// `31.12.2026`, auch `31.12.26`
    #[default]
    #[serde(rename = "TT.MM.JJJJ")]
    Punkt,
    #[serde(rename = "JJJJ-MM-TT")]
    Iso,
    #[serde(rename = "TT/MM/JJJJ")]
    TagMonat,
    #[serde(rename = "MM/TT/JJJJ")]
    MonatTag,
    #[serde(rename = "JJJJMMTT")]
    Kompakt,
}

/// Dezimaltrennzeichen
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dezimal {
    /// `1.234,56`
    #[default]
    Komma,
    /// `1,234.56`
    Punkt,
}

/// Höchstlänge einer IBAN
const IBAN_ZEICHEN: std::ops::RangeInclusive<usize> = 15..=34;

/// IBAN ohne Leerzeichen in Großbuchstaben; `None`, wenn der Text nicht wie eine IBAN aussieht. Die Prüfziffer
/// zählt hier nicht (siehe [`iban_gueltig`]).
pub fn iban_normal(s: &str) -> Option<String> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    let b = t.as_bytes();
    (IBAN_ZEICHEN.contains(&b.len())
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..4].iter().all(u8::is_ascii_digit)
        && b[4..].iter().all(u8::is_ascii_alphanumeric)
        && (!t.starts_with("DE") || (b.len() == 22 && b[2..].iter().all(u8::is_ascii_digit))))
    .then_some(t)
}

/// Prüfziffer nach ISO 7064 (mod 97)
pub fn iban_gueltig(s: &str) -> bool {
    let Some(t) = iban_normal(s) else { return false };
    let rest = t[4..].bytes().chain(t[..4].bytes()).fold(0u32, |r, b| match b {
        b'0'..=b'9' => (r * 10 + (b - b'0') as u32) % 97,
        b => (r * 100 + (b - b'A') as u32 + 10) % 97,
    });
    rest == 1
}

/// `[belege]`: Zeitfenster für Zuordnungsvorschläge (Buchungsdatum relativ zum Belegdatum).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BelegeKonfig {
    /// Buchung höchstens so viele Tage **vor** dem Belegdatum (Vorkasse)
    pub tage_vorher: u32,
    /// Buchung höchstens so viele Tage **nach** dem Belegdatum (Zahlungsziel)
    pub tage_nachher: u32,
}

impl Default for BelegeKonfig {
    fn default() -> Self {
        BelegeKonfig { tage_vorher: 10, tage_nachher: 30 }
    }
}

/// `[fristen]`: UStVA-Termine und eigene Fristen für Übersicht und Erinnerungen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FristenKonfig {
    /// Termine der vierteljährlichen UStVA anzeigen/erinnern (10. des Monats nach Quartalsende)
    pub ustva: bool,
    /// Dauerfristverlängerung: UStVA einen Monat später fällig
    pub dauerfristverlaengerung: bool,
    /// Erinnerung so viele Tage vor der Frist
    pub vorlauf_tage: u32,
    /// eigene Fristen, z. B. `{ datum = 2027-05-31, titel = "Jahresabschluss" }`
    pub termine: Vec<Termin>,
}

impl Default for FristenKonfig {
    fn default() -> Self {
        FristenKonfig { ustva: true, dauerfristverlaengerung: false, vorlauf_tage: 3, termine: Vec::new() }
    }
}

/// Eine eigene Frist aus `[fristen] termine`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Termin {
    /// Datum als TOML-Datum (`2027-05-31`) oder String (`"2027-05-31"`)
    #[serde(deserialize_with = "datum_lesen")]
    pub datum: chrono::NaiveDate,
    pub titel: String,
    /// abweichender Vorlauf für diese Frist
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vorlauf_tage: Option<u32>,
}

/// Wie [`datum_lesen`], für optionale Felder (nur aufgerufen, wenn der Schlüssel vorhanden ist).
pub(crate) fn datum_lesen_opt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<chrono::NaiveDate>, D::Error> {
    datum_lesen(d).map(Some)
}

/// Datum aus TOML: Datumsliteral oder String `JJJJ-MM-TT`.
fn datum_lesen<'de, D: serde::Deserializer<'de>>(d: D) -> Result<chrono::NaiveDate, D::Error> {
    use serde::de::Error;
    let text = match toml::Value::deserialize(d)? {
        toml::Value::String(s) => s,
        toml::Value::Datetime(dt) => match (dt.date, dt.time) {
            (Some(datum), None) => datum.to_string(),
            _ => return Err(D::Error::custom(t!("nur ein Datum ohne Uhrzeit erwartet (JJJJ-MM-TT)", "expected only a date without a time (YYYY-MM-DD)"))),
        },
        v => return Err(D::Error::custom(t!("Datum erwartet (JJJJ-MM-TT), nicht {}", "expected a date (YYYY-MM-DD), not {}", v.type_str()))),
    };
    chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").map_err(|_| D::Error::custom(t!("ungültiges Datum: {text}", "invalid date: {text}")))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Firma {
    /// Vollständiger Name, z. B. „Beispiel GmbH"
    #[serde(default)]
    pub name: String,
    /// Rechtsform, z. B. „GmbH" oder „UG (haftungsbeschränkt)"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rechtsform: Option<String>,
    /// Kurzer Name für die Oberfläche; Standard: `name`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kurzname: Option<String>,
    /// Payee der UStVA-Abschlussbuchungen (und in Regeln als `{finanzamt}` verfügbar)
    #[serde(default = "standard_finanzamt")]
    pub finanzamt: String,
}

fn standard_finanzamt() -> String {
    "Finanzamt".into()
}

impl Firma {
    pub fn anzeigename(&self) -> &str {
        self.kurzname.as_deref().filter(|k| !k.is_empty()).unwrap_or(&self.name)
    }
}

/// Konten, die der Code für bestimmte Rollen braucht.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Konten {
    /// Bankkonto, auf das importierte Kontoauszüge gebucht werden
    pub bank: String,
    /// Abziehbare Vorsteuer 19 % (Kz 66 der UStVA)
    pub vorsteuer_19: String,
    /// Abziehbare Vorsteuer 7 % (ebenfalls Kz 66); optional
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vorsteuer_7: Option<String>,
    /// Umsatzsteuer 19 % (Steuer zu Kz 81)
    pub ust_19: String,
    /// Umsatzsteuer 7 % (Steuer zu Kz 86); optional
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ust_7: Option<String>,
    /// Forderung gegen das Finanzamt aus angemeldeter Umsatzsteuer (Erstattung)
    pub ust_forderung: String,
    /// Verbindlichkeit gegenüber dem Finanzamt aus angemeldeter Umsatzsteuer (Zahllast)
    pub ust_verbindlichkeit: String,
    /// Sammelkonto für Bankbewegungen, die keine Regel erkennt
    pub ungeklaert: String,
    /// Verrechnungskonto mit dem Gesellschafter (private Auslagen für die Firma)
    pub gesellschafter_verrechnung: String,
}

impl Konten {
    /// Alle Umsatzsteuer- und Vorsteuerkonten, die die UStVA abschließt (Vorsteuer zuerst).
    pub fn steuerkonten(&self) -> Vec<&str> {
        let mut v = vec![self.vorsteuer_19.as_str()];
        v.extend(self.vorsteuer_7.as_deref());
        v.push(self.ust_19.as_str());
        v.extend(self.ust_7.as_deref());
        v
    }

    /// Steuerkonto zum Aufteilen eines Bruttobetrags auf `konto`: Umsatzsteuer bei Erlöskonten
    /// (`Income:…`), Vorsteuer bei Aufwand und Anschaffungen (`Expenses:…`, `Assets:…`). Das Konto
    /// entscheidet, nicht die Richtung – so wird auch eine Erstattung richtig korrigiert.
    pub fn steuerkonto(&self, konto: &str, satz: u32) -> Result<&str, Text> {
        let erloes = konto.starts_with("Income:");
        if !erloes && !konto.starts_with("Expenses:") && !konto.starts_with("Assets:") {
            return Err(t!(
                "{konto}: auf diesem Konto fällt keine Umsatzsteuer an – bitte „keine\" wählen",
                "{konto}: there is no VAT on this account – please choose “none”"
            ));
        }
        let (konto, rolle) = match (erloes, satz) {
            (true, 19) => (Some(&self.ust_19), "ust_19"),
            (true, 7) => (self.ust_7.as_ref(), "ust_7"),
            (false, 19) => (Some(&self.vorsteuer_19), "vorsteuer_19"),
            (false, 7) => (self.vorsteuer_7.as_ref(), "vorsteuer_7"),
            _ => return Err(t!("Steuersatz {satz} % – möglich sind 19, 7 oder keine", "VAT rate {satz}% – only 19, 7 or none are possible")),
        };
        let art = if erloes { t!("Umsatzsteuer", "VAT") } else { t!("Vorsteuer", "input VAT (Vorsteuer)") };
        konto
            .map(String::as_str)
            .ok_or_else(|| {
                t!(
                    "für {satz} % {art} fehlt das Konto `{rolle}` in belegbar.toml ([konten])",
                    "{satz}% {art} needs the account `{rolle}` in belegbar.toml ([konten])"
                )
            })
    }
}

impl Default for Konten {
    fn default() -> Self {
        Konten {
            bank: "Assets:Bank".into(),
            vorsteuer_19: "Assets:Vorsteuer:Satz19".into(),
            vorsteuer_7: None,
            ust_19: "Liabilities:Umsatzsteuer:Satz19".into(),
            ust_7: None,
            ust_forderung: "Assets:Forderungen:Umsatzsteuer".into(),
            ust_verbindlichkeit: "Liabilities:Verbindlichkeiten:Umsatzsteuer".into(),
            ungeklaert: "Expenses:Ungeklaert".into(),
            gesellschafter_verrechnung: "Liabilities:Gesellschafter:Verrechnung".into(),
        }
    }
}

/// Richtung einer Bankbewegung aus Sicht des Bankkontos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Richtung {
    /// Gutschrift (Betrag positiv)
    Eingang,
    /// Belastung (Betrag negativ)
    Ausgang,
}

/// Eine Buchungsregel, wie sie in `belegbar.toml` als `[[regel]]` steht.
/// Kompiliert und angewandt wird sie in `belegbar-import`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegelDef {
    /// Bezeichnung für Fehlermeldungen
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Text der Bewegung enthält mindestens einen dieser Begriffe (Groß-/Kleinschreibung zählt)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enthaelt: Vec<String>,
    /// nur Eingänge oder nur Ausgänge
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub richtung: Option<Richtung>,
    /// Gegenpartei (erste Zeile des Verwendungszwecks) beginnt mit diesem Text
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gegenpartei: Option<String>,
    /// Regulärer Ausdruck, der auf den Text passen muss; Gruppen als `{1}`, `{2}`, … verfügbar
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// Payee der Buchung (Vorlage)
    pub payee: String,
    /// Buchungstext (Vorlage)
    pub text: String,
    /// Gegenkonto (bei `vorsteuer` das Nettokonto)
    pub konto: String,
    /// Steuersatz der enthaltenen Vorsteuer; derzeit nur 19
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vorsteuer: Option<u32>,
    /// Enthaltene Steuer, 19 oder 7: Umsatzsteuer bei Erlöskonten (`Income:…`), sonst Vorsteuer.
    /// Statt `vorsteuer`, wenn es um 7 % oder um Einnahmen geht.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ust_satz: Option<u32>,
    /// Metadaten mit festem Wert (Vorlage)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, String>,
    /// Metadaten aus dem Text: Wert ist die erste Gruppe (sonst der ganze Treffer) des Ausdrucks;
    /// passt er nicht, entfällt das Metadatum.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta_regex: BTreeMap<String, String>,
    /// `false`: Buchungen dieser Regel brauchen keinen Beleg (z. B. Bankentgelte, die der Kontoauszug
    /// belegt, USt-Erstattungen, Beiträge per Bescheid) – sie fehlen in „Buchungen ohne Beleg"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beleg_noetig: Option<bool>,
}

impl Konfig {
    /// Liest `belegbar.toml` im Datenverzeichnis. Fehlt die Datei, gelten Standardwerte
    /// (Firmenname = Name des Verzeichnisses, keine Regeln).
    pub fn laden(daten: &Path) -> Result<Konfig, Text> {
        let mut k = Konfig::laden_ohne_lokal(daten)?;
        if let Some(l) = crate::git::GitLokal::laden(daten)? {
            k.git.lokal_anwenden(&l);
        }
        Ok(k)
    }

    /// Nur `belegbar.toml`, ohne die lokalen Einstellungen der Arbeitskopie
    /// (`<git-dir>/belegbar-lokal.toml`).
    pub fn laden_ohne_lokal(daten: &Path) -> Result<Konfig, Text> {
        let pfad = daten.join(DATEINAME);
        match std::fs::read_to_string(&pfad) {
            Ok(text) => Konfig::aus_text(&text).map_err(|e| Text::beide(|| format!("{}: {e}", pfad.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let name = daten
                    .canonicalize()
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                    .unwrap_or_default();
                Ok(Konfig { firma: Firma { name, finanzamt: standard_finanzamt(), ..Firma::default() }, ..Konfig::default() })
            }
            Err(e) => Err(Text::roh(format!("{}: {e}", pfad.display()))),
        }
    }

    pub fn aus_text(text: &str) -> Result<Konfig, Text> {
        let k: Konfig = Text::toml_lesen(text)?;
        for (i, r) in k.regeln.iter().enumerate() {
            if let Some(v) = r.vorsteuer
                && v != 19
            {
                return Err(t!("Regel {}: vorsteuer = {v} – unterstützt wird nur 19", "rule {}: vorsteuer = {v} – only 19 is supported", r.bezeichnung(i)));
            }
            match r.ust_satz {
                Some(_) if r.vorsteuer.is_some() => {
                    return Err(t!(
                        "Regel {}: entweder `vorsteuer` oder `ust_satz`, nicht beides",
                        "rule {}: use either `vorsteuer` or `ust_satz`, not both",
                        r.bezeichnung(i)
                    ));
                }
                Some(v) if v != 19 && v != 7 => {
                    return Err(t!("Regel {}: ust_satz = {v} – möglich sind 19 und 7", "rule {}: ust_satz = {v} – only 19 and 7 are possible", r.bezeichnung(i)));
                }
                _ => {}
            }
        }
        if let Some(i) = &k.import.iban
            && !iban_gueltig(i)
        {
            return Err(t!("[import] iban: „{i}\" ist keine gültige IBAN", "[import] iban: “{i}” is not a valid IBAN"));
        }
        for f in &k.import.csv {
            f.pruefen().map_err(|e| t!("[[import.csv]] „{}\": {e}", "[[import.csv]] “{}”: {e}", f.name))?;
        }
        Ok(k)
    }
}

impl CsvFormat {
    /// Schlüssel und Werte, wie sie unter `[[import.csv]]` stehen
    pub fn als_toml(&self) -> String {
        toml::to_string(self).expect("CSV-Format serialisierbar")
    }

    /// Alle benutzten Spalten
    pub fn spalten(&self) -> Vec<&str> {
        let einzeln = [
            &self.valuta, &self.betrag, &self.soll, &self.haben, &self.soll_haben, &self.saldo, &self.gegenpartei, &self.zahler,
            &self.empfaenger, &self.vorgang, &self.referenz, &self.waehrung, &self.status, &self.konto,
        ];
        let mut v = vec![self.datum.as_str()];
        v.extend(einzeln.into_iter().filter_map(|s| s.as_deref()));
        v.extend(self.zweck.iter().map(String::as_str));
        v
    }

    /// Vollständig und widerspruchsfrei?
    pub fn pruefen(&self) -> Result<(), Text> {
        if !matches!(self.trennzeichen.as_str(), ";" | "," | "|" | "\t") {
            return Err(t!("Trennzeichen muss ; , | oder Tabulator sein", "the separator must be ; , | or a tab"));
        }
        if self.kopf.iter().filter(|k| !k.trim().is_empty()).count() < 2 {
            return Err(t!("die Kopfzeile fehlt", "the header row is missing"));
        }
        if self.datum.is_empty() {
            return Err(t!("die Spalte mit dem Buchungsdatum fehlt", "the column with the booking date is missing"));
        }
        match (&self.betrag, &self.soll, &self.haben) {
            (Some(_), None, None) => {}
            (None, Some(_), Some(_)) if self.soll_haben.is_none() => {}
            _ => {
                return Err(t!(
                    "entweder eine Spalte mit dem Betrag oder je eine für Soll und Haben angeben",
                    "choose either one column with the amount or one each for debit and credit"
                ));
            }
        }
        if self.gegenpartei.is_some() && (self.zahler.is_some() || self.empfaenger.is_some()) {
            return Err(t!("entweder `gegenpartei` oder `zahler` und `empfaenger`", "use either `gegenpartei`, or `zahler` and `empfaenger`"));
        }
        let mut geld: Vec<&str> = [&self.betrag, &self.soll, &self.haben, &self.saldo].into_iter().filter_map(|s| s.as_deref()).collect();
        geld.push(&self.datum);
        geld.sort();
        if geld.windows(2).any(|w| w[0] == w[1]) {
            return Err(t!("dieselbe Spalte ist zweimal zugeordnet", "the same column is used twice"));
        }
        Ok(())
    }
}

impl RegelDef {
    /// Name der Regel oder „#<n>" (1-basiert) für Fehlermeldungen.
    pub fn bezeichnung(&self, index: usize) -> Text {
        match &self.name {
            Some(n) => t!("„{n}\"", "“{n}”"),
            None => Text::roh(format!("#{}", index + 1)),
        }
    }
}

/// Woher das Datenverzeichnis stammt (für Meldungen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Herkunft {
    Argument,
    Umgebung,
    Suche,
}

/// Bestimmt das Datenverzeichnis: `explizit` (`--daten`), sonst `$BELEGBAR_DATEN`, sonst
/// das erste Verzeichnis ab `start` aufwärts mit `belegbar.toml`, ersatzweise mit `main.beancount`.
pub fn daten_finden(explizit: Option<&Path>, umgebung: Option<&str>, start: &Path) -> Result<(PathBuf, Herkunft), Text> {
    let pruefen = |p: PathBuf, h: Herkunft| {
        if p.join(HAUPTDATEI).is_file() {
            Ok((p, h))
        } else {
            Err(t!("{}: kein {HAUPTDATEI} gefunden", "{}: no {HAUPTDATEI} found", p.display()))
        }
    };
    if let Some(p) = explizit {
        return pruefen(p.to_path_buf(), Herkunft::Argument);
    }
    if let Some(u) = umgebung.filter(|u| !u.trim().is_empty()) {
        return pruefen(PathBuf::from(u), Herkunft::Umgebung);
    }
    for datei in [DATEINAME, HAUPTDATEI] {
        if let Some(d) = start.ancestors().find(|d| d.join(datei).is_file()) {
            return pruefen(d.to_path_buf(), Herkunft::Suche);
        }
    }
    Err(t!(
        "kein Datenverzeichnis gefunden – `--daten <verzeichnis>` angeben, {UMGEBUNG} setzen oder in einem \
         Verzeichnis mit {DATEINAME} bzw. {HAUPTDATEI} ausführen",
        "no data folder found – use `--daten <folder>`, set {UMGEBUNG}, or run this in a folder with {DATEINAME} or {HAUPTDATEI}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standardwerte_und_regeln() {
        let k = Konfig::aus_text(
            r#"
[firma]
name = "Beispiel GmbH"

[konten]
bank = "Assets:Bank:Giro"

[[regel]]
enthaelt = ["Kontoführung"]
payee = "Bank"
text = "Kontoführung {monat}"
konto = "Expenses:Bankgebuehren"
"#,
        )
        .unwrap();
        assert_eq!(k.firma.anzeigename(), "Beispiel GmbH");
        assert_eq!(k.firma.finanzamt, "Finanzamt");
        assert_eq!(k.konten.bank, "Assets:Bank:Giro");
        assert_eq!(k.konten.ungeklaert, "Expenses:Ungeklaert");
        assert_eq!(k.regeln.len(), 1);
        assert_eq!(k.git, crate::git::GitKonfig::default());
        let g = Konfig::aus_text("[git]\nauto_push = true\ndeploy_key = \"~/.ssh/k\"\nbranch = \"main\"").unwrap().git;
        assert!(g.auto_push);
        assert_eq!(g.deploy_key.as_deref(), Some("~/.ssh/k"));
        assert_eq!(g.remote(), "origin");
        assert!(Konfig::aus_text("[git]\npush = true").is_err());
        assert!(Konfig::aus_text("[firma]\nnamen = \"x\"").is_err());
        let e = Konfig::aus_text("[[regel]]\npayee = \"a\"\ntext = \"b\"\nkonto = \"c\"\nvorsteuer = 7").unwrap_err();
        assert!(e.contains("nur 19"), "{e}");
        assert_eq!(k.belege, BelegeKonfig { tage_vorher: 10, tage_nachher: 30 });
        assert_eq!(k.konten.gesellschafter_verrechnung, "Liabilities:Gesellschafter:Verrechnung");
        assert!(k.fristen.ustva);
    }

    #[test]
    fn import_iban_und_csv() {
        assert!(iban_gueltig("DE02 1203 0000 0000 2020 51") && iban_gueltig("de02120300000000202051"));
        assert!(!iban_gueltig("DE03120300000000202051") && !iban_gueltig("DE0212030000000020205") && !iban_gueltig("ÄÖ02"));
        let k = Konfig::aus_text("[import]\niban = \"DE02 1203 0000 0000 2020 51\"\n\n[[import.csv]]\nname = \"B\"\nkopf = [\"Datum\", \"Betrag\"]\ntrennzeichen = \";\"\ndatumsformat = \"JJJJ-MM-TT\"\ndatum = \"Datum\"\nbetrag = \"Betrag\"").unwrap();
        assert_eq!((k.import.csv[0].datumsformat, k.import.csv[0].dezimal), (Datumsformat::Iso, Dezimal::Komma));
        assert!(Konfig::aus_text("[import]\niban = \"DE00\"").unwrap_err().contains("keine gültige IBAN"));
        let e = Konfig::aus_text("[[import.csv]]\nname = \"B\"\nkopf = [\"Datum\", \"Soll\"]\ntrennzeichen = \";\"\ndatum = \"Datum\"\nsoll = \"Soll\"").unwrap_err();
        assert!(e.contains("Soll und Haben"), "{e}");
        assert!(Konfig::aus_text("[import]\nibann = \"x\"").is_err());
    }

    #[test]
    fn steuerkonten_nach_kontoart() {
        let mut k = Konten::default();
        assert_eq!(k.steuerkonto("Expenses:X", 19), Ok("Assets:Vorsteuer:Satz19"));
        assert_eq!(k.steuerkonto("Income:X", 19), Ok("Liabilities:Umsatzsteuer:Satz19"));
        assert!(k.steuerkonto("Expenses:X", 7).unwrap_err().contains("vorsteuer_7"));
        assert!(k.steuerkonto("Income:X", 7).unwrap_err().contains("ust_7"));
        assert!(k.steuerkonto("Equity:X", 19).is_err() && k.steuerkonto("Expenses:X", 16).is_err());
        k.ust_7 = Some("Liabilities:U7".into());
        assert_eq!(k.steuerkonto("Income:X", 7), Ok("Liabilities:U7"));
        let regel = |z: &str| Konfig::aus_text(&format!("[[regel]]\npayee = \"a\"\ntext = \"b\"\nkonto = \"c\"\n{z}"));
        assert_eq!(regel("ust_satz = 7").unwrap().regeln[0].ust_satz, Some(7));
        assert!(regel("ust_satz = 16").is_err() && regel("ust_satz = 19\nvorsteuer = 19").is_err());
    }

    #[test]
    fn fristen_und_belege() {
        let k = Konfig::aus_text(
            r#"
[belege]
tage_vorher = 5

[fristen]
vorlauf_tage = 7
termine = [
  { datum = 2027-05-31, titel = "Jahresabschluss" },
  { datum = "2027-07-31", titel = "Steuererklärungen", vorlauf_tage = 14 },
]

[[regel]]
payee = "Bank"
text = "Kontoführung"
konto = "Expenses:Bankgebuehren"
beleg_noetig = false
"#,
        )
        .unwrap();
        assert_eq!(k.belege.tage_vorher, 5);
        assert_eq!(k.belege.tage_nachher, 30);
        assert_eq!(k.fristen.vorlauf_tage, 7);
        assert_eq!(k.fristen.termine[0].datum, chrono::NaiveDate::from_ymd_opt(2027, 5, 31).unwrap());
        assert_eq!(k.fristen.termine[1].vorlauf_tage, Some(14));
        assert_eq!(k.regeln[0].beleg_noetig, Some(false));
        assert!(Konfig::aus_text("[fristen]\ntermine = [{ datum = 2027-13-01, titel = \"x\" }]").is_err());
        assert!(Konfig::aus_text("[fristen]\ntermine = [{ datum = \"31.05.2027\", titel = \"x\" }]").is_err());
        assert!(Konfig::aus_text("[belege]\nfenster = 3").is_err());
    }

    #[test]
    fn datenverzeichnis_suchen() {
        let tmp = std::env::temp_dir().join(format!("belegbar-suche-{}", std::process::id()));
        let unter = tmp.join("a/b");
        std::fs::create_dir_all(&unter).unwrap();
        std::fs::write(tmp.join(HAUPTDATEI), "").unwrap();
        assert_eq!(daten_finden(None, None, &unter).unwrap(), (tmp.clone(), Herkunft::Suche));
        // belegbar.toml weiter oben hat Vorrang vor main.beancount weiter unten
        std::fs::write(tmp.join("a").join(HAUPTDATEI), "").unwrap();
        assert_eq!(daten_finden(None, None, &unter).unwrap().0, tmp.join("a"));
        std::fs::write(tmp.join(DATEINAME), "").unwrap();
        assert_eq!(daten_finden(None, None, &unter).unwrap().0, tmp);
        assert_eq!(daten_finden(None, Some(tmp.to_str().unwrap()), &unter).unwrap(), (tmp.clone(), Herkunft::Umgebung));
        assert_eq!(daten_finden(Some(&tmp), Some("/gibt/es/nicht"), &unter).unwrap().1, Herkunft::Argument);
        assert!(daten_finden(Some(&unter), None, &unter).is_err());
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
