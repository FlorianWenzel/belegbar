//! Belege: Eingang, Zuordnung zu Buchungen, private Auslagen (REST und MCP).
//!
//! Aufbau der Ablage und der Verknüpfung: siehe [`belegbar_core::belege`]. Jeder Schreibvorgang ist –
//! wie überall in Belegbar – ganz oder gar nicht und genau ein git-Commit. Mit `[git] auto_push`
//! holt Belegbar vorher den Stand des Remotes, damit zwei Geräte auf demselben Stand arbeiten;
//! ohne Netz wird lokal weitergearbeitet.

use crate::dienste::{self, DienstFehler, Ergebnis, Sicherung, Versioniert, beleg_url, festhalten, git_zum_schreiben, komma};
use crate::klaeren;
use belegbar_core::belege::{self as ablage, Begleit, Beleg, BelegStatus, Herkunft, Vorschlag};
use belegbar_core::sprache::{Tag, Zahl, anzahl};
use belegbar_core::{Konfig, Ledger, Text, geld, konto_passt, t, ustva::quote};
use belegbar_import::{belegtext, erechnung, regeln::Regelwerk};
use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Größte Belegdatei
pub const MAX_BYTES: usize = 32 * 1024 * 1024;

/// Vom Nutzer erfasste (oder geänderte) Daten eines Belegs
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Angaben {
    pub datum: Option<NaiveDate>,
    pub betrag: Option<Decimal>,
    pub waehrung: Option<String>,
    pub lieferant: Option<String>,
    pub rechnungsnummer: Option<String>,
    pub ust_satz: Option<Decimal>,
    pub ust_betrag: Option<Decimal>,
    pub notiz: Option<String>,
}

/// Einzeiliger Text ohne Steuerzeichen; leer → `None`
pub(crate) fn sauber(s: Option<String>) -> Option<String> {
    let s = s?.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

impl Angaben {
    fn pruefen(mut self) -> Ergebnis<Angaben> {
        for (name, b) in [("betrag", self.betrag), ("ust_betrag", self.ust_betrag)] {
            if b.is_some_and(|b| b.normalize().scale() > 2 || b.abs() >= Decimal::from(1_000_000_000)) {
                return Err(DienstFehler::ungueltig(t!("{name}: höchstens zwei Nachkommastellen", "{name}: no more than two decimal places")));
            }
        }
        if self.ust_satz.is_some_and(|s| s < Decimal::ZERO || s > Decimal::from(100)) {
            return Err(DienstFehler::ungueltig(t!("ust_satz muss zwischen 0 und 100 liegen", "ust_satz (VAT rate) must be between 0 and 100")));
        }
        self.waehrung = sauber(self.waehrung).map(|w| w.to_uppercase());
        if self.waehrung.as_ref().is_some_and(|w| w.len() != 3 || !w.bytes().all(|b| b.is_ascii_uppercase())) {
            return Err(DienstFehler::ungueltig(t!("waehrung: dreistelliges Kürzel, z. B. EUR", "waehrung (currency): three-letter code, e.g. EUR")));
        }
        self.lieferant = sauber(self.lieferant);
        self.rechnungsnummer = sauber(self.rechnungsnummer);
        self.notiz = sauber(self.notiz);
        Ok(self)
    }

    fn setzen(self, b: &mut Begleit) {
        b.datum = self.datum;
        b.betrag = self.betrag;
        b.waehrung = self.waehrung.unwrap_or_else(|| "EUR".into());
        b.lieferant = self.lieferant;
        b.rechnungsnummer = self.rechnungsnummer;
        b.ust_satz = self.ust_satz;
        b.ust_betrag = self.ust_betrag;
        b.notiz = self.notiz;
    }
}

// ---------------------------------------------------------------- Schreiben

/// Holt vor einem Schreibvorgang den Stand des Remotes (nur mit `auto_push`). Fehler – meist kein
/// Netz – verhindern das Schreiben nicht; sie zeigen sich beim Push danach als `push_fehler`.
pub(crate) fn vorher_holen(root: &Path, commit: bool) -> Ergebnis<()> {
    if let Some(g) = git_zum_schreiben(root, &dienste::konfig(root)?, commit)?
        && g.konfig().auto_push
    {
        let _ = g.sync();
    }
    Ok(())
}

/// Geplante Änderung: Pfad relativ zum Datenverzeichnis → neuer Inhalt (`None`: löschen)
pub(crate) type Aenderungen = BTreeMap<String, Option<Vec<u8>>>;

/// Wendet alle Änderungen an und committet sie. `pruefen` läuft nach dem Schreiben und vor dem Commit;
/// schlägt etwas fehl, ist alles wieder wie vorher.
pub(crate) fn anwenden(
    root: &Path,
    k: &Konfig,
    commit: bool,
    aenderungen: &Aenderungen,
    (betreff, text): (&str, &str),
    pruefen: impl FnOnce() -> Ergebnis<()>,
) -> Ergebnis<Versioniert> {
    let git = git_zum_schreiben(root, k, commit)?;
    let dateien: Vec<String> = aenderungen.keys().cloned().collect();
    if let Some(g) = &git {
        g.vor_schreiben_pruefen(&dateien)?;
    }
    let sicherung = Sicherung::anlegen(root, &dateien)?;
    let schreiben = || -> std::io::Result<()> {
        for (datei, inhalt) in aenderungen {
            let pfad = root.join(datei);
            match inhalt {
                Some(b) => {
                    if let Some(dir) = pfad.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&pfad, b)?;
                }
                None => std::fs::remove_file(&pfad)?,
            }
        }
        Ok(())
    };
    if let Err(e) = schreiben().map_err(|e| DienstFehler::intern(t!("Schreiben fehlgeschlagen: {e}", "writing failed: {e}"))).and_then(|()| pruefen()) {
        sicherung.wiederherstellen();
        return Err(e);
    }
    let mut v = festhalten(git.as_ref(), &dateien, betreff, text, &sicherung)?;
    // Push abgelehnt, weil ein anderes Gerät schneller war: abgleichen (rebase) und erneut pushen
    if let Some(g) = &git
        && v.push_fehler.is_some()
        && g.sync().is_ok()
    {
        v.push_fehler = None;
        if let (Some(c), Ok(neu)) = (&mut v.commit, g.verlauf(1))
            && let Some(n) = neu.first()
        {
            c.hash = n.hash.clone(); // der Rebase hat den Commit neu geschrieben
        }
    }
    Ok(v)
}

