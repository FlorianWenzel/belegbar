//! „Wofür war das?" – ungeklärte Buchungen klären, Klärungen ändern und zurücknehmen (REST, MCP, CLI).
//!
//! Aufbau und Vorrang: siehe [`belegbar_core::klaerung`]. [`planen`] stellt alle Änderungen zusammen,
//! ohne zu schreiben; daraus entsteht die Vorschau oder – zusammen mit einer Belegzuordnung, wenn gewünscht –
//! genau ein Schreibvorgang über [`crate::belege::anwenden`]. Geschrieben wird je nach Eingabe:
//!
//! - die Journaldatei der Buchung (nur deren Zeilen),
//! - `journal/<jahr>/klaerungen.toml`, damit ein erneuter Import dasselbe ergibt,
//! - `journal/<jahr>/belege.beancount`, wenn schon Belege an der Buchung hängen (Konto der Direktive),
//! - `konten.beancount` bei einem neuen Konto,
//! - `belegbar.toml` bei „immer so".

use crate::belege::{self, Aenderungen, anwenden, fehlerfrei, kurz, lesen, sauber, vorher_holen};
use crate::dienste::{self, DienstFehler, Ergebnis, Versioniert, komma};
use belegbar_core::belege::{self as ablage, Begleit, relativ};
use belegbar_core::klaerung::{self, Klaerung, Neu, Posten, ist_ungeklaert};
use belegbar_core::konfig::{DATEINAME, RegelDef, Richtung};
use belegbar_core::sprache::{Eur, Tag};
use belegbar_core::{Buchung, Direktive, Flag, Konfig, Ledger, Text, geld, konto_passt, t, ustva, ustva::quote};
use belegbar_import::regeln::{self, Regelwerk};
use belegbar_import::render::BANK_ZEICHEN;
use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const KONTENPLAN: &str = "konten.beancount";

// ---------------------------------------------------------------- Eingaben und Ergebnisse

/// Aufwandskonto, das beim Klären angelegt wird
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeuesKonto {
    pub name: String,
    /// SKR04-Nummer, nur wenn der Nutzer sie nennt
    #[serde(default)]
    pub skr04: Option<String>,
}

/// Antwort auf „Wofür war das?". Genau eines von `konto`, `neues_konto`, `bestaetigen` und
/// `zuruecksetzen`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Angaben {
    /// Konto: Kontoname, eindeutige SKR04-Nummer oder eindeutiger Name laut Kontenplan
    pub konto: Option<String>,
    pub neues_konto: Option<NeuesKonto>,
    /// 19, 7 oder 0/leer (keine); als Zahl oder String
    #[serde(deserialize_with = "satz_lesen")]
    pub ust_satz: Option<Decimal>,
    /// Buchungstext; leer: bleibt
    pub text: Option<String>,
    /// Zuordnung für diesen Empfänger dauerhaft übernehmen (Buchungsregel)
    pub immer: bool,
    /// Anfang des Banktextes, an dem der Empfänger erkannt wird; leer: wie in [`Auskunft::empfaenger`]
    pub muster: Option<String>,
    /// weitere ungeklärte Buchungen desselben Empfängers (Schlüssel)
    pub auch: Vec<String>,
    /// Änderung in einem schon verbuchten UStVA-Quartal ist gewollt
    pub nachtrag_ok: bool,
    /// „Passt so": Konto stimmt, nur das Flag `!` entfernen
    pub bestaetigen: bool,
    /// wieder auf ungeklärt setzen
    pub zuruecksetzen: bool,
}

fn satz_lesen<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Decimal>, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) if s.trim().is_empty() => Ok(None),
        serde_json::Value::String(s) => s.trim().parse().map(Some).map_err(serde::de::Error::custom),
        v => v.to_string().parse().map(Some).map_err(serde::de::Error::custom),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PostenDto {
    pub konto: String,
    /// Name laut Kontenplan (deutsch); das Sammelkonto heißt „Ungeklärt"
    pub name: Text,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
    /// Posten auf einem Umsatzsteuer-/Vorsteuerkonto
    pub steuer: bool,
}

