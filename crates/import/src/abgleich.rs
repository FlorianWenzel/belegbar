//! Gleicht die Umsätze einer Bankdatei mit dem Journal ab und plant die neuen Monatsdateien.
//!
//! Anders als PDF-Auszüge haben CAMT-, MT940- und CSV-Exporte beliebige Zeiträume, die sich überschneiden. Kein Umsatz
//! darf zweimal ins Journal, aber zwei wirklich gleiche am selben Tag müssen beide hinein.
//!
//! ## Die Regel
//!
//! Ein Kontoauszug nennt **alle** Buchungen eines Tages. Deshalb wird je Tag und Betrag **gezählt**, nicht am Text
//! verglichen – den schreiben PDF, CAMT, MT940 und CSV verschieden: Stehen für einen Tag und Betrag `j` Umsätze im
//! Journal und `e` in der Datei, sind `e − j` neu. Text und Ende-zu-Ende-Referenz entscheiden nur, *welche* das sind;
//! geht das nicht eindeutig, bricht der Import ab.
//!
//! Die Zählung stimmt nur, wenn Journal und Datei denselben Tag meinen. Das wird geprüft:
//!
//! - **Anfang:** Beginnt die Datei mitten am ersten Tag (ihr Anfangssaldo ist der Journalstand *nach* den Buchungen dieses
//!   Tages), gehören diese nicht dazu und zählen nicht mit.
//! - **Dazwischen:** Ein Umsatz im Journal, den die Datei nicht kennt, ist ein Widerspruch → Fehler. So fallen auch
//!   verschobene Buchungstage auf, statt doppelt gebucht zu werden.
//! - **Ende:** Am letzten Tag darf das Journal mehr enthalten (Export während des Tages). Dann – und wenn der letzte Tag noch
//!   nicht vorbei ist – prüft `balance` den Stand zu Beginn dieses Tages statt an seinem Ende.
//! - **Bestehende Saldenprüfungen** dürfen durch neue Umsätze nicht falsch werden. Einzige Ausnahme: Kommen am letzten Tag
//!   eines früheren Exports noch Umsätze dazu, rückt dessen `balance` auf den Beginn dieses Tages.
//!
//! Neue Umsätze landen je Monat in einer eigenen Datei (`<jahr>-<monat>.beancount`, sonst `-b`, `-c`, …). Mit `force`
//! werden genau die Dateien neu geschrieben, die aus derselben Datei (gleicher Inhalt) entstanden sind.

use crate::bankdatei::{self, Format, Kontoauszug, Salden, Saldoquelle, Umsatz};
use crate::fyrst::{self, Bewegung};
use crate::render::{self, BANK_ZEICHEN, eur};
use crate::{Optionen, Vorhaben, bekannte, klaerungen_zu, regelwerk, schluessel_zaehlen};
use anyhow::{Result, anyhow, bail};
use belegbar_core::konfig::HAUPTDATEI;
use belegbar_core::sprache::{Eur, Tag};
use belegbar_core::ustva::quote;
use belegbar_core::{Direktive, Konfig, Ledger, belege, konto_passt, t};
use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Ein Umsatz auf dem Bankkonto, wie er im Journal steht (oder in diesem Import geplant ist)
#[derive(Debug, Clone)]
pub struct Eintrag {
    datum: NaiveDate,
    betrag: Decimal,
    text: String,
    referenz: Option<String>,
    /// Schlüssel der Buchung, mit `#2` bei gleichen
    schluessel: String,
    datei: String,
    /// von Hand gegen Eigenkapital gebucht (Eröffnungsbilanz)
    eroeffnung: bool,
}

pub(crate) fn schluessel_roh(b: &Bewegung, banktext: &str) -> String {
    // wie aus dem gelesenen Journal: dort steht ' statt "
    belege::schluessel_aus(b.datum, b.betrag, &banktext.replace('"', "'"))
}

impl Eintrag {
    pub(crate) fn geplant(b: &Bewegung, banktext: &str, referenz: Option<&str>, datei: &str) -> Eintrag {
        Eintrag {
            datum: b.datum,
            betrag: b.betrag,
            text: banktext.to_string(),
            referenz: referenz.map(str::to_string),
            schluessel: schluessel_roh(b, banktext),
            datei: datei.to_string(),
            eroeffnung: false,
        }
    }

    fn roh(&self) -> &str {
        self.schluessel.split('#').next().unwrap_or("")
    }
}

/// Saldenprüfung, die auf einen früheren Tag rückt
#[derive(Debug, Clone)]
pub struct Verschoben {
    datei: String,
    alt: NaiveDate,
    neu: NaiveDate,
    betrag: Decimal,
}

#[derive(Debug, Clone)]
struct Pruefung {
    datum: NaiveDate,
    betrag: Decimal,
    datei: String,
}