pub(crate) fn fehlerfrei(l: &Ledger) -> Ergebnis<()> {
    match l.fehler.first() {
        None => Ok(()),
        Some(f) => Err(DienstFehler::konflikt(Text::neu(
            || format!("Journal hat {} Fehler – erst prüfen und beheben: {}", l.fehler.len(), f.meldung),
            || format!("the journal has {} – check and fix it first: {}", anzahl(l.fehler.len(), "error", "errors"), f.meldung),
        ))),
    }
}

/// Inhalt einer Datei nach den bisher geplanten Änderungen (fehlt sie: leer)
pub(crate) fn lesen(root: &Path, rel: &str, a: &Aenderungen) -> Ergebnis<String> {
    let roh = match a.get(rel) {
        Some(Some(b)) => b.clone(),
        Some(None) => return Ok(String::new()),
        None => match std::fs::read(root.join(rel)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
            Err(e) => return Err(DienstFehler::intern(Text::roh(format!("{rel}: {e}")))),
        },
    };
    String::from_utf8(roh).map_err(|_| DienstFehler::konflikt(t!("{rel}: kein gültiges UTF-8", "{rel}: not valid UTF-8")))
}

/// Hängt `text` an eine Journaldatei an und bindet sie bei Bedarf in `main.beancount` ein.
fn anhaengen(root: &Path, l: &Ledger, datei: &str, kopf: &str, text: &str, a: &mut Aenderungen) -> Ergebnis<()> {
    let mut inhalt = lesen(root, datei, a)?;
    if inhalt.is_empty() {
        inhalt = format!("; {kopf}\n");
    } else if !inhalt.ends_with('\n') {
        inhalt.push('\n');
    }
    inhalt.push('\n');
    inhalt.push_str(text);
    a.insert(datei.into(), Some(inhalt.into_bytes()));
    if !l.eingebunden(&root.join(datei)) {
        let haupt = belegbar_core::konfig::HAUPTDATEI;
        let mut t = lesen(root, haupt, a)?;
        if !t.ends_with('\n') {
            t.push('\n');
        }
        let name = datei.rsplit('/').next().unwrap_or(datei);
        t.push_str(&format!("include \"journal/*/{name}\"\n"));
        a.insert(haupt.into(), Some(t.into_bytes()));
    }
    Ok(())
}

// ---------------------------------------------------------------- Eingang

/// Eine neue Belegdatei
pub struct Datei {
    /// ursprünglicher Name (nur zur Anzeige und für den Dateinamen)
    pub name: String,
    pub daten: Vec<u8>,
    /// von der App erkannter Text (OCR), für Vorschläge
    pub text: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Doppelt {
    /// Name des Uploads
    pub name: String,
    /// schon vorhandener Beleg mit demselben Inhalt
    pub datei: String,
}

#[derive(Debug, Serialize)]
pub struct Hinzugefuegt {
    pub belege: Vec<BelegDto>,
    /// nicht abgelegt, weil derselbe Inhalt (SHA-256) schon vorhanden ist
    pub doppelt: Vec<Doppelt>,
    pub hinweise: Vec<Text>,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

#[derive(Debug, Serialize)]
pub struct BelegDto {
    #[serde(flatten)]
    pub beleg: Beleg,
    pub url: Option<String>,
}

impl From<Beleg> for BelegDto {
    fn from(beleg: Beleg) -> Self {
        BelegDto { url: beleg_url(&beleg.datei), beleg }
    }
}

/// Dateityp nach Inhalt (nicht nach Name – geteilte Dateien haben oft keinen brauchbaren)
fn endung(d: &[u8]) -> Option<&'static str> {
    let text = d.strip_prefix(b"\xef\xbb\xbf").unwrap_or(d).trim_ascii_start();
    if d[..d.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
        Some("pdf")
    } else if d.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if text.starts_with(b"<") {
        Some("xml")
    } else {
        None
    }
}

/// Prüft eine neue Datei und stellt ihre Begleitdaten zusammen (E-Rechnung, Angaben, OCR-Text).
fn aufnehmen(
    d: &Datei,
    angaben: Angaben,
    quelle: Option<Herkunft>,
    firma: &str,
    hinweise: &mut Vec<Text>,
) -> Ergebnis<(Begleit, &'static str)> {
    let name = &d.name;
    if d.daten.len() > MAX_BYTES {
        return Err(DienstFehler::ungueltig(t!("{name}: größer als {} MB", "{name}: larger than {} MB", MAX_BYTES / 1024 / 1024)));
    }
    let Some(endung) = endung(&d.daten) else {
        return Err(DienstFehler::ungueltig(t!("{name}: kein PDF, JPG, PNG oder XML (E-Rechnung)", "{name}: not a PDF, JPG, PNG or XML (e-invoice)")));
    };
    let jetzt = chrono::Local::now();
    let mut b = Begleit {
        erfasst: jetzt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        sha256: ablage::sha256_hex(&d.daten),
        original: sauber(Some(d.name.clone())),
        ..Default::default()
    };
    angaben.setzen(&mut b);
    b.quelle = quelle.unwrap_or_default();
    match erechnung::lesen(&d.daten, endung) {
        Ok(Some((r, h))) => r.uebernehmen(&mut b, h),
        Ok(None) => {}
        // PDF mit kaputtem XML ist trotzdem ein lesbarer Beleg
        Err(e) if endung == "pdf" => hinweise.push(t!("{name}: {e} – bitte die Daten von Hand ergänzen", "{name}: {e} – please enter the details yourself")),
        Err(e) => return Err(DienstFehler::ungueltig(Text::beide(|| format!("{name}: {e}")))),
    }
    if let Some(t) = &d.text {
        belegtext::auswerten(t, jetzt.date_naive(), firma).ergaenzen(&mut b);
    }
    Ok((b, endung))
}

/// Schon abgelegter Beleg mit diesem Inhalt; Dateien ohne (lesbare) Begleitdatei werden selbst gehasht.
fn gleicher_inhalt<'a>(root: &Path, alle: &'a [Beleg], sha: &str) -> Option<&'a Beleg> {
    alle.iter().find(|b| {
        if b.daten.sha256.is_empty() {
            std::fs::read(root.join(&b.datei)).is_ok_and(|d| ablage::sha256_hex(&d) == sha)
        } else {
            b.daten.sha256 == sha
        }
    })
}