/// Eine Buchung, wie sie nach dem Speichern aussieht
#[derive(Debug, Clone, Serialize)]
pub struct Geplant {
    pub buchung: String,
    pub datum: NaiveDate,
    pub payee: String,
    pub text: String,
    /// Betrag laut Bank
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
    pub ungeklaert: bool,
    pub posten: Vec<PostenDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Vorschau {
    /// die Buchung selbst, dann die aus `auch`
    pub buchungen: Vec<Geplant>,
    /// Konto, das angelegt wird
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neues_konto: Option<String>,
    /// Text, an dem der Empfänger künftig erkannt wird (bei `immer`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muster: Option<String>,
    /// warum „immer so" nicht geht; Speichern wird damit abgelehnt
    #[serde(skip_serializing_if = "Option::is_none")]
    pub immer_fehler: Option<Text>,
    /// schon verbuchte UStVA-Quartale, deren Steuer sich ändert; Speichern verlangt `nachtrag_ok`
    pub nachtrag: Vec<String>,
    pub hinweise: Vec<Text>,
}

#[derive(Debug, Serialize)]
pub struct Geklaert {
    #[serde(flatten)]
    pub vorschau: Vorschau,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

// ---------------------------------------------------------------- Auskunft für den Dialog

#[derive(Debug, Serialize)]
pub struct KontoDto {
    pub konto: String,
    pub name: String,
    pub skr04: Option<String>,
    /// `true`: passt zur Richtung (Ausgabe → Aufwand, Einnahme → Erlöse); sonst „Weitere"
    pub passend: bool,
    /// Erlöskonto mit festem Steuersatz: nur dieser ist möglich
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ust_fest: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct KontoVorschlag {
    pub konto: String,
    pub grund: Text,
}

/// Woher die Vorbelegung des Steuersatzes kommt
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UstQuelle {
    Beleg,
    Buchung,
}

#[derive(Debug, Serialize)]
pub struct Auskunft {
    pub buchung: String,
    pub datum: NaiveDate,
    pub payee: String,
    pub text: String,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
    pub ungeklaert: bool,
    /// „Passt so" genügt: Flag `!`, aber schon auf einem richtigen Konto
    pub bestaetigbar: bool,
    pub posten: Vec<PostenDto>,
    /// bisheriges Konto (`null`: ungeklärt oder aufgeteilt)
    pub konto: Option<String>,
    /// auf mehrere Konten aufgeteilt; ein neues Konto ersetzt die Aufteilung
    pub aufgeteilt: bool,
    pub text_aenderbar: bool,
    /// Vorbelegung: `"19"`, `"7"` oder `"0"`
    pub ust_satz: String,
    /// `null`: unbekannt, deshalb „keine"
    pub ust_quelle: Option<UstQuelle>,
    /// Es hängt ein Beleg an der Buchung bzw. wird gerade zugeordnet
    pub beleg: bool,
    pub konten: Vec<KontoDto>,
    pub vorschlaege: Vec<KontoVorschlag>,
    /// Text, an dem der Empfänger wiedererkannt wird; `null`, wenn es keinen brauchbaren gibt
    pub empfaenger: Option<String>,
    /// warum „immer so" nicht angeboten wird
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empfaenger_grund: Option<Text>,
    /// andere ungeklärte Buchungen desselben Empfängers
    pub gleiche: Vec<Gleiche>,
}

#[derive(Debug, Serialize)]
pub struct Gleiche {
    pub buchung: String,
    pub datum: NaiveDate,
    pub text: String,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
}

fn kontoname(l: &Ledger, konto: &str) -> String {
    let name = l.konten.get(konto).and_then(|(_, m)| m.get("name")).filter(|n| !n.trim().is_empty());
    name.cloned().unwrap_or_else(|| konto.split_once(':').map_or(konto, |(_, r)| r).replace(':', " · "))
}

fn ist_steuerkonto(k: &Konfig, konto: &str) -> bool {
    k.konten.steuerkonten().iter().any(|s| konto_passt(konto, s))
}

fn posten_dto(l: &Ledger, k: &Konfig, posten: &[Posten]) -> Vec<PostenDto> {
    let dto = |p: &Posten| PostenDto {
        konto: p.konto.clone(),
        name: if p.konto == k.konten.ungeklaert { t!("Ungeklärt", "Unexplained") } else { Text::roh(kontoname(l, &p.konto)) },
        betrag: p.betrag,
        steuer: ist_steuerkonto(k, &p.konto),
    };
    posten.iter().map(dto).collect()
}

/// Postings ohne das Bankkonto
fn gegenposten(b: &Buchung, bank: &str) -> Vec<Posten> {
    let gegen = b.postings.iter().filter(|p| !konto_passt(&p.konto, bank));
    gegen.map(|p| Posten { konto: p.konto.clone(), betrag: p.betrag.unwrap_or_default() }).collect()
}

/// Buchungen von Belegbar selbst (UStVA-Abschluss, Auslagen) und ohne Bankbewegung lassen sich nicht klären.
fn klaerbar(b: &Buchung, bank: &str) -> Result<(), Text> {
    if b.meta.contains_key("ustva_abschluss") || b.meta.contains_key("auslage") {
        Err(t!("diese Buchung hat Belegbar selbst erzeugt", "Belegbar created this transaction itself"))
    } else if b.betrag(bank).is_zero() {
        Err(t!(
            "die Buchung bewegt das Bankkonto nicht – bitte direkt im Journal ändern",
            "this transaction doesn’t touch the bank account – please change it in the journal"
        ))
    } else if gegenposten(b, bank).is_empty() {
        Err(t!("die Buchung hat kein Gegenkonto", "the transaction has no other account besides the bank account"))
    } else if !b.meta.contains_key("bank") && gegenposten(b, bank).len() > 2 {
        Err(t!(
            "diese Buchung ist von Hand auf mehrere Konten verteilt – bitte direkt im Journal ändern",
            "this transaction was split across several accounts by hand – please change it in the journal"
        ))
    } else {
        Ok(())
    }
}

/// Lässt sich die Buchung im Dialog klären bzw. ändern?
pub fn aenderbar(b: &Buchung, k: &Konfig) -> bool {
    klaerbar(b, &k.konten.bank).is_ok()
}

fn finden<'a>(alle: &'a [(String, &'a Buchung)], schluessel: &str) -> Ergebnis<&'a Buchung> {
    alle.iter()
        .find(|(s, _)| s == schluessel)
        .map(|(_, b)| *b)
        .ok_or_else(|| DienstFehler::unbekannt(t!("keine Buchung mit dem Schlüssel {schluessel}", "no transaction with the key {schluessel}")))
}

// ---------------------------------------------------------------- Empfänger

/// Wörter, die niemanden bezeichnen: Zahlungsdienste (dahinter stehen wechselnde Händler), Vorgänge der
/// Bank und Rechtsformen.
const ALLGEMEIN: &[&str] = &[
    "paypal", "klarna", "stripe", "sumup", "mollie", "adyen", "zettle", "izettle", "payone", "unzer", "visa", "mastercard", "maestro",
    "girocard", "amazon", "payments", "payment", "ebay", "google", "apple", "pay", "europe", "sarl", "cie", "sca", "gmbh", "mbh", "ag", "ug",
    "kg", "ohg", "gbr", "ev", "se", "co", "ltd", "inc", "haftungsbeschraenkt", "sepa", "lastschrift", "lastschrifteinzug", "ueberweisung",
    "gutschrift", "dauerauftrag", "kartenzahlung", "echtzeitueberweisung", "eingang", "ausgang", "zahlung", "rechnung", "bestellung", "von",
    "an", "der", "die", "das", "und", "fuer", "firma", "herr", "frau", "et", "via", "bank",
];

/// Prüft, ob `muster` einen Empfänger eindeutig genug bezeichnet.
fn muster_pruefen(muster: &str) -> Result<(), Text> {
    if muster.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
        return Err(t!("„{muster}\" ist zu kurz, um den Empfänger sicher wiederzuerkennen", "“{muster}” is too short to recognise the payee reliably"));
    }
    let woerter = ablage::slug(muster);
    let eigen = woerter.split('-').any(|w| w.len() >= 3 && w.chars().any(|c| c.is_ascii_alphabetic()) && !ALLGEMEIN.contains(&w));
    if !eigen {
        return Err(t!("„{muster}\" ist zu allgemein: Dahinter können verschiedene Empfänger stecken", "“{muster}” is too general: it could be different payees"));
    }
    Ok(())
}

/// Text, an dem der Empfänger wiedererkannt wird: der Payee, sofern der Banktext mit ihm beginnt, ohne
/// wechselnde Teile am Ende (Nummern, „via …").
fn empfaenger(b: &Buchung, bank: &str) -> Result<String, Text> {
    let gegenpartei = voller_empfaenger(b, bank).ok_or_else(empfaenger_unklar)?;
    let stabil: Vec<&str> = gegenpartei
        .split(' ')
        .take_while(|w| *w != "via" && w.chars().filter(char::is_ascii_digit).count() < 4)
        .collect();
    let m = stabil.join(" ").trim().to_string();
    muster_pruefen(&m)?;
    Ok(m)
}

fn empfaenger_unklar() -> Text {
    t!("Der Banktext nennt den Empfänger nicht eindeutig", "The bank’s text doesn’t clearly name the payee")
}

/// Gegenpartei laut Bank, wenn sie sich aus der Buchung ergibt
fn voller_empfaenger(b: &Buchung, bank: &str) -> Option<String> {
    let bw = regeln::bewegung_aus(b, bank)?;
    (!bw.zeilen.is_empty() && bw.gegenpartei() == b.payee).then(|| b.payee.clone())
}

fn richtung(b: &Buchung, bank: &str) -> Richtung {
    if b.betrag(bank) > Decimal::ZERO { Richtung::Eingang } else { Richtung::Ausgang }
}

/// Würde die Zuordnung „immer so" mit diesem Text auf die Buchung passen?
fn trifft(b: &Buchung, muster: &str, r: Richtung, bank: &str) -> bool {
    b.meta.get("bank").is_some_and(|t| t.starts_with(muster)) && !b.betrag(bank).is_zero() && richtung(b, bank) == r
}

// ---------------------------------------------------------------- Auskunft

/// Alles, was der Dialog „Wofür war das?" braucht. `beleg`: Beleg im Eingang, der gerade zugeordnet wird.
pub fn auskunft(root: &Path, schluessel: &str, beleg: Option<&str>) -> Ergebnis<Auskunft> {
    let k = dienste::konfig(root)?;
    let l = dienste::laden(root);
    let bank = &k.konten.bank;
    let alle = ablage::schluessel_alle(&l, bank);
    let b = finden(&alle, schluessel)?;
    let gegen = gegenposten(b, bank);
    let netto: Vec<&Posten> = gegen.iter().filter(|p| !ist_steuerkonto(&k, &p.konto)).collect();
    let steuer: Vec<&Posten> = gegen.iter().filter(|p| ist_steuerkonto(&k, &p.konto)).collect();
    let sammel = klaerung::auf_sammelkonto(b, &k);
    let r = richtung(b, bank);

    let beleg_daten = match beleg {
        Some(d) => Some(belege::im_eingang(root, d)?.daten),
        None => verknuepfter_beleg(root, &l, &k, schluessel),
    };
    let satz_beleg = beleg_daten.as_ref().and_then(|d| d.ust_satz).and_then(satz_bekannt);
    let satz_buchung = (!sammel).then(|| match steuer.as_slice() {
        [] => 0,
        [s, ..] if [&k.konten.vorsteuer_7, &k.konten.ust_7].into_iter().flatten().any(|x| konto_passt(&s.konto, x)) => 7,
        _ => 19,
    });
    let (satz, quelle) = match (beleg.and(satz_beleg), satz_buchung, satz_beleg) {
        (Some(s), _, _) => (s, Some(UstQuelle::Beleg)),
        (None, Some(s), _) => (s, Some(UstQuelle::Buchung)),
        (None, None, Some(s)) => (s, Some(UstQuelle::Beleg)),
        _ => (0, None),
    };

    let (muster, grund) = match empfaenger(b, bank) {
        Ok(m) => (Some(m), None),
        Err(e) => (None, Some(e)),
    };
    let gleiche = alle
        .iter()
        .filter(|(s, x)| s != schluessel && klaerung::auf_sammelkonto(x, &k) && aenderbar(x, &k))
        .filter(|(_, x)| muster.as_ref().is_some_and(|m| trifft(x, m, r, bank)))
        .map(|(s, x)| Gleiche { buchung: s.clone(), datum: x.datum, text: x.text.clone(), betrag: x.betrag(bank) })
        .collect();
    let konten = auswahlkonten(&l, &k, b.datum, r);
    Ok(Auskunft {
        buchung: schluessel.into(),
        datum: b.datum,
        payee: b.payee.clone(),
        text: b.text.clone(),
        betrag: ablage::zahlbetrag(b, bank),
        ungeklaert: ist_ungeklaert(b, &k),
        bestaetigbar: b.flag == Flag::Pruefen && !sammel,
        posten: posten_dto(&l, &k, &gegen),
        konto: if sammel || netto.len() != 1 { None } else { Some(netto[0].konto.clone()) },
        aufgeteilt: netto.len() > 1 || steuer.len() > 1,
        text_aenderbar: b.meta.contains_key("bank"),
        ust_satz: satz.to_string(),
        ust_quelle: quelle,
        beleg: beleg_daten.is_some(),
        vorschlaege: konto_vorschlaege(&alle, b, muster.as_deref(), &k, &konten),
        konten,
        empfaenger: muster,
        empfaenger_grund: grund,
        gleiche,
    })
}

fn satz_bekannt(s: Decimal) -> Option<u32> {
    [0u32, 7, 19].into_iter().find(|x| Decimal::from(*x) == s)
}

/// Daten des (ersten) Belegs, der schon an der Buchung hängt
fn verknuepfter_beleg(root: &Path, l: &Ledger, k: &Konfig, schluessel: &str) -> Option<Begleit> {
    let z = ablage::zuordnung(root, l, &k.konten.bank);
    let datei = z.belege.get(schluessel)?.first()?;
    Some(Begleit::lesen(&root.join(ablage::begleit_pfad(datei))).unwrap_or_default())
}

/// Konten zur Auswahl: erst die zur Richtung passenden, dann „Weitere". Bank-, Steuer- und Sammelkonto
/// fehlen – auf sie bucht Belegbar selbst.
fn auswahlkonten(l: &Ledger, k: &Konfig, datum: NaiveDate, r: Richtung) -> Vec<KontoDto> {
    let wurzel = if r == Richtung::Eingang { "Income" } else { "Expenses" };
    let mut v: Vec<KontoDto> = l
        .konten
        .iter()
        .filter(|(n, (ab, _))| *ab <= datum && zielkonto_pruefen(k, n).is_ok())
        .map(|(n, (_, m))| KontoDto {
            konto: n.clone(),
            name: kontoname(l, n),
            skr04: m.get("skr04").cloned(),
            passend: konto_passt(n, wurzel),
            ust_fest: n.starts_with("Income:").then(|| m.get("ust")).flatten().map(|u| match u.trim() {
                "19" => "19".into(),
                "7" => "7".into(),
                _ => "0".into(),
            }),
        })
        .collect();
    v.sort_by_key(|a| (!a.passend, a.name.to_lowercase()));
    v
}

/// Konten, die bei diesem Empfänger zuletzt verwendet wurden (neueste zuerst, höchstens 3).
fn konto_vorschlaege(alle: &[(String, &Buchung)], b: &Buchung, muster: Option<&str>, k: &Konfig, konten: &[KontoDto]) -> Vec<KontoVorschlag> {
    let bank = &k.konten.bank;
    let r = richtung(b, bank);
    let payee = b.payee.to_lowercase();
    let mut v: Vec<KontoVorschlag> = Vec::new();
    let mut frueher: Vec<&Buchung> = alle
        .iter()
        .map(|(_, x)| *x)
        .filter(|x| !std::ptr::eq(*x, b) && !ist_ungeklaert(x, k) && !x.betrag(bank).is_zero() && richtung(x, bank) == r)
        .filter(|x| (!payee.is_empty() && x.payee.to_lowercase() == payee) || muster.is_some_and(|m| trifft(x, m, r, bank)))
        .collect();
    frueher.sort_by_key(|x| std::cmp::Reverse(x.datum));
    for x in frueher {
        for p in gegenposten(x, bank).iter().filter(|p| !ist_steuerkonto(k, &p.konto)) {
            if v.len() < 3 && konten.iter().any(|c| c.konto == p.konto) && !v.iter().any(|y| y.konto == p.konto) {
                v.push(KontoVorschlag { konto: p.konto.clone(), grund: t!("zuletzt am {}", "last used on {}", Tag(x.datum)) });
            }
        }
    }
    v
}

// ---------------------------------------------------------------- Konto

fn zielkonto_pruefen(k: &Konfig, konto: &str) -> Result<(), Text> {
    if konto == k.konten.ungeklaert {
        Err(t!("das ist das Sammelkonto für Ungeklärtes – bitte ein richtiges Konto wählen", "that’s the account for everything unexplained – please choose a proper account"))
    } else if konto_passt(konto, &k.konten.bank) {
        Err(t!("{konto} ist das Bankkonto selbst", "{konto} is the bank account itself"))
    } else if ist_steuerkonto(k, konto) {
        Err(t!("{konto} ist ein Steuerkonto – die Steuer bucht Belegbar über den Steuersatz", "{konto} is a VAT account – Belegbar records the VAT using the VAT rate"))
    } else {
        Ok(())
    }
}

/// Kontoname, SKR04-Nummer oder Anzeigename → Kontoname
fn konto_aufloesen(l: &Ledger, angabe: &str) -> Ergebnis<String> {
    let angabe = angabe.trim();
    if l.konten.contains_key(angabe) {
        return Ok(angabe.into());
    }
    let mit = |feld: &str| -> Vec<&String> {
        l.konten.iter().filter(|(_, (_, m))| m.get(feld).is_some_and(|w| w.to_lowercase() == angabe.to_lowercase())).map(|(n, _)| n).collect()
    };
    for feld in ["skr04", "name"] {
        match mit(feld).as_slice() {
            [] => {}
            [n] => return Ok((*n).clone()),
            v => {
                let liste = v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
                return Err(DienstFehler::ungueltig(t!("„{angabe}\" ist nicht eindeutig: {liste}", "“{angabe}” could be more than one account: {liste}")));
            }
        }
    }
    Err(DienstFehler::ungueltig(t!("Konto {angabe} gibt es im Kontenplan nicht", "account {angabe} is not in the chart of accounts")))
}

/// Plant ein neues Aufwandskonto in `konten.beancount` und liefert seinen Kontonamen.
fn konto_anlegen(root: &Path, l: &mut Ledger, n: &NeuesKonto, datum: NaiveDate, a: &mut Aenderungen) -> Ergebnis<String> {
    let name = sauber(Some(n.name.clone())).ok_or_else(|| DienstFehler::ungueltig(t!("neues Konto: Name fehlt", "new account: the name is missing")))?.replace('"', "'");
    if name.chars().count() > 120 {
        return Err(DienstFehler::ungueltig(t!("neues Konto: Name ist zu lang (höchstens 120 Zeichen)", "new account: the name is too long (120 characters at most)")));
    }
    let skr04 = sauber(n.skr04.clone());
    if skr04.as_ref().is_some_and(|s| !(4..=8).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_digit())) {
        return Err(DienstFehler::ungueltig(t!("SKR04-Nummer: 4 bis 8 Ziffern, oder leer lassen", "SKR04 number: 4 to 8 digits, or leave it empty")));
    }
    for (konto, (_, m)) in &l.konten {
        let gleich = |feld: &str, w: &str| m.get(feld).is_some_and(|x| x.trim().to_lowercase() == w.to_lowercase());
        if gleich("name", &name) || skr04.as_ref().is_some_and(|s| gleich("skr04", s)) {
            return Err(DienstFehler::konflikt(t!("Dieses Konto gibt es schon: „{}\" ({konto})", "This account already exists: “{}” ({konto})", kontoname(l, konto))));
        }
    }
    let teil = klaerung::kontobestandteil(&name)
        .ok_or_else(|| DienstFehler::ungueltig(t!("neues Konto: Der Name braucht mindestens einen Buchstaben oder eine Ziffer", "new account: the name needs at least one letter or digit")))?;
    let belegt = |k: &str| l.konten.keys().any(|x| x.to_lowercase() == k.to_lowercase());
    let konto = std::iter::once(format!("Expenses:{teil}"))
        .chain((2..).map(|i| format!("Expenses:{teil}{i}")))
        .find(|k| !belegt(k))
        .expect("unendliche Folge");
    if !root.join(KONTENPLAN).is_file() || !l.eingebunden(&root.join(KONTENPLAN)) {
        return Err(DienstFehler::konflikt(t!(
            "{KONTENPLAN} fehlt oder ist nicht in main.beancount eingebunden – bitte das Konto von Hand anlegen",
            "{KONTENPLAN} is missing or not included in main.beancount – please add the account by hand"
        )));
    }
    // ab dem frühesten Datum des Kontenplans, damit das Konto auch für ältere Buchungen gilt
    let ab = l.konten.values().map(|(d, _)| *d).min().unwrap_or(datum).min(datum);
    let mut t = lesen(root, KONTENPLAN, a)?;
    if !t.is_empty() && !t.ends_with('\n') {
        t.push('\n');
    }
    t.push_str(&format!("{ab} open {konto:<42} EUR\n"));
    let mut meta = belegbar_core::Meta::new();
    if let Some(s) = skr04 {
        t.push_str(&format!("  skr04: {}\n", quote(&s)));
        meta.insert("skr04".into(), s);
    }
    t.push_str(&format!("  name: {}\n", quote(&name)));
    meta.insert("name".into(), name);
    a.insert(KONTENPLAN.into(), Some(t.into_bytes()));
    l.konten.insert(konto.clone(), (ab, meta));
    Ok(konto)
}

/// Gegenposten zu einem Bankbetrag auf `konto` mit `satz` % Steuer, mit allen Prüfungen.
fn posten_berechnen(l: &Ledger, k: &Konfig, konto: &str, satz: u32, betrag: Decimal, datum: NaiveDate, hinweise: &mut Vec<Text>) -> Ergebnis<Vec<Posten>> {
    let offen = |c: &str, was: &Text| match l.konten.get(c) {
        Some((ab, _)) if *ab <= datum => Ok(()),
        _ => Err(DienstFehler::konflikt(t!(
            "{was} {c} ist am {} nicht eröffnet – erst im Kontenplan anlegen",
            "{was} {c} is not open on {} – add it to the chart of accounts first",
            Tag(datum)
        ))),
    };
    offen(konto, &t!("Konto", "account"))?;
    zielkonto_pruefen(k, konto).map_err(DienstFehler::ungueltig)?;
    if konto.starts_with("Income:") {
        let name = kontoname(l, konto);
        let ust = l.konten.get(konto).and_then(|(_, m)| m.get("ust")).map(|u| u.trim().to_string());
        match ust.as_deref() {
            Some(u @ ("19" | "7")) if u != satz.to_string() => {
                return Err(DienstFehler::ungueltig(t!(
                    "„{name}\" ist ein Konto für Einnahmen mit {u} % Umsatzsteuer – bitte {u} % wählen oder ein anderes Konto",
                    "“{name}” is an account for income with {u}% VAT – please choose {u}% or another account"
                )));
            }
            Some("0" | "frei") if satz != 0 => {
                return Err(DienstFehler::ungueltig(t!(
                    "„{name}\" ist ein Konto für steuerfreie Einnahmen – bitte „keine\" wählen oder ein anderes Konto",
                    "“{name}” is an account for tax-free income – please choose “none” or another account"
                )));
            }
            Some("19" | "7" | "0" | "frei") => {}
            _ if satz != 0 => {
                return Err(DienstFehler::konflikt(t!(
                    "Für „{name}\" ist kein Steuersatz hinterlegt – im Kontenplan bei {konto} `ust: \"{satz}\"` ergänzen, sonst stimmt die UStVA nicht",
                    "“{name}” has no VAT rate – add `ust: \"{satz}\"` to {konto} in the chart of accounts, otherwise the VAT return (UStVA) will be wrong"
                )));
            }
            _ => {
                let h = t!(
                    "Für „{name}\" ist kein Steuersatz hinterlegt; für die UStVA im Kontenplan bei {konto} `ust` ergänzen",
                    "“{name}” has no VAT rate; add `ust` to {konto} in the chart of accounts for the VAT return (UStVA)"
                );
                if !hinweise.contains(&h) {
                    hinweise.push(h);
                }
            }
        }
    }
    if satz == 0 {
        return Ok(vec![Posten { konto: konto.into(), betrag: -betrag }]);
    }
    let steuerkonto = k.konten.steuerkonto(konto, satz).map_err(DienstFehler::konflikt)?;
    offen(steuerkonto, &t!("Steuerkonto", "VAT account"))?;
    Ok(regeln::brutto_aufteilen(-betrag, satz, konto, steuerkonto).into_iter().map(|g| Posten { konto: g.konto, betrag: g.betrag }).collect())
}

// ---------------------------------------------------------------- Planen

/// Zusammengestellte Änderung; noch nichts geschrieben
pub(crate) struct Plan {
    pub vorschau: Vorschau,
    pub betreff: String,
    pub text: String,
}

/// Eine betroffene Buchung mit ihrem neuen Inhalt
struct Ziel<'a> {
    schluessel: String,
    alt: &'a Buchung,
    neu: Klaerung,
}

impl Plan {
    /// Gründe, aus denen nicht gespeichert wird
    pub fn freigeben(&self, an: &Angaben) -> Ergebnis<()> {
        if let Some(f) = &self.vorschau.immer_fehler {
            return Err(DienstFehler::konflikt(f.clone()));
        }
        if !self.vorschau.nachtrag.is_empty() && !an.nachtrag_ok {
            return Err(DienstFehler::konflikt(t!(
                "Die UStVA {} ist schon verbucht, und die Steuer ändert sich. Mit `nachtrag_ok` (Kommandozeile: --nachtrag) trotzdem speichern und danach die Korrektur verbuchen",
                "The VAT return (UStVA) {} is already posted, and this changes the VAT. Use `nachtrag_ok` (command line: --nachtrag) to save anyway, then post the correction",
                self.vorschau.nachtrag.join(", ")
            )));
        }
        Ok(())
    }