/// Bankkonto laut Journal, einschließlich der schon geplanten Dateien dieses Imports
struct Buch {
    eintraege: Vec<Eintrag>,
    pruefungen: Vec<Pruefung>,
    eroeffnet: NaiveDate,
    ledger: Ledger,
}

impl Buch {
    fn lesen(root: &Path, bank: &str, frueher: &[Vorhaben]) -> Result<Buch> {
        let ledger = Ledger::load(&root.join(HAUPTDATEI));
        if ledger.lesefehler > 0 {
            let f = &ledger.fehler[0];
            bail!(t!(
                "das Journal ist nicht vollständig lesbar ({}:{}: {}) – bitte erst beheben, sonst ließen sich doppelte Umsätze nicht erkennen",
                "the journal can’t be read completely ({}:{}: {}) – please fix that first, otherwise duplicates couldn’t be detected",
                belege::relativ(root, &f.quelle.datei),
                f.quelle.zeile,
                f.meldung
            ));
        }
        let Some((eroeffnet, _)) = ledger.konten.get(bank) else {
            bail!(t!("das Bankkonto {bank} ist nicht eröffnet", "the bank account {bank} is not opened"));
        };
        let eroeffnet = *eroeffnet;
        let mut eintraege: Vec<Eintrag> = belege::schluessel_alle(&ledger, bank)
            .into_iter()
            .filter(|(_, b)| b.postings.iter().any(|p| konto_passt(&p.konto, bank)))
            .map(|(schluessel, b)| Eintrag {
                datum: b.datum,
                betrag: b.betrag(bank),
                text: b.meta.get("bank").cloned().unwrap_or_else(|| format!("{} {}", b.payee, b.text)),
                referenz: b.meta.get("referenz").cloned(),
                schluessel,
                datei: belege::relativ(root, &b.quelle.datei),
                eroeffnung: !b.meta.contains_key("bank") && b.postings.iter().any(|p| p.konto.starts_with("Equity:")),
            })
            .collect();
        let mut pruefungen: Vec<Pruefung> = ledger
            .direktiven
            .iter()
            .filter_map(|d| match d {
                Direktive::Saldo { datum, konto, betrag, quelle } if konto == bank => {
                    Some(Pruefung { datum: *datum, betrag: *betrag, datei: belege::relativ(root, &quelle.datei) })
                }
                _ => None,
            })
            .collect();
        for v in frueher {
            for x in &v.verschoben {
                for p in pruefungen.iter_mut().filter(|p| p.datei == x.datei && p.datum == x.alt) {
                    (p.datum, p.betrag) = (x.neu, x.betrag);
                }
            }
            if v.schreiben {
                eintraege.retain(|e| e.datei != v.datei_rel);
                pruefungen.retain(|p| p.datei != v.datei_rel);
                eintraege.extend(v.eintraege.iter().cloned());
                pruefungen.extend(v.saldo.map(|(datum, betrag)| Pruefung { datum, betrag, datei: v.datei_rel.clone() }));
            }
        }
        Ok(Buch { eintraege, pruefungen, eroeffnet, ledger })
    }

    /// Stand zu Beginn des Tages
    fn stand(&self, tag: NaiveDate) -> Decimal {
        self.eintraege.iter().filter(|e| e.datum < tag).map(|e| e.betrag).sum()
    }
}

// ---------------------------------------------------------------- Zuordnen

/// Ähnlichkeit zweier Banktexte: 500 gleich, sonst Anteil gemeinsamer Wörter (0–100)
fn aehnlich(a: &str, b: &str) -> u32 {
    let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (na, nb) = (norm(a), norm(b));
    if na == nb {
        return 500;
    }
    let woerter = |s: &str| -> HashSet<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(str::to_string).collect()
    };
    let (wa, wb) = (woerter(a), woerter(b));
    // Wörter können am Zeilenumbruch getrennt oder zusammengezogen sein
    let gemeinsam = wa.iter().filter(|w| nb.contains(w.as_str())).count().max(wb.iter().filter(|w| na.contains(w.as_str())).count());
    let n = wa.len().min(wb.len());
    if n == 0 { 0 } else { (gemeinsam * 100 / n).min(100) as u32 }
}