fn name_fuer(b: &Begleit, original: &str) -> String {
    b.lieferant.clone().unwrap_or_else(|| original.rsplit_once('.').map_or(original, |(s, _)| s).to_string())
}

/// „Software AG 11,90 €" für Commit-Nachrichten
pub(crate) fn kurz(b: &Begleit, original: &str) -> String {
    let w = if b.waehrung == "EUR" { "€" } else { &b.waehrung };
    let betrag = b.betrag.map(|x| format!(" {} {w}", komma(x))).unwrap_or_default();
    format!("{}{betrag}", name_fuer(b, original))
}

/// Legt Belege in `belege/eingang/<jahr>/` ab: ein Aufruf = ein Commit. E-Rechnungen (ZUGFeRD,
/// XRechnung) füllen die Begleitdatei mit den Werten aus dem XML; sonst gelten `angaben` (nur bei
/// einer einzelnen Datei) und Vorschläge aus dem erkannten Text.
pub fn hinzufuegen(root: &Path, dateien: &[Datei], angaben: Angaben, quelle: Option<Herkunft>, commit: bool) -> Ergebnis<Hinzugefuegt> {
    if dateien.is_empty() {
        return Err(DienstFehler::ungueltig(t!("keine Datei angegeben", "no file given")));
    }
    let angaben = angaben.pruefen()?;
    if dateien.len() > 1
        && [angaben.lieferant.is_some(), angaben.betrag.is_some(), angaben.datum.is_some(), angaben.rechnungsnummer.is_some()].contains(&true)
    {
        return Err(DienstFehler::ungueltig(t!("Angaben zum Beleg sind nur bei einer einzelnen Datei möglich", "receipt details are only possible with a single file")));
    }
    vorher_holen(root, commit)?;
    let k = dienste::konfig(root)?;
    let vorhanden = ablage::alle(root);
    let mut a = Aenderungen::new();
    let (mut neu, mut doppelt, mut hinweise): (Vec<Beleg>, Vec<Doppelt>, Vec<Text>) = Default::default();
    for d in dateien {
        let (b, endung) = aufnehmen(d, angaben.clone(), quelle, &k.firma.name, &mut hinweise)?;
        if let Some(v) = gleicher_inhalt(root, &vorhanden, &b.sha256).or_else(|| neu.iter().find(|n| n.daten.sha256 == b.sha256)) {
            doppelt.push(Doppelt { name: d.name.clone(), datei: v.datei.clone() });
            continue;
        }
        let datum = b.datum.unwrap_or_else(|| chrono::Local::now().date_naive());
        let datei = format!("{}/{}/{}", ablage::EINGANG, datum.year(), ablage::dateiname(datum, &name_fuer(&b, &d.name), &b.sha256, endung));
        let begleit = ablage::begleit_pfad(&datei);
        a.insert(datei.clone(), Some(d.daten.clone()));
        a.insert(begleit.clone(), Some(b.als_text().into_bytes()));
        neu.push(Beleg { datei, begleit, daten: b, fehler: None });
    }
    if neu.is_empty() {
        return Ok(Hinzugefuegt { belege: vec![], doppelt, hinweise, versioniert: Versioniert { commit: None, push_fehler: None } });
    }
    let namen: Vec<String> = neu.iter().map(|b| kurz(&b.daten, b.daten.original.as_deref().unwrap_or("Beleg"))).collect();
    let betreff = match namen.as_slice() {
        [n] => format!("Beleg erfasst: {n}"),
        _ => format!("{} Belege erfasst", namen.len()),
    };
    let text = neu.iter().zip(&namen).map(|(b, n)| format!("- {}: {n}", b.datei)).collect::<Vec<_>>().join("\n");
    let versioniert = anwenden(root, &k, commit, &a, (&betreff, &text), || Ok(()))?;
    Ok(Hinzugefuegt { belege: neu.into_iter().map(BelegDto::from).collect(), doppelt, hinweise, versioniert })
}