    /// Steht nach dem Schreiben alles so im Journal wie geplant?
    pub fn pruefen(&self, l: &Ledger, bank: &str) -> Ergebnis<()> {
        fehlerfrei(l)?;
        let alle = ablage::schluessel_alle(l, bank);
        for g in &self.vorschau.buchungen {
            let b = finden(&alle, &g.buchung)?;
            let posten = gegenposten(b, bank);
            let gleich = posten.len() == g.posten.len() && posten.iter().zip(&g.posten).all(|(x, y)| x.konto == y.konto && x.betrag == y.betrag);
            if !gleich || (b.flag == Flag::Pruefen) != g.ungeklaert || b.text != g.text.replace('"', "'") {
                return Err(DienstFehler::intern(t!("Buchung {} steht danach nicht wie geplant im Journal", "transaction {} did not end up in the journal as planned", g.buchung)));
            }
        }
        Ok(())
    }
}

/// Stellt alle Änderungen für eine Klärung in `a` zusammen. `beleg`: Beleg, der im selben Schritt
/// zugeordnet wird (nur für Hinweise).
pub(crate) fn planen(root: &Path, k: &Konfig, l: &mut Ledger, schluessel: &str, an: &Angaben, beleg: Option<&Begleit>, a: &mut Aenderungen) -> Ergebnis<Plan> {
    fehlerfrei(l)?;
    let arten = [an.konto.is_some(), an.neues_konto.is_some(), an.bestaetigen, an.zuruecksetzen].iter().filter(|x| **x).count();
    if arten != 1 {
        return Err(DienstFehler::ungueltig(t!(
            "genau eines angeben: `konto`, `neues_konto`, `bestaetigen` oder `zuruecksetzen`",
            "give exactly one of `konto`, `neues_konto`, `bestaetigen` or `zuruecksetzen`"
        )));
    }
    let waehlt_konto = an.konto.is_some() || an.neues_konto.is_some();
    if !waehlt_konto && (an.immer || !an.auch.is_empty() || an.ust_satz.is_some()) {
        return Err(DienstFehler::ungueltig(t!("`immer`, `auch` und `ust_satz` gelten nur zusammen mit einem Konto", "`immer`, `auch` and `ust_satz` only work together with an account")));
    }
    let text_neu = sauber(an.text.clone()).map(|t| t.replace('"', "'"));
    if text_neu.as_ref().is_some_and(|t| t.chars().count() > 200) {
        return Err(DienstFehler::ungueltig(t!("Beschreibung: höchstens 200 Zeichen", "description: 200 characters at most")));
    }
    let satz = match an.ust_satz {
        None => 0,
        Some(s) => satz_bekannt(s).ok_or_else(|| DienstFehler::ungueltig(t!("ust_satz: 19, 7 oder 0", "ust_satz (VAT rate): 19, 7 or 0")))?,
    };
    let bank = k.konten.bank.clone();
    let datum = finden(&ablage::schluessel_alle(l, &bank), schluessel)?.datum;
    let neues_konto = match &an.neues_konto {
        Some(n) => Some(konto_anlegen(root, l, n, datum, a)?),
        None => None,
    };
    let l: &Ledger = l;
    let alle = ablage::schluessel_alle(l, &bank);
    let b = finden(&alle, schluessel)?;
    if an.bestaetigen && (b.flag != Flag::Pruefen || klaerung::auf_sammelkonto(b, k)) {
        return Err(DienstFehler::konflikt(if b.flag == Flag::Ok && !klaerung::auf_sammelkonto(b, k) {
            t!("die Buchung ist schon geklärt", "the transaction is already explained")
        } else {
            t!("die Buchung hat noch kein richtiges Konto – bitte angeben, wofür sie war", "the transaction has no proper account yet – please say what it was for")
        }));
    }
    if !an.bestaetigen {
        klaerbar(b, &bank).map_err(DienstFehler::konflikt)?;
    }
    if text_neu.as_ref().is_some_and(|t| *t != b.text) && !b.meta.contains_key("bank") {
        return Err(DienstFehler::konflikt(t!("den Text einer von Hand geschriebenen Buchung bitte im Journal ändern", "please change the text of a transaction written by hand in the journal")));
    }
    let mut hinweise = Vec::new();

    // ---- die Buchung selbst
    let konto = match (&an.konto, &neues_konto) {
        (Some(c), _) => Some(konto_aufloesen(l, c)?),
        (None, n) => n.clone(),
    };
    let neu = |b: &Buchung, schluessel: &str, text: Option<&String>, posten: Vec<Posten>, offen: bool| Klaerung {
        buchung: schluessel.into(),
        payee: b.payee.clone(),
        text: text.unwrap_or(&b.text).clone(),
        offen,
        posten,
    };
    let mut ziele: Vec<Ziel> = Vec::new();
    ziele.push(Ziel {
        schluessel: schluessel.into(),
        alt: b,
        neu: if let Some(c) = &konto {
            neu(b, schluessel, text_neu.as_ref(), posten_berechnen(l, k, c, satz, b.betrag(&bank), b.datum, &mut hinweise)?, false)
        } else if an.bestaetigen {
            neu(b, schluessel, text_neu.as_ref(), gegenposten(b, &bank), false)
        } else {
            // zurück auf den Stand ohne Entscheidung: Text wie beim Import
            let text = text_neu.clone().or_else(|| b.meta.get("bank").map(|t| regeln::zweck(t)));
            neu(b, schluessel, text.as_ref(), vec![Posten { konto: k.konten.ungeklaert.clone(), betrag: -b.betrag(&bank) }], true)
        },
    });

    // ---- „immer so" und weitere Buchungen desselben Empfängers
    let mut muster = None;
    let mut immer_fehler = None;
    let r = richtung(b, &bank);
    if an.immer || !an.auch.is_empty() {
        match muster_bestimmen(b, an.muster.as_deref(), &bank) {
            Ok(m) => muster = Some(m),
            Err(e) if an.auch.is_empty() => immer_fehler = Some(e),
            Err(e) => return Err(DienstFehler::konflikt(e)),
        }
    }
    for s in &an.auch {
        if ziele.iter().any(|z| z.schluessel == *s) {
            continue;
        }
        let x = finden(&alle, s)?;
        let passt = klaerung::auf_sammelkonto(x, k) && muster.as_ref().is_some_and(|m| trifft(x, m, r, &bank)) && klaerbar(x, &bank).is_ok();
        let c = konto.as_ref().filter(|_| passt).ok_or_else(|| {
            DienstFehler::konflikt(t!("Buchung {s} ist keine ungeklärte Buchung desselben Empfängers", "transaction {s} is not an unexplained transaction of the same payee"))
        })?;
        let posten = posten_berechnen(l, k, c, satz, x.betrag(&bank), x.datum, &mut hinweise)?;
        ziele.push(Ziel { schluessel: s.clone(), alt: x, neu: neu(x, s, None, posten, false) });
    }
    let mut k_neu = k.clone();
    if an.immer
        && let (Some(m), Some(c)) = (&muster, &konto)
    {
        let regel = FesteZuordnung { muster: m, richtung: r, konto: c, satz, text: &ziele[0].neu.text, b, bank: &bank };
        match regel.eintragen(root, l, k, &ziele, a) {
            Ok(neu) => {
                k_neu = neu;
                // die anderen Buchungen bekommen den Text, den die feste Zuordnung auch beim Import ergibt
                let w = Regelwerk::neu(&k_neu).map_err(DienstFehler::intern)?;
                for z in &mut ziele[1..] {
                    if let Some(bw) = regeln::bewegung_aus(z.alt, &bank) {
                        z.neu.text = w.vorschlag(&bw).text.replace('"', "'");
                    }
                }
            }
            Err(e) if e.status == 409 => immer_fehler = Some(e.meldung),
            Err(e) => return Err(e),
        }
    }

    // ---- Dateien
    journal_aendern(root, &ziele, &bank, a)?;
    klaerungen_schreiben(root, &k_neu, &alle, &ziele, a)?;
    for z in &ziele {
        verknuepfungen_umhaengen(root, l, z, &bank, a)?;
    }

    // ---- Hinweise
    let nachtrag = verbuchte_quartale(l, k, &ziele);
    let haupt = &ziele[0];
    let steuer = haupt.neu.posten.iter().find(|p| ist_steuerkonto(k, &p.konto));
    let einnahme = konto.as_ref().is_some_and(|c| c.starts_with("Income:"));
    let verknuepft = verknuepfter_beleg(root, l, k, schluessel);
    let daten = beleg.or(verknuepft.as_ref());
    if waehlt_konto {
        if steuer.is_some() && !einnahme && daten.is_none() {
            hinweise.push(t!(
                "Vorsteuer darfst du nur mit einer Rechnung abziehen – an dieser Buchung hängt noch kein Beleg",
                "You may only deduct input VAT (Vorsteuer) if you have an invoice – this transaction has no receipt yet"
            ));
        }
        if let Some(s) = daten.and_then(|d| d.ust_satz).filter(|s| *s != Decimal::from(satz)) {
            let gewaehlt = if satz == 0 { t!("keine", "none") } else { t!("{satz} %", "{satz}%") };
            hinweise.push(t!("Auf dem Beleg stehen {} % Umsatzsteuer, gewählt ist {gewaehlt}", "The receipt says {}% VAT, but you chose {gewaehlt}", s.normalize()));
        } else if let (Some(v), Some(d)) = (steuer, daten)
            && let Some(x) = d.ust_betrag.filter(|x| x.abs() != v.betrag.abs() && d.betrag.is_some_and(|b| b.abs() == haupt.alt.betrag(&bank).abs()))
        {
            hinweise.push(t!("Auf dem Beleg stehen {} Umsatzsteuer, gebucht werden {}", "The receipt says {} VAT, but {} will be recorded", Eur(x), Eur(v.betrag)));
        }
    }

    // ---- Vorschau und Commit-Nachricht
    let wofuer = konto.as_ref().map(|c| kontoname(l, c)).unwrap_or_default();
    let wer = format!("{} {} €", b.payee, komma(ablage::zahlbetrag(b, &bank).abs()));
    let betreff = match (ziele.len(), &konto) {
        (_, None) if an.bestaetigen => format!("Buchung bestätigt: {wer}"),
        (_, None) => format!("Buchung wieder ungeklärt: {wer}"),
        (1, _) if ist_ungeklaert(b, k) => format!("Buchung geklärt: {wer} → {wofuer}"),
        (1, _) => format!("Buchung geändert: {wer} → {wofuer}"),
        (n, _) => format!("{n} Buchungen geklärt: {} → {wofuer}", b.payee),
    };
    let mut text: Vec<String> = ziele.iter().map(|z| format!("- {} {}", z.schluessel, z.neu.text)).collect();
    text.extend(neues_konto.iter().map(|c| format!("Neues Konto: {c}")));
    if an.immer {
        text.extend(muster.iter().map(|m| format!("Künftig immer bei „{m}\"")));
    }
    let buchungen = ziele
        .iter()
        .map(|z| Geplant {
            buchung: z.schluessel.clone(),
            datum: z.alt.datum,
            payee: z.neu.payee.clone(),
            text: z.neu.text.clone(),
            betrag: ablage::zahlbetrag(z.alt, &bank),
            ungeklaert: z.neu.offen,
            posten: posten_dto(l, k, &z.neu.posten),
        })
        .collect();
    let vorschau = Vorschau { buchungen, neues_konto, muster: muster.filter(|_| an.immer), immer_fehler, nachtrag, hinweise };
    Ok(Plan { vorschau, betreff, text: text.join("\n") })
}

/// Vom Nutzer gekürztes oder vorgeschlagenes Muster; es muss am Anfang der Gegenpartei stehen.
fn muster_bestimmen(b: &Buchung, wunsch: Option<&str>, bank: &str) -> Result<String, Text> {
    let Some(w) = wunsch.map(str::trim).filter(|w| !w.is_empty()) else { return empfaenger(b, bank) };
    let voll = voller_empfaenger(b, bank).ok_or_else(empfaenger_unklar)?;
    if !voll.starts_with(w) {
        return Err(t!("Der Text muss der Anfang von „{voll}\" sein", "The text must be the beginning of “{voll}”"));
    }
    muster_pruefen(w)?;
    Ok(w.into())
}

fn journal_aendern(root: &Path, ziele: &[Ziel], bank: &str, a: &mut Aenderungen) -> Ergebnis<()> {
    let mut je_datei: BTreeMap<String, Vec<&Ziel>> = BTreeMap::new();
    for z in ziele {
        je_datei.entry(relativ(root, &z.alt.quelle.datei)).or_default().push(z);
    }
    for (datei, mut liste) in je_datei {
        let alt = lesen(root, &datei, a)?;
        let mut t = alt.clone();
        liste.sort_by_key(|z| std::cmp::Reverse(z.alt.quelle.zeile)); // von unten, damit die Zeilennummern stimmen
        for z in liste {
            let soll = if z.neu.offen { Flag::Pruefen } else { Flag::Ok };
            let neu = Neu {
                flag: (z.alt.flag != soll).then_some(soll),
                payee: None,
                text: (z.alt.text != z.neu.text).then_some(z.neu.text.as_str()),
                posten: (gegenposten(z.alt, bank) != z.neu.posten).then_some(&z.neu.posten),
            };
            t = klaerung::buchung_aendern(&t, z.alt.quelle.zeile, bank, &neu)
                .map_err(|e| DienstFehler::konflikt(Text::beide(|| format!("{datei}:{}: {e}", z.alt.quelle.zeile))))?;
        }
        if t != alt {
            a.insert(datei, Some(t.into_bytes()));
        }
    }
    Ok(())
}

/// Importierte Buchung in einer Monatsdatei, die `import --force` neu schreibt?
fn aus_import(root: &Path, b: &Buchung) -> bool {
    let rel = relativ(root, &b.quelle.datei);
    let teile: Vec<&str> = rel.split('/').collect();
    b.meta.contains_key("bank") && matches!(teile.as_slice(), ["journal", _, n] if n.starts_with(|c: char| c.is_ascii_digit()))
}

/// Ergäbe der Import ohne gespeicherte Entscheidung schon dasselbe?
fn ergibt_import(w: &Regelwerk, z: &Ziel, bank: &str) -> bool {
    // ein gekürzter Banktext kann Regeln verdecken, die auf den hinteren Teil passen → lieber speichern
    let Some(bw) = regeln::bewegung_aus(z.alt, bank).filter(|b| b.text().chars().count() < BANK_ZEICHEN) else { return false };
    let v = w.vorschlag(&bw);
    v.sicher != z.neu.offen
        && v.payee.replace('"', "'") == z.neu.payee
        && v.text.replace('"', "'") == z.neu.text
        && v.buchungen.len() == z.neu.posten.len()
        && v.buchungen.iter().zip(&z.neu.posten).all(|(x, y)| x.konto == y.konto && x.betrag == y.betrag)
}

fn klaerungen_schreiben(root: &Path, k: &Konfig, alle: &[(String, &Buchung)], ziele: &[Ziel], a: &mut Aenderungen) -> Ergebnis<()> {
    let w = Regelwerk::neu(k).map_err(|e| DienstFehler::intern(Text::beide(|| format!("{DATEINAME}: {e}"))))?;
    let mut je_jahr: BTreeMap<i32, Vec<&Ziel>> = BTreeMap::new();
    for z in ziele.iter().filter(|z| aus_import(root, z.alt)) {
        je_jahr.entry(z.alt.datum.year()).or_default().push(z);
    }
    let datum_betrag = |s: &str| s.rsplit_once('/').map(|(d, _)| d.to_string());
    for (jahr, liste) in je_jahr {
        let datei = klaerung::datei_rel(jahr);
        let vorhanden = lesen(root, &datei, a)?;
        let bisher = if vorhanden.is_empty() {
            vec![]
        } else {
            klaerung::aus_text(&vorhanden).map_err(|e| DienstFehler::konflikt(Text::beide(|| format!("{datei}: {e}"))))?
        };
        let mut neu: Vec<Klaerung> = bisher.clone();
        for z in liste {
            // auch ein Eintrag, dessen Schlüssel nicht mehr stimmt und der nur über Datum und Betrag passt
            neu.retain(|e| {
                e.buchung != z.schluessel
                    && (alle.iter().any(|(s, _)| *s == e.buchung) || datum_betrag(&e.buchung) != datum_betrag(&z.schluessel))
            });
            if !ergibt_import(&w, z, &k.konten.bank) {
                neu.push(z.neu.clone());
            }
        }
        if neu.is_empty() {
            if !vorhanden.is_empty() {
                a.insert(datei, None);
            }
            continue;
        }
        let t = klaerung::als_text(&neu);
        if t != vorhanden {
            a.insert(datei, Some(t.into_bytes()));
        }
    }
    Ok(())
}

/// Konto der `document`-Direktiven schon zugeordneter Belege nachziehen.
fn verknuepfungen_umhaengen(root: &Path, l: &Ledger, z: &Ziel, bank: &str, a: &mut Aenderungen) -> Ergebnis<()> {
    let konto_neu = ablage::beleg_konto(&nachher(z.alt, &z.neu.posten, bank), bank);
    for d in &l.direktiven {
        if let Direktive::Dokument { konto, meta, quelle, .. } = d
            && meta.get("buchung") == Some(&z.schluessel)
            && *konto != konto_neu
        {
            let datei = relativ(root, &quelle.datei);
            let t = klaerung::dokument_konto(&lesen(root, &datei, a)?, quelle.zeile, konto, &konto_neu)
                .map_err(|e| DienstFehler::konflikt(Text::beide(|| format!("{datei}: {e}"))))?;
            a.insert(datei, Some(t.into_bytes()));
        }
    }
    Ok(())
}

/// Die Buchung mit ausgetauschten Gegenposten
fn nachher(b: &Buchung, posten: &[Posten], bank: &str) -> Buchung {
    let mut n = b.clone();
    n.postings.retain(|p| konto_passt(&p.konto, bank));
    n.postings.splice(0..0, posten.iter().map(|p| belegbar_core::Posting { konto: p.konto.clone(), betrag: Some(p.betrag) }));
    n
}

/// Konto, an dem ein Beleg nach der Klärung hängt
pub(crate) fn beleg_konto_nachher(b: &Buchung, plan: &Plan, bank: &str) -> String {
    let posten: Vec<Posten> = plan.vorschau.buchungen[0].posten.iter().map(|p| Posten { konto: p.konto.clone(), betrag: p.betrag }).collect();
    ablage::beleg_konto(&nachher(b, &posten, bank), bank)
}

/// UStVA-Quartale mit Abschlussbuchung, in denen sich die Steuer einer Buchung ändert.
fn verbuchte_quartale(l: &Ledger, k: &Konfig, ziele: &[Ziel]) -> Vec<String> {
    let bank = &k.konten.bank;
    let mut v = Vec::new();
    for z in ziele {
        let nachher = nachher(z.alt, &z.neu.posten, bank);
        let geaendert = k.konten.steuerkonten().iter().any(|s| z.alt.betrag(s) != nachher.betrag(s));
        let q = ustva::kennung(z.alt.datum.year(), z.alt.datum.month0() / 3 + 1);
        if geaendert && !v.contains(&q) && l.buchungen().any(|b| b.meta.get("ustva_abschluss") == Some(&q)) {
            v.push(q);
        }
    }
    v
}

fn auflisten(v: &[Text], trenner: &str) -> String {
    v.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(trenner)
}

// ---------------------------------------------------------------- „Immer so"

/// Dauerhafte Zuordnung eines Empfängers: wird zur Buchungsregel in `belegbar.toml`.
struct FesteZuordnung<'a> {
    muster: &'a str,
    richtung: Richtung,
    konto: &'a str,
    satz: u32,
    text: &'a str,
    b: &'a Buchung,
    bank: &'a str,
}

impl FesteZuordnung<'_> {
    /// Trägt die Zuordnung ein (Kommentare und Formatierung bleiben) und liefert die neue Konfiguration.
    /// Fehler 409: passt nicht zu den vorhandenen Buchungen oder Regeln.
    fn eintragen(&self, root: &Path, l: &Ledger, k: &Konfig, ziele: &[Ziel], a: &mut Aenderungen) -> Ergebnis<Konfig> {
        self.widersprueche(l, k, ziele)?;
        let alt = lesen(root, DATEINAME, a)?;
        let w = Regelwerk::neu(k).map_err(|e| DienstFehler::intern(Text::beide(|| format!("{DATEINAME}: {e}"))))?;
        let bw = regeln::bewegung_aus(self.b, self.bank).ok_or_else(|| DienstFehler::konflikt(t!("die Buchung stammt nicht aus einem Kontoauszug", "the transaction is not from a bank statement")))?;
        let ersetzen = match w.erste(&bw) {
            Some(i) if self.eigene(&k.regeln[i]) => Some(i),
            Some(i) => {
                return Err(DienstFehler::konflikt(t!(
                    "Für diesen Empfänger gibt es in {DATEINAME} schon eine eigene Zuordnung ({}) – bitte dort ändern",
                    "{DATEINAME} already has its own rule for this payee ({}) – please change it there",
                    k.regeln[i].bezeichnung(i)
                )));
            }
            None => None,
        };
        let neu = self.toml(&alt, ersetzen)?;
        let mut k_neu = Konfig::aus_text(&neu).map_err(|e| DienstFehler::intern(Text::beide(|| format!("{DATEINAME}: {e}"))))?;
        Regelwerk::neu(&k_neu).map_err(|e| DienstFehler::intern(Text::beide(|| format!("{DATEINAME}: {e}"))))?;
        k_neu.git = k.git.clone();
        if neu != alt {
            a.insert(DATEINAME.into(), Some(neu.into_bytes()));
        }
        Ok(k_neu)
    }