/// Ordnet jedem Umsatz der Datei höchstens einen Eintrag im Journal zu (Regel siehe oben). Ergebnis je Umsatz: Nummer des
/// Eintrags. `bevorzugt` sind Einträge, die aus derselben Datei stammen.
fn zuordnen(umsaetze: &[Umsatz], buch: &[Eintrag], zaehlt: &[bool], bevorzugt: &[bool]) -> Result<Vec<Option<usize>>> {
    let mut gruppen: BTreeMap<(NaiveDate, Decimal), (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (i, u) in umsaetze.iter().enumerate() {
        gruppen.entry((u.b.datum, u.b.betrag.normalize())).or_default().0.push(i);
    }
    for (j, e) in buch.iter().enumerate().filter(|(j, _)| zaehlt[*j]) {
        if let Some(g) = gruppen.get_mut(&(e.datum, e.betrag.normalize())) {
            g.1.push(j);
        }
    }
    let mut v = vec![None; umsaetze.len()];
    for ((datum, betrag), (us, es)) in gruppen {
        let punkte = |i: usize, j: usize| {
            let (u, e) = (&umsaetze[i], &buch[j]);
            let gleich = matches!((&u.referenz, &e.referenz), (Some(a), Some(b)) if a == b);
            if gleich { 1000 } else { aehnlich(&render::bank_text(&u.b), &e.text) }
        };
        let mut paare: Vec<(u32, bool, usize, usize)> =
            us.iter().flat_map(|i| es.iter().map(|j| (punkte(*i, *j), bevorzugt[*j], *i, *j)).collect::<Vec<_>>()).collect();
        paare.sort_by(|a, b| (b.0, b.1, a.2, a.3).cmp(&(a.0, a.1, b.2, b.3)));
        let mut belegt = HashSet::new();
        for (_, _, i, j) in &paare {
            if v[*i].is_none() && !belegt.contains(j) {
                v[*i] = Some(*j);
                belegt.insert(*j);
            }
        }
        // Bleibt einer übrig, der genauso gut gepasst hätte, aber anders heißt?
        for i in us.iter().filter(|i| v[**i].is_none()) {
            for k in &us {
                if let Some(j) = v[*k]
                    && punkte(*i, j) == punkte(*k, j)
                    && render::bank_text(&umsaetze[*i].b) != render::bank_text(&umsaetze[*k].b)
                {
                    bail!(t!(
                        "am {} gibt es mehrere Umsätze über {}, und es lässt sich nicht erkennen, welcher schon gebucht ist: „{}\", „{}\"",
                        "on {} there are several transactions of {}, and it is unclear which one is already in the journal: “{}”, “{}”",
                        Tag(datum),
                        Eur(betrag),
                        umsaetze[*k].b.text(),
                        umsaetze[*i].b.text()
                    ));
                }
            }
        }
    }
    Ok(v)
}

// ---------------------------------------------------------------- Planen

/// Ein FYRST-PDF, dessen Zeitraum sich mit Umsätzen aus anderen Formaten überschneidet
pub(crate) fn aus_pdf(a: fyrst::Auszug) -> Kontoauszug {
    Kontoauszug {
        format: Format::Pdf,
        endung: "pdf",
        konto: a.iban,
        von: a.bewegungen.iter().map(|b| b.datum).chain([a.von]).min().unwrap_or(a.von),
        bis: a.bis,
        salden: Some(Salden { alt: a.alter_saldo, neu: a.neuer_saldo, quelle: Saldoquelle::Datei }),
        umsaetze: a.bewegungen.into_iter().map(|b| Umsatz { b, referenz: None, einzel: vec![] }).collect(),
        hinweise: vec![],
    }
}

/// `b`, `c`, …, `z`, `ba`, `bb`, …
fn anhaengsel() -> impl Iterator<Item = String> {
    let az = || 'a'..='z';
    ('b'..='z').map(|c| c.to_string()).chain(('b'..='z').flat_map(move |a| az().map(move |b| format!("{a}{b}"))))
}

fn monatsende(tag: NaiveDate) -> NaiveDate {
    let (j, m) = if tag.month() == 12 { (tag.year() + 1, 1) } else { (tag.year(), tag.month() + 1) };
    NaiveDate::from_ymd_opt(j, m, 1).and_then(|d| d.pred_opt()).expect("gültiges Datum")
}

fn liste(e: &[&Eintrag]) -> String {
    let mut s = e.iter().take(3).map(|e| format!("{} {} „{}\"", Tag(e.datum), Eur(e.betrag), e.text.chars().take(50).collect::<String>())).collect::<Vec<_>>().join("; ");
    if e.len() > 3 {
        s.push_str(" …");
    }
    s
}

fn konto_pruefen(k: &Kontoauszug, konfig: &Konfig, bekannt: &[crate::Vorhanden]) -> Result<Option<belegbar_core::Text>> {
    let eingerichtet = konfig.import.iban.as_deref().and_then(belegbar_core::konfig::iban_normal);
    match (&k.konto, eingerichtet) {
        (Some(d), Some(i)) if !bankdatei::konto_gleich(d, &i) => bail!(bankdatei::anderes_konto(d, &i)),
        (None, Some(i)) => Ok(Some(t!(
            "Die Datei nennt kein Konto; ob sie zu {i} gehört, konnte Belegbar nicht prüfen.",
            "The file doesn’t name an account, so Belegbar couldn’t check that it belongs to {i}."
        ))),
        (Some(d), None) => match bekannt.iter().find(|b| b.konto.as_deref().is_some_and(|x| !bankdatei::konto_gleich(d, x))) {
            Some(b) => {
                let x = b.konto.as_deref().unwrap_or_default();
                bail!(t!(
                    "die Datei gehört zum Konto {d}, {} aber zu {x}. Ist es das richtige Konto, bitte unter [import] in belegbar.toml als `iban` eintragen",
                    "the file belongs to account {d}, but {} belongs to {x}. If it is the right account, please enter it as `iban` under [import] in belegbar.toml",
                    b.datei_rel
                ))
            }
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Plant die Monatsdateien für einen gelesenen Kontoauszug; `daten` ist die Datei selbst.
pub(crate) fn planen(root: &Path, k: Kontoauszug, daten: Vec<u8>, o: &Optionen, konfig: &Konfig, frueher: &[Vorhaben]) -> Result<Vec<Vorhaben>> {
    let regeln = regelwerk(konfig)?;
    let bank = konfig.konten.bank.as_str();
    let bekannt = bekannte(root, frueher)?;
    let mut hinweise = k.hinweise.clone();
    hinweise.extend(konto_pruefen(&k, konfig, &bekannt)?);
    let buch = Buch::lesen(root, bank, frueher)?;
    let daten = Arc::new(daten);
    if let Some(u) = k.umsaetze.first()
        && u.b.datum < buch.eroeffnet
    {
        bail!(t!(
            "die Datei enthält Umsätze ab dem {}, das Bankkonto ist aber erst ab {} eröffnet – bitte erst ab diesem Tag exportieren",
            "the file has transactions from {}, but the bank account is only opened from {} – please export from that day on",
            Tag(u.b.datum),
            Tag(buch.eroeffnet)
        ));
    }

    // Monatsdateien aus genau dieser Datei
    let aus_gleicher = |b: &crate::Vorhanden| {
        let Some(rel) = b.beleg_rel.as_deref().filter(|r| belege::pfad_sicher(r)) else { return false };
        if let Some(v) = frueher.iter().find(|v| v.beleg_rel == rel && v.inhalt.is_some()) {
            return v.inhalt.as_ref() == Some(&daten);
        }
        let p = root.join(rel);
        std::fs::metadata(&p).is_ok_and(|m| m.len() == daten.len() as u64) && std::fs::read(&p).is_ok_and(|i| i == *daten)
    };
    let eigene: Vec<&crate::Vorhanden> = bekannt.iter().filter(|b| aus_gleicher(b)).collect();
    let eigene_dateien: BTreeSet<&str> = eigene.iter().map(|b| b.datei_rel.as_str()).collect();
    let in_eigener = |e: &Eintrag| eigene_dateien.contains(e.datei.as_str());
    let force = o.force && !eigene.iter().any(|b| b.geplant);

    // Anfang: gehört der erste Tag im Journal zur Datei oder liegt er davor?
    let vor = buch.stand(k.von);
    let am_ersten: Vec<&Eintrag> = buch.eintraege.iter().filter(|e| e.datum == k.von && !in_eigener(e)).collect();
    let summe_erster: Decimal = am_ersten.iter().map(|e| e.betrag).sum();
    let (mut davor, mut stimmig) = (false, false);
    if let Some(s) = k.salden {
        stimmig = s.alt == vor;
        davor = !stimmig && !am_ersten.is_empty() && s.alt == vor + summe_erster;
        stimmig |= davor;
        if !stimmig {
            let leer = !buch.eintraege.iter().any(|e| e.datum <= k.von && !in_eigener(e));
            let meldung = t!(
                "Laut {} steht das Konto am {} auf {}, laut Journal auf {}. Fehlt davor ein Auszug oder der Anfangsbestand?",
                "According to {}, the balance on {} is {}, but {} in the journal. Is an earlier statement or the opening balance missing?",
                if s.quelle == Saldoquelle::Eingabe { t!("eingegebenem Schlusssaldo", "the closing balance you entered") } else { t!("Datei", "the file") },
                Tag(k.von),
                Eur(s.alt),
                Eur(vor)
            );
            if s.quelle == Saldoquelle::Eingabe && !leer {
                bail!(t!(
                    "{meldung} Bitte den Schlusssaldo prüfen oder ohne Saldenprüfung importieren.",
                    "{meldung} Please check the closing balance or import without a balance check."
                ));
            }
            hinweise.push(meldung);
        }
    }
    let im_zeitraum = |e: &Eintrag| e.datum >= k.von && e.datum <= k.bis && !(davor && e.datum == k.von && !in_eigener(e));
    let zaehlt: Vec<bool> = buch.eintraege.iter().map(im_zeitraum).collect();
    let bevorzugt: Vec<bool> = buch.eintraege.iter().map(in_eigener).collect();
    let zugeordnet = zuordnen(&k.umsaetze, &buch.eintraege, &zaehlt, &bevorzugt)?;

    // Was im Journal steht, die Datei aber nicht kennt
    let gefunden: HashSet<usize> = zugeordnet.iter().flatten().copied().collect();
    let uebrig: Vec<&Eintrag> =
        (0..buch.eintraege.len()).filter(|j| zaehlt[*j] && !gefunden.contains(j) && !(force && bevorzugt[*j])).map(|j| &buch.eintraege[j]).collect();
    let neu_sind: Vec<&Umsatz> = k.umsaetze.iter().zip(&zugeordnet).filter(|(_, z)| z.is_none()).map(|(u, _)| u).collect();
    let nah = |e: &Eintrag| neu_sind.iter().any(|u| u.b.betrag == e.betrag && (u.b.datum - e.datum).num_days().abs() <= 4);
    let erlaubt = |e: &Eintrag| !nah(e) && (e.eroeffnung || e.datum == k.bis || (e.datum == k.von && k.salden.is_some() && !stimmig));
    let widerspruch: Vec<&Eintrag> = uebrig.iter().copied().filter(|e| !erlaubt(e)).collect();
    if !widerspruch.is_empty() {
        bail!(t!(
            "im Journal stehen im Zeitraum {} – {} Umsätze, die in der Datei fehlen: {}. Vielleicht weicht ein Buchungstag oder Betrag ab. \
             Damit nichts doppelt gebucht wird, bitte nur Umsätze nach dem letzten schon importierten Tag exportieren",
            "the journal has transactions between {} and {} that are missing in the file: {}. A booking date or amount may differ. \
             To avoid booking anything twice, please only export transactions after the last day already imported",
            Tag(k.von),
            Tag(k.bis),
            belegbar_core::Text::beide(|| liste(&widerspruch))
        ));
    }
    // derselbe Umsatz kurz vor Beginn der Datei, und genau um ihn weicht der Anfangssaldo ab
    if let Some(s) = k.salden.filter(|_| !stimmig)
        && let Some(e) = buch.eintraege.iter().find(|e| e.datum < k.von && vor - e.betrag == s.alt && nah(e))
    {
        bail!(t!(
            "ein Umsatz der Datei steht schon mit anderem Datum im Journal: {}",
            "a transaction in the file is already in the journal with a different date: {}",
            belegbar_core::Text::beide(|| liste(&[e]))
        ));
    }
    let abweichend = k
        .umsaetze
        .iter()
        .zip(&zugeordnet)
        .filter_map(|(u, z)| z.map(|j| (u, &buch.eintraege[j])))
        .filter(|(u, e)| !matches!((&u.referenz, &e.referenz), (Some(a), Some(b)) if a == b) && aehnlich(&render::bank_text(&u.b), &e.text) == 0)
        .count();
    if abweichend > 0 {
        hinweise.push(t!(
            "{abweichend} Umsätze gelten wegen Tag und Betrag als schon gebucht, obwohl der Text im Journal ganz anders lautet.",
            "{abweichend} transactions count as already booked because of their date and amount, although the text in the journal is completely different."
        ));
    }

    // Zu schreiben: alles Neue, mit `force` auch, was aus derselben Datei stammt
    let mut monate: BTreeMap<(i32, u32), Vec<usize>> = BTreeMap::new();
    let monat = |d: NaiveDate| (d.year(), d.month());
    for (i, z) in zugeordnet.iter().enumerate() {
        if z.is_none_or(|j| force && bevorzugt[j]) {
            monate.entry(monat(k.umsaetze[i].b.datum)).or_default().push(i);
        }
    }
    let mut ziel: BTreeMap<(i32, u32), String> = BTreeMap::new();
    if force {
        for b in &eigene {
            if let Some((von, _)) = b.zeitraum {
                monate.entry(monat(von)).or_default();
                ziel.insert(monat(von), b.datei_rel.clone());
            }
        }
    }
    // ein Auszug ganz ohne Umsätze bestätigt immerhin den Saldo
    if k.umsaetze.is_empty()
        && k.salden.is_some()
        && let Some(tag) = k.bis.succ_opt()
        && !buch.pruefungen.iter().any(|p| p.datum == tag)
    {
        monate.entry(monat(k.bis)).or_default();
    }
    let doppelt = zugeordnet.iter().flatten().filter(|j| !(force && bevorzugt[**j])).count();

    let beleg_rel = eigene.iter().find_map(|b| b.beleg_rel.clone()).map(Ok).unwrap_or_else(|| beleg_name(root, &k, "", &daten, frueher))?;
    let vorhaben = |von, bis, datei_rel: String| Vorhaben {
        quelle: PathBuf::new(),
        monat: format!("{}-{:02}", NaiveDate::year(&bis), NaiveDate::month(&bis)),
        von,
        bis,
        beleg_rel: beleg_rel.clone(),
        datei_rel,
        beleg_kopieren: false,
        schreiben: false,
        buchungen: 0,
        offen: 0,
        text: String::new(),
        format: k.format,
        doppelt: 0,
        ohne_saldo: k.salden.is_none(),
        hinweise: vec![],
        inhalt: Some(daten.clone()),
        anhang: None,
        aendern: vec![],
        verschoben: vec![],
        eintraege: vec![],
        saldo: None,
    };
    if monate.is_empty() {
        if o.force && eigene.is_empty() {
            hinweise.push(t!(
                "Alle Umsätze stammen aus anderen Dateien. „Überschreiben\" ersetzt nur Importe genau derselben Datei.",
                "All transactions came from other files. “Overwrite” only replaces imports of exactly the same file."
            ));
        }
        if o.auszug_pdf.is_some() {
            hinweise.push(t!("Das zusätzliche PDF wurde nicht abgelegt, weil nichts Neues importiert wurde.", "The extra PDF was not filed because nothing new was imported."));
        }
        let datei = zugeordnet.iter().flatten().next().map(|j| buch.eintraege[*j].datei.clone());
        let datei = datei.or_else(|| eigene.first().map(|b| b.datei_rel.clone())).unwrap_or_else(|| beleg_rel.clone());
        return Ok(vec![Vorhaben { buchungen: k.umsaetze.len(), doppelt: k.umsaetze.len(), hinweise, ..vorhaben(k.von, k.bis, datei) }]);
    }

    // Am letzten Tag kann noch etwas fehlen: Er ist nicht vorbei, oder das Journal weiß schon mehr
    let letzter_offen = k.bis >= chrono::Local::now().date_naive() || uebrig.iter().any(|e| e.datum == k.bis);
    let stand_ab = |s: Salden, tag: NaiveDate| s.alt + k.umsaetze.iter().filter(|u| u.b.datum < tag).map(|u| u.b.betrag).sum::<Decimal>();
    let bleibt: Vec<&Eintrag> = buch.eintraege.iter().filter(|e| !(force && in_eigener(e))).collect();
    let mut fertig: Vec<Vorhaben> = Vec::new();
    let mehrere_monate = monat(k.von) != monat(k.bis);
    let letzter_monat = *monate.keys().last().expect("nicht leer");
    for ((jahr, m), nummern) in &monate {
        let erster = NaiveDate::from_ymd_opt(*jahr, *m, 1).expect("gültiges Datum");
        let (von, bis) = (erster.max(k.von), monatsende(erster).min(k.bis));
        let datei_rel = match ziel.get(&(*jahr, *m)) {
            Some(d) => d.clone(),
            None => {
                let frei = |d: &String| !bekannt.iter().any(|b| b.datei_rel == *d) && !root.join(d).exists();
                let basis = format!("journal/{jahr}/{jahr}-{m:02}");
                std::iter::once(format!("{basis}.beancount"))
                    .chain(anhaengsel().map(|z| format!("{basis}-{z}.beancount")))
                    .find(frei)
                    .ok_or_else(|| anyhow!(t!("zu viele Auszüge im Monat {jahr}-{m:02}", "too many statements in the month {jahr}-{m:02}")))?
            }
        };
        if !buch.ledger.eingebunden(&root.join(&datei_rel)) {
            bail!(t!(
                "{HAUPTDATEI} bindet {datei_rel} nicht ein – bitte `include \"journal/*/[0-9]*.beancount\"` ergänzen",
                "{HAUPTDATEI} doesn’t include {datei_rel} – please add `include \"journal/*/[0-9]*.beancount\"`"
            ));
        }
        let mut v = vorhaben(von, bis, datei_rel.clone());

        // Schlüssel und Texte: Ein gleicher Umsatz in einer *anderen* Datei bekäme sonst je nach Dateireihenfolge „#2"
        // und damit den Beleg oder die Klärung des anderen.
        let mut zaehler: HashMap<String, usize> = HashMap::new();
        let mut schluessel = Vec::new();
        for i in nummern {
            let u = &k.umsaetze[*i];
            let mut text = render::bank_text(&u.b);
            let fremd = |t: &str| {
                let roh = schluessel_roh(&u.b, t);
                bleibt.iter().any(|e| e.roh() == roh) || fertig.iter().flat_map(|f: &Vorhaben| &f.eintraege).any(|e| e.roh() == roh)
            };
            let mut n = 2;
            while fremd(&text) {
                text = format!("{} ({n})", u.b.text().chars().take(BANK_ZEICHEN - 8).collect::<String>());
                n += 1;
            }
            let roh = schluessel_zaehlen(&mut zaehler, schluessel_roh(&u.b, &text));
            schluessel.push(zugeordnet[*i].map_or(roh, |j| buch.eintraege[j].schluessel.clone()));
            v.eintraege.push(Eintrag::geplant(&u.b, &text, u.referenz.as_deref(), &datei_rel));
        }
        let bewegungen: Vec<&Bewegung> = nummern.iter().map(|i| &k.umsaetze[*i].b).collect();
        let andere: Vec<&str> = bleibt.iter().map(|e| e.schluessel.as_str()).collect();
        let klaerungen = klaerungen_zu(root, &schluessel, &bewegungen, &andere)?;

        let letzter = (*jahr, *m) == letzter_monat;
        let mut kopf = vec![
            format!("; {}-Kontoauszug {}–{}", k.format.kuerzel(), von.format("%d.%m.%Y"), bis.format("%d.%m.%Y")),
            format!("; Quelle: {beleg_rel}"),
        ];
        if let Some(s) = k.salden {
            let (alt, neu) = (stand_ab(s, von), stand_ab(s, bis.succ_opt().unwrap_or(bis)));
            let wie = match s.quelle {
                Saldoquelle::Datei => "vom Importer gegen die Umsätze geprüft",
                Saldoquelle::Eingabe => "Schlusssaldo von Hand eingegeben, alter Saldo daraus berechnet",
            };
            kopf.push(format!("; Alter Saldo {alt:.2} · Neuer Saldo {neu:.2} — {wie}"));
            let tag = if bis == k.bis && letzter_offen { bis } else { bis.succ_opt().unwrap_or(bis) };
            v.saldo = Some((tag, stand_ab(s, tag)));
        } else {
            kopf.push("; Ohne Kontostand importiert — nicht gegen einen Saldo geprüft".into());
        }
        kopf.extend(k.konto.iter().map(|k| format!("; Konto: {k}")));
        if mehrere_monate {
            kopf.push(format!("; Teil des Exports vom {} bis {}", k.von.format("%d.%m.%Y"), k.bis.format("%d.%m.%Y")));
        }
        kopf.push(String::new());
        let mut out = kopf;
        for ((i, e), kl) in nummern.iter().zip(&v.eintraege).zip(&klaerungen) {
            let u = &k.umsaetze[*i];
            let mut zusatz: Vec<(String, String)> = u.referenz.iter().map(|r| ("referenz".to_string(), r.clone())).collect();
            zusatz.extend(u.einzel.iter().take(50).enumerate().map(|(n, e)| (format!("einzel-{}", n + 1), e.chars().take(200).collect())));
            out.extend(render::buchung_zeilen(&u.b, &e.text, &zusatz, &beleg_rel, &regeln, bank, kl.as_ref()));
        }
        out.push(format!("{bis} document {bank} {}", quote(&format!("../../{beleg_rel}"))));
        if k.salden.is_none() {
            out.push("  saldo: \"ungeprueft\"".into());
        }
        // zusätzliche PDFs: früher angehängte bleiben
        if force && let Ok(alt) = std::fs::read_to_string(root.join(&datei_rel)) {
            let haupt = format!("\"../../{beleg_rel}\"");
            let muster = format!(" document {bank} \"../../belege/bank/");
            out.extend(alt.lines().filter(|z| z.get(10..).is_some_and(|r| r.starts_with(&muster)) && !z.ends_with(&haupt)).map(str::to_string));
        }
        if letzter && let Some(pdf) = &o.auszug_pdf {
            if bankdatei::erkennen(pdf)? != bankdatei::Art::Pdf {
                bail!(t!("das zusätzliche Dokument ist kein PDF", "the extra document is not a PDF"));
            }
            let pdf = Arc::new(pdf.clone());
            let rel = beleg_name(root, &Kontoauszug { endung: "pdf", ..k.clone() }, "_Auszug", &pdf, frueher)?;
            let zeile = format!("{bis} document {bank} {}", quote(&format!("../../{rel}")));
            if !out.contains(&zeile) {
                out.push(zeile);
            }
            v.anhang = Some((rel, pdf));
        }
        out.extend(v.saldo.map(|(tag, b)| format!("{tag} balance {bank} {}", eur(b))));
        out.push(String::new());
        v.text = out.join("\n");
        v.schreiben = true;
        v.buchungen = nummern.len();
        v.offen = bewegungen.iter().zip(&klaerungen).filter(|(b, kl)| kl.as_ref().map_or_else(|| !regeln.vorschlag(b).sicher, |x| x.offen)).count();
        fertig.push(v);
    }
    pruefungen_abgleichen(root, &buch, &bleibt, &mut fertig, &neu_sind, &bekannt, frueher, bank, stimmig, &mut hinweise)?;
    let erste = &mut fertig[0];
    erste.beleg_kopieren = true;
    erste.doppelt = doppelt;
    erste.hinweise = hinweise;
    Ok(fertig)
}

/// Freier Name für die abgelegte Datei; dieselbe Datei behält ihren.
fn beleg_name(root: &Path, k: &Kontoauszug, zusatz: &str, daten: &Arc<Vec<u8>>, frueher: &[Vorhaben]) -> Result<String> {
    let basis = format!("belege/bank/{}/Kontoauszug_{}_bis_{}_{}{zusatz}", k.bis.year(), k.von, k.bis, k.format.kuerzel());
    (1..1000)
        .map(|n| if n == 1 { format!("{basis}.{}", k.endung) } else { format!("{basis}-{n}.{}", k.endung) })
        .find(|rel| {
            let geplant = frueher.iter().flat_map(|v| v.anhang.iter().map(|(r, d)| (r, d)).chain(v.inhalt.iter().map(|d| (&v.beleg_rel, d)))).find(|(r, _)| *r == rel);
            match geplant {
                Some((_, d)) => d == daten,
                None => std::fs::read(root.join(rel)).map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |d| d == **daten),
            }
        })
        .ok_or_else(|| anyhow!(t!("zu viele Dateien für denselben Zeitraum", "too many files for the same period")))
}

/// Neue Umsätze dürfen keine Saldenprüfung brechen, die bisher stimmte (Ausnahme siehe oben), und die eigenen müssen
/// aufgehen, wenn schon der Anfangssaldo zum Journal passt.
#[allow(clippy::too_many_arguments)]
fn pruefungen_abgleichen(
    root: &Path,
    buch: &Buch,
    bleibt: &[&Eintrag],
    fertig: &mut [Vorhaben],
    neu: &[&Umsatz],
    bekannt: &[crate::Vorhanden],
    frueher: &[Vorhaben],
    bank: &str,
    stimmig: bool,
    hinweise: &mut Vec<belegbar_core::Text>,
) -> Result<()> {
    let geschrieben: Vec<Eintrag> = fertig.iter().flat_map(|v| v.eintraege.iter().cloned()).collect();
    let nachher = |tag: NaiveDate| bleibt.iter().copied().chain(&geschrieben).filter(|e| e.datum < tag).map(|e| e.betrag).sum::<Decimal>();
    for v in fertig.iter() {
        if let Some((tag, b)) = v.saldo.filter(|_| stimmig)
            && nachher(tag) != b
        {
            bail!(t!(
                "nach dem Import stünde das Konto am {} im Journal auf {} statt auf {}",
                "after the import the balance on {} would be {} in the journal instead of {}",
                Tag(tag),
                Eur(nachher(tag)),
                Eur(b)
            ));
        }
    }
    let eigene: BTreeSet<String> = fertig.iter().map(|v| v.datei_rel.clone()).collect();
    for p in buch.pruefungen.iter().filter(|p| !eigene.contains(&p.datei)) {
        if buch.stand(p.datum) != p.betrag || nachher(p.datum) == p.betrag {
            continue;
        }
        let vortag = p.datum.pred_opt().unwrap_or(p.datum);
        let nur_am_vortag = neu.iter().filter(|u| u.b.datum < p.datum).all(|u| u.b.datum == vortag);
        let verschiebbar = bekannt.iter().any(|b| b.datei_rel == p.datei && b.anderes_format);
        let alt = format!("{} balance {bank} ", p.datum);
        // neuester Stand der Datei: in diesem Import geändert oder geplant, sonst von der Platte
        let geaendert = fertig[0].aendern.iter().chain(frueher.iter().rev().flat_map(|v| &v.aendern)).find(|(d, _)| *d == p.datei).map(|(_, t)| t.clone());
        let geplant = || frueher.iter().rev().find(|v| v.schreiben && v.datei_rel == p.datei).map(|v| v.text.clone());
        let text = geaendert.or_else(geplant).or_else(|| std::fs::read_to_string(root.join(&p.datei)).ok()).unwrap_or_default();
        if !nur_am_vortag || !verschiebbar || !text.lines().any(|z| z.starts_with(&alt)) {
            bail!(t!(
                "das Journal ist bis {} gegen den Saldo {} geprüft ({}); mit den neuen Umsätzen davor würde er nicht mehr stimmen",
                "the journal is checked against the balance {1} up to {0} ({2}); with the new transactions before that, it would no longer match",
                Tag(vortag),
                Eur(p.betrag),
                p.datei
            ));
        }
        let betrag = nachher(vortag);
        let neue_zeile = format!("{vortag} balance {bank} {}", eur(betrag));
        let text = text.split_inclusive('\n').map(|z| if z.starts_with(&alt) { format!("{neue_zeile}{}", if z.ends_with('\n') { "\n" } else { "" }) } else { z.to_string() }).collect::<String>();
        fertig[0].aendern.retain(|(d, _)| *d != p.datei);
        fertig[0].aendern.push((p.datei.clone(), text));
        fertig[0].verschoben.push(Verschoben { datei: p.datei.clone(), alt: p.datum, neu: vortag, betrag });
        hinweise.push(t!(
            "Am {} kamen nach dem früheren Export noch Umsätze dazu; dessen Saldenprüfung in {} gilt jetzt für den Beginn dieses Tages.",
            "More transactions were booked on {} after the earlier export; its balance check in {} now applies to the start of that day.",
            Tag(vortag),
            p.datei
        ));
    }
    Ok(())
}