/// Ein Beleg im Eingang; Fehler, wenn es ihn dort nicht gibt oder seine Begleitdatei kaputt ist.
pub(crate) fn im_eingang(root: &Path, datei: &str) -> Ergebnis<Beleg> {
    if !ablage::pfad_sicher(datei) {
        return Err(DienstFehler::ungueltig(t!("ungültiger Pfad: {datei}", "invalid path: {datei}")));
    }
    let b = ablage::alle(root)
        .into_iter()
        .find(|b| b.datei == datei && b.datei.starts_with(&format!("{}/", ablage::EINGANG)))
        .ok_or_else(|| DienstFehler::unbekannt(t!("kein Beleg im Eingang: {datei}", "no receipt in the inbox: {datei}")))?;
    match &b.fehler {
        Some(e) => Err(DienstFehler::konflikt(t!("Begleitdatei nicht lesbar – bitte korrigieren: {e}", "can’t read the receipt’s data file – please fix it: {e}"))),
        None => Ok(b),
    }
}

#[derive(Debug, Serialize)]
pub struct Geaendert {
    pub beleg: BelegDto,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

/// Ersetzt die erfassten Daten eines Belegs im Eingang (fehlende Angaben werden geleert) und setzt ihn
/// auf „offen" oder „ignoriert".
pub fn aendern(root: &Path, datei: &str, angaben: Angaben, ignorieren: bool, commit: bool) -> Ergebnis<Geaendert> {
    let angaben = angaben.pruefen()?;
    vorher_holen(root, commit)?;
    let k = dienste::konfig(root)?;
    let mut b = im_eingang(root, datei)?;
    angaben.setzen(&mut b.daten);
    b.daten.status = if ignorieren { BelegStatus::Ignoriert } else { BelegStatus::Offen };
    if b.daten.sha256.is_empty() {
        let roh = std::fs::read(root.join(datei)).map_err(|e| DienstFehler::intern(Text::roh(format!("{datei}: {e}"))))?;
        b.daten.sha256 = ablage::sha256_hex(&roh);
    }
    let a = Aenderungen::from([(b.begleit.clone(), Some(b.daten.als_text().into_bytes()))]);
    let betreff = format!("Beleg {}: {}", if ignorieren { "ignoriert" } else { "bearbeitet" }, kurz(&b.daten, datei.rsplit('/').next().unwrap_or(datei)));
    let versioniert = anwenden(root, &k, commit, &a, (&betreff, datei), || Ok(()))?;
    Ok(Geaendert { beleg: b.into(), versioniert })
}

// ---------------------------------------------------------------- Übersicht

#[derive(Debug, Serialize)]
pub struct OhneBeleg {
    /// Schlüssel der Buchung (für `zuordnen`)
    pub buchung: String,
    pub datum: NaiveDate,
    pub payee: String,
    pub text: String,
    /// Betrag aus Sicht der Bank (negativ = Ausgabe)
    #[serde(serialize_with = "geld")]
    pub betrag: Decimal,
    pub konto: String,
    /// noch ungeklärt: beim Zuordnen gleich angeben, wofür es war
    pub ungeklaert: bool,
    /// im Dialog änderbar
    pub klaerbar: bool,
}

#[derive(Debug, Serialize)]
pub struct EingangDto {
    #[serde(flatten)]
    pub beleg: BelegDto,
    pub vorschlaege: Vec<Vorschlag>,
}

#[derive(Debug, Serialize)]
pub struct Uebersicht {
    /// Belege ohne Buchung (Eingang, Status offen), je mit Vorschlägen
    pub eingang: Vec<EingangDto>,
    /// Belege im Eingang mit Status ignoriert
    pub ignoriert: Vec<BelegDto>,
    /// Aufwandsbuchungen ohne verknüpften Beleg
    pub ohne_beleg: Vec<OhneBeleg>,
    /// Verknüpfungen, deren Buchung nicht (eindeutig) gefunden wird
    pub verwaist: Vec<ablage::Verknuepfung>,
}

/// Aufwandsbuchungen ohne Beleg, ohne die Buchungen aus Regeln mit `beleg_noetig = false`
pub fn ohne_beleg(root: &Path, l: &Ledger, k: &Konfig) -> Ergebnis<Vec<OhneBeleg>> {
    let regeln = Regelwerk::neu(k).map_err(|e| DienstFehler::intern(Text::beide(|| format!("belegbar.toml: {e}"))))?;
    let bank = &k.konten.bank;
    let z = ablage::zuordnung(root, l, bank);
    Ok(ablage::schluessel_alle(l, bank)
        .into_iter()
        .filter(|(s, b)| !z.belege.contains_key(s) && ablage::beleg_noetig(b, |b| regeln.ohne_beleg(b, bank)))
        .map(|(buchung, b)| OhneBeleg {
            buchung,
            datum: b.datum,
            payee: b.payee.clone(),
            text: b.text.clone(),
            betrag: ablage::zahlbetrag(b, bank),
            konto: ablage::beleg_konto(b, bank),
            ungeklaert: belegbar_core::klaerung::ist_ungeklaert(b, k),
            klaerbar: klaeren::aenderbar(b, k),
        })
        .collect())
}

pub fn uebersicht(root: &Path) -> Ergebnis<Uebersicht> {
    let k = dienste::konfig(root)?;
    let l = dienste::laden(root);
    let z = ablage::zuordnung(root, &l, &k.konten.bank);
    let (mut eingang, mut ignoriert) = (Vec::new(), Vec::new());
    for b in ablage::alle(root).into_iter().filter(|b| b.datei.starts_with(&format!("{}/", ablage::EINGANG))) {
        if b.daten.status == BelegStatus::Ignoriert {
            ignoriert.push(b.into());
        } else {
            let vorschlaege = ablage::vorschlaege(&b.daten, &l, &k, &z.belege);
            eingang.push(EingangDto { beleg: b.into(), vorschlaege });
        }
    }
    Ok(Uebersicht { eingang, ignoriert, ohne_beleg: ohne_beleg(root, &l, &k)?, verwaist: z.verwaist })
}

// ---------------------------------------------------------------- Zuordnung

/// Verknüpfungsdatei eines Jahres
fn links_rel(jahr: i32) -> String {
    format!("journal/{jahr}/belege.beancount")
}

/// Plant das Verschieben eines Belegs (samt Begleitdatei) und liefert ihn am neuen Ort.
fn verschieben(root: &Path, mut b: Beleg, ziel: &str, a: &mut Aenderungen) -> Ergebnis<Beleg> {
    let roh = std::fs::read(root.join(&b.datei)).map_err(|e| DienstFehler::intern(Text::roh(format!("{}: {e}", b.datei))))?;
    let begleit = ablage::begleit_pfad(ziel);
    if root.join(ziel).exists() || root.join(&begleit).exists() {
        return Err(DienstFehler::konflikt(t!("{ziel} existiert schon", "{ziel} already exists")));
    }
    a.insert(b.datei.clone(), None);
    if root.join(&b.begleit).exists() {
        a.insert(b.begleit.clone(), None);
    }
    a.insert(ziel.into(), Some(roh));
    a.insert(begleit.clone(), Some(b.daten.als_text().into_bytes()));
    b.datei = ziel.into();
    b.begleit = begleit;
    Ok(b)
}

/// Name für die Ablage nach den inzwischen erfassten Daten (Belegdatum und Lieferant können beim
/// Hinzufügen noch gefehlt haben).
fn endgueltiger_name(root: &Path, b: &mut Beleg, ersatz: NaiveDate) -> Ergebnis<String> {
    if b.daten.sha256.is_empty() {
        let roh = std::fs::read(root.join(&b.datei)).map_err(|e| DienstFehler::intern(Text::roh(format!("{}: {e}", b.datei))))?;
        b.daten.sha256 = ablage::sha256_hex(&roh);
    }
    let endung = b.datei.rsplit_once('.').map_or("", |(_, e)| e);
    let name = name_fuer(&b.daten, b.daten.original.as_deref().unwrap_or("beleg"));
    Ok(ablage::dateiname(b.daten.datum.unwrap_or(ersatz), &name, &b.daten.sha256, endung))
}

fn dateiname(datei: &str) -> &str {
    datei.rsplit('/').next().unwrap_or(datei)
}

#[derive(Debug, Serialize)]
pub struct Zugeordnet {
    pub beleg: BelegDto,
    /// Schlüssel der Buchung
    pub buchung: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hinweis: Option<Text>,
    /// Ergebnis der Klärung, wenn sie im selben Schritt erfolgte
    #[serde(skip_serializing_if = "Option::is_none")]
    pub klaerung: Option<klaeren::Vorschau>,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

/// Ordnet einen Beleg aus dem Eingang einer Buchung zu: verschiebt ihn nach
/// `belege/rechnungen/<jahr der Buchung>/`, setzt den Status und schreibt die `document`-Direktive nach
/// `journal/<jahr>/belege.beancount`. Die Monatsdateien des Imports bleiben unberührt.
pub fn zuordnen(root: &Path, datei: &str, buchung: &str, commit: bool) -> Ergebnis<Zugeordnet> {
    zuordnen_und_klaeren(root, datei, buchung, None, commit)
}

/// Wie [`zuordnen`]; mit `klaerung` wird die Buchung im selben Commit geklärt („Wofür war das?").
pub fn zuordnen_und_klaeren(root: &Path, datei: &str, buchung: &str, klaerung: Option<&klaeren::Angaben>, commit: bool) -> Ergebnis<Zugeordnet> {
    vorher_holen(root, commit)?;
    let k = dienste::konfig(root)?;
    let mut l = dienste::laden(root);
    fehlerfrei(&l)?;
    let bank = &k.konten.bank;
    let mut b = im_eingang(root, datei)?;
    let mut a = Aenderungen::new();
    let plan = match klaerung {
        Some(an) => {
            let p = klaeren::planen(root, &k, &mut l, buchung, an, Some(&b.daten), &mut a)?;
            p.freigeben(an)?;
            Some(p)
        }
        None => None,
    };
    let (_, ziel) = ablage::schluessel_alle(&l, bank)
        .into_iter()
        .find(|(s, _)| s == buchung)
        .ok_or_else(|| DienstFehler::unbekannt(t!("keine Buchung mit dem Schlüssel {buchung}", "no transaction with the key {buchung}")))?;
    let betrag = ablage::zahlbetrag(ziel, bank);
    let hinweis = b.daten.betrag.filter(|x| x.abs() != betrag.abs()).map(|x| {
        t!(
            "Beträge weichen ab: Beleg {} {}, Buchung {} EUR",
            "The amounts differ: receipt {} {}, transaction {} EUR",
            Zahl(x),
            b.daten.waehrung,
            Zahl(betrag)
        )
    });
    b.daten.status = BelegStatus::Zugeordnet;
    b.daten.buchung = Some(buchung.into());
    let jahr = ziel.datum.year();
    let neu = format!("{}/{jahr}/{}", ablage::RECHNUNGEN, endgueltiger_name(root, &mut b, ziel.datum)?);
    let b = verschieben(root, b, &neu, &mut a)?;
    let konto = plan.as_ref().map_or_else(|| ablage::beleg_konto(ziel, bank), |p| klaeren::beleg_konto_nachher(ziel, p, bank));
    let zeilen = ablage::dokument_zeilen(ziel.datum, &konto, &neu, buchung);
    let links = links_rel(jahr);
    anhaengen(root, &l, &links, &format!("Belege {jahr}: Verknüpfungen mit Buchungen (von Belegbar, überstehen den Neuimport)"), &zeilen, &mut a)?;
    let mut betreff = format!("Beleg zugeordnet: {} → {} vom {}", kurz(&b.daten, dateiname(datei)), ziel.payee, ziel.datum.format("%d.%m.%Y"));
    let mut text = format!("{datei} → {neu}");
    if let Some(p) = &plan {
        betreff = klaeren::betreff_mit_beleg(p, &b.daten, dateiname(datei));
        text = format!("{text}\n{}", p.text);
    }
    let versioniert = anwenden(root, &k, commit, &a, (&betreff, &text), || {
        let l = dienste::laden(root);
        fehlerfrei(&l)?;
        if let Some(p) = &plan {
            p.pruefen(&l, bank)?;
        }
        let verknuepft = ablage::zuordnung(root, &l, bank).belege.get(buchung).is_some_and(|d| d.contains(&neu));
        if verknuepft { Ok(()) } else { Err(DienstFehler::intern(t!("{links} wird vom Journal nicht gelesen", "the journal doesn’t include {links}"))) }
    })?;
    Ok(Zugeordnet { beleg: b.into(), buchung: buchung.into(), hinweis, klaerung: plan.map(|p| p.vorschau), versioniert })
}

/// Entfernt die `document`-Direktive dieses Belegs (mit ihren Metadaten) aus dem Text.
fn ohne_direktive(text: &str, datei: &str) -> Option<String> {
    let ende = format!(" {}", quote(&format!("../../{datei}")));
    let zeilen: Vec<&str> = text.lines().collect();
    let i = zeilen.iter().position(|z| z.contains(" document ") && z.trim_end().ends_with(&ende))?;
    let mut j = i + 1;
    while zeilen.get(j).is_some_and(|z| z.starts_with([' ', '\t']) && !z.trim().is_empty()) {
        j += 1;
    }
    // die Leerzeile davor gehört zum Eintrag
    let i = if i > 0 && zeilen[i - 1].trim().is_empty() { i - 1 } else { i };
    let mut out = [&zeilen[..i], &zeilen[j..]].concat().join("\n");
    out.push('\n');
    Some(out)
}

/// Macht eine Zuordnung rückgängig: Verknüpfung entfernen, Beleg zurück in den Eingang.
pub fn loesen(root: &Path, datei: &str, commit: bool) -> Ergebnis<Geaendert> {
    if !ablage::pfad_sicher(datei) {
        return Err(DienstFehler::ungueltig(t!("ungültiger Pfad: {datei}", "invalid path: {datei}")));
    }
    vorher_holen(root, commit)?;
    let k = dienste::konfig(root)?;
    let mut b = ablage::alle(root)
        .into_iter()
        .find(|b| b.datei == datei && b.fehler.is_none() && b.datei.starts_with(&format!("{}/", ablage::RECHNUNGEN)))
        .ok_or_else(|| DienstFehler::unbekannt(t!("kein zugeordneter Beleg: {datei}", "not a matched receipt: {datei}")))?;
    let links = datei.split('/').nth(2).and_then(|j| j.parse().ok()).map(links_rel).unwrap_or_default();
    let neu = std::fs::read_to_string(root.join(&links)).ok().and_then(|t| ohne_direktive(&t, datei)).ok_or_else(|| {
        DienstFehler::konflikt(t!(
            "keine Verknüpfung in {links} – der Beleg einer privaten Auslage gehört fest zu ihrer Buchung",
            "no link in {links} – the receipt of an expense paid privately always stays with its transaction"
        ))
    })?;
    b.daten.status = BelegStatus::Offen;
    b.daten.buchung = None;
    let jahr = b.daten.datum.map(|d| d.year().to_string()).unwrap_or_else(|| dateiname(datei).chars().take(4).collect());
    let mut a = Aenderungen::from([(links, Some(neu.into_bytes()))]);
    let b = verschieben(root, b, &format!("{}/{jahr}/{}", ablage::EINGANG, dateiname(datei)), &mut a)?;
    let betreff = format!("Zuordnung gelöst: {}", kurz(&b.daten, dateiname(datei)));
    let versioniert = anwenden(root, &k, commit, &a, (&betreff, &format!("{datei} → {}", b.datei)), || {
        // vorhandene Fehler im Journal sollen das Lösen nicht verhindern, der Beleg darf aber nicht fehlen
        match dienste::laden(root).fehler.iter().find(|f| f.meldung.contains(dateiname(datei))) {
            Some(f) => Err(DienstFehler::konflikt(t!("Der Beleg wird noch verwendet: {}", "The receipt is still in use: {}", f.meldung))),
            None => Ok(()),
        }
    })?;
    Ok(Geaendert { beleg: b.into(), versioniert })
}

// ---------------------------------------------------------------- Private Auslagen

/// Private Auslage eines Gesellschafters für die Firma
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Auslage {
    pub datum: NaiveDate,
    /// Bruttobetrag
    pub betrag: Decimal,
    pub lieferant: String,
    /// Buchungstext
    pub text: String,
    /// Aufwandskonto
    pub konto: String,
    /// 19 oder 7: Vorsteuer aufteilen; 0 oder leer: keine Vorsteuer
    #[serde(default)]
    pub ust_satz: Option<Decimal>,
    #[serde(default)]
    pub rechnungsnummer: Option<String>,
}

/// Beleg zur Auslage: neue Datei oder ein Beleg aus dem Eingang
pub enum AuslageBeleg {
    Neu(Datei),
    Eingang(String),
}

#[derive(Debug, Serialize)]
pub struct AuslageGebucht {
    pub beleg: BelegDto,
    /// Journaldatei mit der Buchung
    pub datei: String,
    #[serde(serialize_with = "geld")]
    pub netto: Decimal,
    #[serde(serialize_with = "geld")]
    pub vorsteuer: Decimal,
    pub hinweise: Vec<Text>,
    #[serde(flatten)]
    pub versioniert: Versioniert,
}

/// Bucht eine privat bezahlte Ausgabe: Aufwand (+ Vorsteuer) gegen `konten.gesellschafter_verrechnung`
/// in `journal/<jahr>/auslagen.beancount`; der Beleg kommt direkt nach `belege/rechnungen/<jahr>/`.
pub fn auslage_buchen(root: &Path, au: Auslage, beleg: AuslageBeleg, commit: bool) -> Ergebnis<AuslageGebucht> {
    let pflicht = |s: &str, feld: &str| sauber(Some(s.into())).ok_or_else(|| DienstFehler::ungueltig(t!("{feld} fehlt", "{feld} is missing")));
    let (lieferant, buchungstext, konto) = (pflicht(&au.lieferant, "lieferant")?, pflicht(&au.text, "text")?, pflicht(&au.konto, "konto")?);
    let satz = au.ust_satz.unwrap_or_default().normalize();
    let angaben = Angaben {
        datum: Some(au.datum),
        betrag: Some(au.betrag),
        lieferant: Some(lieferant.clone()),
        rechnungsnummer: au.rechnungsnummer,
        ust_satz: Some(satz),
        ..Default::default()
    }
    .pruefen()?;
    if au.betrag <= Decimal::ZERO {
        return Err(DienstFehler::ungueltig(t!("betrag muss größer als 0 sein", "betrag (amount) must be greater than 0")));
    }
    vorher_holen(root, commit)?;
    let k = dienste::konfig(root)?;
    let l = dienste::laden(root);
    fehlerfrei(&l)?;

    // Konten
    let gegen = &k.konten.gesellschafter_verrechnung;
    if !konto.starts_with("Expenses:") {
        return Err(DienstFehler::ungueltig(t!("{konto} ist kein Aufwandskonto (Expenses:…)", "{konto} is not an expense account (Expenses:…)")));
    }
    let vorsteuer_konto = if satz.is_zero() {
        None
    } else if satz == Decimal::from(19) {
        Some(k.konten.vorsteuer_19.clone())
    } else if satz == Decimal::from(7) {
        Some(k.konten.vorsteuer_7.clone().ok_or_else(|| {
            DienstFehler::konflikt(t!(
                "für 7 % Vorsteuer fehlt das Konto `vorsteuer_7` in belegbar.toml ([konten])",
                "7% input VAT (Vorsteuer) needs the account `vorsteuer_7` in belegbar.toml ([konten])"
            ))
        })?)
    } else {
        return Err(DienstFehler::ungueltig(t!("ust_satz: 19, 7 oder 0", "ust_satz (VAT rate): 19, 7 or 0")));
    };
    for (c, rolle) in [(Some(&konto), "konto"), (Some(gegen), "gesellschafter_verrechnung"), (vorsteuer_konto.as_ref(), "vorsteuer")] {
        if let Some(c) = c
            && l.konten.get(c).is_none_or(|(ab, _)| *ab > au.datum)
        {
            return Err(DienstFehler::konflikt(Text::neu(
                || format!("Konto {c} ({rolle}) ist am {} nicht eröffnet – erst im Kontenplan anlegen, z. B.: 2020-01-01 open {c} EUR", au.datum),
                || {
                    let tag = Tag(au.datum);
                    format!("account {c} ({rolle}) is not open on {tag} – add it to the chart of accounts first, e.g.: 2020-01-01 open {c} EUR")
                },
            )));
        }
    }

    // Beleg
    let mut a = Aenderungen::new();
    let mut hinweise = Vec::new();
    let jahr = au.datum.year();
    let ordner = format!("{}/{jahr}", ablage::RECHNUNGEN);
    let uebernehmen = |b: &mut Begleit| {
        // Angaben der Buchung gelten; was nur der Beleg weiß, bleibt
        let (nr, notiz) = (b.rechnungsnummer.take(), b.notiz.take());
        let w = std::mem::take(&mut b.waehrung);
        angaben.clone().setzen(b);
        b.rechnungsnummer = b.rechnungsnummer.take().or(nr);
        b.notiz = notiz;
        b.waehrung = if w.is_empty() { "EUR".into() } else { w };
        b.status = BelegStatus::Zugeordnet;
    };
    let beleg_betrag: Option<Decimal>;
    let beleg_steuer: Option<Decimal>;
    let mut b = match beleg {
        AuslageBeleg::Neu(d) => {
            let (mut b, endung) = aufnehmen(&d, angaben.clone(), None, &k.firma.name, &mut hinweise)?;
            if let Some(v) = gleicher_inhalt(root, &ablage::alle(root), &b.sha256) {
                return Err(DienstFehler::konflikt(t!("derselbe Beleg ist schon abgelegt: {}", "the same receipt is already there: {}", v.datei)));
            }
            (beleg_betrag, beleg_steuer) = (b.betrag, b.ust_betrag);
            uebernehmen(&mut b);
            let datei = format!("{ordner}/{}", ablage::dateiname(au.datum, &lieferant, &b.sha256, endung));
            let begleit = ablage::begleit_pfad(&datei);
            a.insert(datei.clone(), Some(d.daten));
            Beleg { datei, begleit, daten: b, fehler: None }
        }
        AuslageBeleg::Eingang(datei) => {
            let mut b = im_eingang(root, &datei)?;
            (beleg_betrag, beleg_steuer) = (b.daten.betrag, b.daten.ust_betrag);
            uebernehmen(&mut b.daten);
            let ziel = format!("{ordner}/{}", endgueltiger_name(root, &mut b, au.datum)?);
            verschieben(root, b, &ziel, &mut a)?
        }
    };
    if let Some(x) = beleg_betrag.filter(|x| *x != au.betrag) {
        hinweise.push(t!(
            "Der Beleg nennt {} {}, gebucht sind {} EUR",
            "The receipt says {} {}, but {} EUR were recorded",
            Zahl(x),
            b.daten.waehrung,
            Zahl(au.betrag)
        ));
    }

    // Beträge: netto kaufmännisch gerundet wie beim Import; nennt der Beleg die Steuer (Rundung je
    // Position), gilt sie, wenn sie höchstens 5 Cent abweicht
    let mut netto = au.betrag;
    if vorsteuer_konto.is_some() {
        netto = (au.betrag * Decimal::ONE_HUNDRED / (Decimal::ONE_HUNDRED + satz)).round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
        if let Some(s) = beleg_steuer.filter(|s| (au.betrag - netto - s).abs() <= Decimal::new(5, 2)) {
            netto = au.betrag - s;
        }
    }
    let vorsteuer = au.betrag - netto;

    // Buchung
    let mut t = format!("{} * {} {}\n  beleg_datei: {}\n  auslage: \"privat\"\n", au.datum, quote(&lieferant), quote(&buchungstext), quote(&b.datei));
    if let Some(nr) = &b.daten.rechnungsnummer {
        t.push_str(&format!("  rechnung: {}\n", quote(nr)));
    }
    let mut posten = |konto: &str, betrag: Decimal| t.push_str(&format!("  {konto:<40} {:>14}\n", format!("{betrag:.2} EUR")));
    posten(&konto, netto);
    if let Some(v) = &vorsteuer_konto {
        posten(v, vorsteuer);
    }
    posten(gegen, -au.betrag);
    t.push_str(&format!("\n{} document {konto} {}\n", au.datum, quote(&format!("../../{}", b.datei))));

    let journal = format!("journal/{jahr}/auslagen.beancount");
    anhaengen(root, &l, &journal, &format!("Private Auslagen {jahr} für die Firma (von Belegbar)"), &t, &mut a)?;
    b.daten.ust_betrag = vorsteuer_konto.is_some().then_some(vorsteuer);
    a.insert(b.begleit.clone(), Some(b.daten.als_text().into_bytes()));

    let betreff = format!("Private Auslage gebucht: {lieferant} {} €", komma(au.betrag));
    let versioniert = anwenden(root, &k, commit, &a, (&betreff, &format!("{buchungstext}\n{konto} gegen {gegen}\n{}", b.datei)), || {
        let l = dienste::laden(root);
        fehlerfrei(&l)?;
        let gebucht = l.buchungen().any(|x| x.meta.get("beleg_datei") == Some(&b.datei));
        if gebucht { Ok(()) } else { Err(DienstFehler::intern(t!("{journal} wird vom Journal nicht gelesen", "the journal doesn’t include {journal}"))) }
    })?;
    Ok(AuslageGebucht { beleg: b.into(), datei: journal, netto, vorsteuer, hinweise, versioniert })
}

/// Aufwandskonten für die Auswahl in der Oberfläche
pub fn aufwandskonten(root: &Path) -> Ergebnis<Vec<serde_json::Value>> {
    let k = dienste::konfig(root)?;
    Ok(dienste::laden(root)
        .konten
        .iter()
        .filter(|(n, _)| konto_passt(n, "Expenses") && **n != k.konten.ungeklaert)
        .map(|(n, (_, m))| serde_json::json!({ "konto": n, "name": m.get("name"), "skr04": m.get("skr04") }))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typ_nach_inhalt() {
        assert_eq!(endung(b"%PDF-1.7\n"), Some("pdf"));
        assert_eq!(endung(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(endung(b"\x89PNG\r\n\x1a\n.."), Some("png"));
        assert_eq!(endung(b"\xef\xbb\xbf  <?xml"), Some("xml"));
        assert_eq!(endung(b"MZ"), None);
        assert_eq!(endung(b""), None);
    }

    #[test]
    fn direktive_entfernen() {
        let eintrag = |n: &str| format!("\n{}", ablage::dokument_zeilen(NaiveDate::from_ymd_opt(2026, 2, 5).unwrap(), "Expenses:X", n, "k"));
        let text = format!("; Kopf\n{}{}{}", eintrag("belege/a.pdf"), eintrag("belege/b.pdf"), eintrag("belege/c.pdf"));
        let erwartet = format!("; Kopf\n{}{}", eintrag("belege/a.pdf"), eintrag("belege/c.pdf"));
        assert_eq!(ohne_direktive(&text, "belege/b.pdf").unwrap(), erwartet);
        assert_eq!(ohne_direktive(&text, "belege/d.pdf"), None);
    }

    #[test]
    fn angaben_pruefen() {
        let a = |b: &str| Angaben { betrag: Some(b.parse().unwrap()), ..Default::default() }.pruefen();
        assert!(a("11.90").is_ok() && a("11.900").is_ok());
        assert!(a("11.905").is_err());
        assert!(Angaben { waehrung: Some("Euro".into()), ..Default::default() }.pruefen().is_err());
        let s = Angaben { lieferant: Some(" A\n\tB ".into()), notiz: Some("  ".into()), ..Default::default() }.pruefen().unwrap();
        assert_eq!((s.lieferant.as_deref(), s.notiz), (Some("A B"), None), "keine Zeilenumbrüche ins Journal");
    }
}