    /// Vorhandene Buchungen, auf die der Text auch passt, die aber auf einem anderen Konto stehen
    fn widersprueche(&self, l: &Ledger, k: &Konfig, ziele: &[Ziel]) -> Ergebnis<()> {
        let mut treffer: Vec<Text> = l
            .buchungen()
            .filter(|x| !ziele.iter().any(|z| std::ptr::eq(z.alt, *x)) && !klaerung::auf_sammelkonto(x, k))
            .filter(|x| trifft(x, self.muster, self.richtung, self.bank))
            .filter_map(|x| {
                let andere: Vec<Text> = gegenposten(x, self.bank)
                    .iter()
                    .filter(|p| p.konto != self.konto && !ist_steuerkonto(k, &p.konto))
                    .map(|p| t!("„{}\"", "“{}”", kontoname(l, &p.konto)))
                    .collect();
                (!andere.is_empty()).then(|| {
                    let (tag, betrag) = (Tag(x.datum), Eur(x.betrag(self.bank)));
                    Text::beide(|| format!("{tag} {} ({betrag}): {}", x.payee, auflisten(&andere, ", ")))
                })
            })
            .collect();
        if treffer.is_empty() {
            return Ok(());
        }
        let n = treffer.len();
        treffer.reverse(); // neueste zuerst
        treffer.truncate(5);
        let mehr = if n > 5 { t!("; und {} weitere", "; and {} more", n - 5) } else { Text::roh("") };
        let liste = Text::beide(|| auflisten(&treffer, "; "));
        Err(DienstFehler::konflikt(t!(
            "„{}\" kommt auch in Buchungen mit anderem Zweck vor, deshalb geht „immer so\" hier nicht: {liste}{mehr}",
            "“{}” also appears in transactions with another purpose, so “always do this” isn’t possible here: {liste}{mehr}",
            self.muster
        )))
    }

    /// Eine früher so angelegte Zuordnung desselben Empfängers (ohne weitere Bedingungen)?
    fn eigene(&self, d: &RegelDef) -> bool {
        d.gegenpartei.as_deref() == Some(self.muster)
            && d.richtung == Some(self.richtung)
            && d.enthaelt.is_empty()
            && d.regex.is_none()
            && d.meta.is_empty()
            && d.meta_regex.is_empty()
    }

    fn toml(&self, alt: &str, ersetzen: Option<usize>) -> Ergebnis<String> {
        use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
        let kaputt = |e: Text| DienstFehler::konflikt(Text::beide(|| format!("{DATEINAME}: {e}")));
        let mut doc: DocumentMut = alt.parse().map_err(|e: toml_edit::TomlError| kaputt(Text::roh(e)))?;
        let vorlage = |s: &str| s.replace('{', "{{").replace('}', "}}");
        // unveränderter Text: künftig der jeweilige Verwendungszweck, sonst die Beschreibung des Nutzers
        let standard = self.b.meta.get("bank").is_some_and(|t| regeln::zweck(t) == self.text);
        let text = if standard { "{zweck}".into() } else { vorlage(self.text) };
        let payee = if self.b.payee == self.muster { vorlage(self.muster) } else { "{gegenpartei}".into() };
        let setzen = |t: &mut Table| {
            // value() würde Kommentare hinter dem alten Wert verwerfen
            let mut feld = |name: &str, v: Option<toml_edit::Value>| match (v, t.get_mut(name).and_then(Item::as_value_mut)) {
                (Some(mut v), Some(alt)) => {
                    *v.decor_mut() = alt.decor().clone();
                    *alt = v;
                }
                (Some(v), None) => {
                    t.insert(name, value(v));
                }
                (None, _) => {
                    t.remove(name);
                }
            };
            let aufwand = !self.konto.starts_with("Income:");
            feld("payee", Some(payee.as_str().into()));
            feld("text", Some(text.as_str().into()));
            feld("konto", Some(self.konto.into()));
            feld("vorsteuer", (aufwand && self.satz == 19).then(|| 19.into()));
            feld("ust_satz", (self.satz != 0 && !(aufwand && self.satz == 19)).then(|| (self.satz as i64).into()));
        };
        let liste = doc
            .entry("regel")
            .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| kaputt(t!("`regel` steht nicht als [[regel]] in der Datei", "`regel` is not written as [[regel]] in the file")))?;
        match ersetzen {
            Some(i) => setzen(liste.get_mut(i).ok_or_else(|| kaputt(t!("Regel nicht gefunden", "rule not found")))?),
            None => {
                let mut t = Table::new();
                t.decor_mut().set_prefix(if alt.trim().is_empty() { "" } else { "\n" });
                t.insert("name", value(self.muster));
                t.insert("gegenpartei", value(self.muster));
                t.insert("richtung", value(if self.richtung == Richtung::Eingang { "eingang" } else { "ausgang" }));
                setzen(&mut t);
                liste.push(t);
            }
        }
        Ok(doc.to_string())
    }
}

// ---------------------------------------------------------------- Ausführen

/// Zeigt, was [`klaeren`] schreiben würde (Aufteilung, Hinweise), ohne etwas zu ändern. `beleg`: Beleg
/// im Eingang, der dabei zugeordnet werden soll.
pub fn vorschau(root: &Path, schluessel: &str, an: &Angaben, beleg: Option<&str>) -> Ergebnis<Vorschau> {
    let k = dienste::konfig(root)?;
    let mut l = dienste::laden(root);
    let daten = beleg.map(|d| belege::im_eingang(root, d)).transpose()?.map(|b| b.daten);
    Ok(planen(root, &k, &mut l, schluessel, an, daten.as_ref(), &mut Aenderungen::new())?.vorschau)
}

/// Klärt eine Buchung (oder ändert, bestätigt, setzt zurück): ein Schreibvorgang, ein Commit.
pub fn klaeren(root: &Path, schluessel: &str, an: &Angaben, commit: bool) -> Ergebnis<Geklaert> {
    vorher_holen(root, commit)?;
    let k = dienste::konfig(root)?;
    let mut l = dienste::laden(root);
    let mut a = Aenderungen::new();
    let plan = planen(root, &k, &mut l, schluessel, an, None, &mut a)?;
    plan.freigeben(an)?;
    let versioniert = anwenden(root, &k, commit, &a, (&plan.betreff, &plan.text), || plan.pruefen(&dienste::laden(root), &k.konten.bank))?;
    Ok(Geklaert { vorschau: plan.vorschau, versioniert })
}

/// Commit-Betreff, wenn ein Beleg im selben Schritt zugeordnet wird
pub(crate) fn betreff_mit_beleg(plan: &Plan, b: &Begleit, datei: &str) -> String {
    format!("Beleg zugeordnet: {} – {}", kurz(b, datei), plan.betreff)
}

/// Anfrage an REST und MCP: `buchung`, optional `beleg` (im selben Schritt zuordnen) und `nur_pruefen`,
/// alles andere sind [`Angaben`].
pub struct Anfrage {
    pub buchung: String,
    pub beleg: Option<String>,
    pub nur_pruefen: bool,
    pub angaben: Angaben,
}

/// Antwort auf eine [`Anfrage`]
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Ausgefuehrt {
    Vorschau(Vorschau),
    Geklaert(Geklaert),
    Zugeordnet(Box<belege::Zugeordnet>),
}

impl Anfrage {
    pub fn aus_json(mut v: serde_json::Value) -> Result<Anfrage, Text> {
        fn feld<T: serde::de::DeserializeOwned>(o: &mut serde_json::Map<String, serde_json::Value>, name: &str) -> Result<Option<T>, Text> {
            let wert = o.remove(name).map(serde_json::from_value).transpose().map(Option::flatten);
            wert.map_err(|e| t!("`{name}` ungültig: {e}", "invalid `{name}`: {e}"))
        }
        let o = v.as_object_mut().ok_or_else(|| t!("Objekt erwartet", "expected an object"))?;
        let buchung =
            feld(o, "buchung")?.ok_or_else(|| t!("`buchung` fehlt (Schlüssel der Buchung)", "`buchung` is missing (key of the transaction)"))?;
        let (beleg, nur_pruefen) = (feld(o, "beleg")?, feld(o, "nur_pruefen")?.unwrap_or(false));
        let angaben = serde_json::from_value(v).map_err(|e| t!("ungültige Angaben: {e}", "invalid values: {e}"))?;
        Ok(Anfrage { buchung, beleg, nur_pruefen, angaben })
    }

    /// Nur eine Auskunft gewünscht (kein Konto, keine Aktion)?
    pub fn nur_auskunft(&self) -> bool {
        let a = &self.angaben;
        a.konto.is_none() && a.neues_konto.is_none() && !a.bestaetigen && !a.zuruecksetzen
    }

    /// Schreibt (oder zeigt mit `nur_pruefen` die Vorschau).
    pub fn ausfuehren(&self, root: &Path, commit: bool) -> Ergebnis<Ausgefuehrt> {
        if self.nur_pruefen {
            return vorschau(root, &self.buchung, &self.angaben, self.beleg.as_deref()).map(Ausgefuehrt::Vorschau);
        }
        match &self.beleg {
            Some(d) => belege::zuordnen_und_klaeren(root, d, &self.buchung, Some(&self.angaben), commit).map(|z| Ausgefuehrt::Zugeordnet(Box::new(z))),
            None => klaeren(root, &self.buchung, &self.angaben, commit).map(Ausgefuehrt::Geklaert),
        }
    }
}

// ---------------------------------------------------------------- Liste

/// Eine ungeklärte Buchung (Übersicht, `status`, CLI)
#[derive(Debug, Serialize)]
pub struct Offen {
    /// Schlüssel für `klaeren`
    pub buchung: String,
    pub datum: NaiveDate,
    pub payee: String,
    pub text: String,
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
    /// steht schon auf einem richtigen Konto: „Passt so" genügt
    pub bestaetigbar: bool,
    /// im Dialog klärbar (sonst nur von Hand im Journal)
    pub klaerbar: bool,
}

pub fn offene(l: &Ledger, k: &Konfig) -> Vec<Offen> {
    let bank = &k.konten.bank;
    ablage::schluessel_alle(l, bank)
        .into_iter()
        .filter(|(_, b)| ist_ungeklaert(b, k))
        .map(|(buchung, b)| Offen {
            buchung,
            datum: b.datum,
            payee: b.payee.clone(),
            text: b.text.clone(),
            betrag: ablage::zahlbetrag(b, bank),
            bestaetigbar: !klaerung::auf_sammelkonto(b, k),
            klaerbar: aenderbar(b, k),
        })
        .collect()
}
