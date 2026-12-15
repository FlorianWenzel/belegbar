//! Lädt ein Journal und prüft es: Soll = Haben, Konten eröffnet, Salden laut
//! Kontoauszug, Dokumente vorhanden.

use crate::model::*;
use crate::sprache::Text;
use crate::{parse, t};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Fehler {
    pub quelle: Quelle,
    pub meldung: Text,
}

#[derive(Debug, Default)]
pub struct Ledger {
    pub direktiven: Vec<Direktive>,
    pub fehler: Vec<Fehler>,
    /// Kontoname → (Eröffnungsdatum, Metadaten wie `skr04`)
    pub konten: BTreeMap<String, (NaiveDate, Meta)>,
    includes: Vec<String>,
    /// Anzahl der Zeilen, die sich nicht lesen ließen (dann fehlen womöglich Buchungen)
    pub lesefehler: usize,
}

impl Ledger {
    pub fn load(haupt: &Path) -> Ledger {
        let mut erg = parse::Ergebnis::default();
        parse::datei(haupt, &mut erg);
        let mut l = Ledger {
            lesefehler: erg.fehler.len(),
            direktiven: erg.direktiven,
            fehler: erg
                .fehler
                .into_iter()
                .map(|f| Fehler { quelle: f.quelle, meldung: f.meldung })
                .collect(),
            konten: BTreeMap::new(),
            includes: erg.includes,
        };
        // Stabil nach Datum; innerhalb eines Tages bleibt die Dateireihenfolge
        l.direktiven.sort_by_key(|d| d.datum());
        l.pruefen();
        l
    }

    fn fehler(&mut self, quelle: &Quelle, meldung: Text) {
        self.fehler.push(Fehler { quelle: quelle.clone(), meldung });
    }

    fn pruefen(&mut self) {
        // 1. Konten (jedes nur einmal eröffnet, wie in Beancount)
        let mut neue_fehler = Vec::new();
        let mut erste: BTreeMap<String, Quelle> = BTreeMap::new();
        for d in &self.direktiven {
            if let Direktive::Eroeffnung { datum, konto, meta, quelle } = d {
                if let Some(q) = erste.get(konto) {
                    neue_fehler.push((quelle.clone(), t!("Konto {konto} doppelt eröffnet (zuerst {q})", "account {konto} is opened twice (first in {q})")));
                    continue;
                }
                erste.insert(konto.clone(), quelle.clone());
                self.konten.insert(konto.clone(), (*datum, meta.clone()));
            }
        }

        let mut direktiven = std::mem::take(&mut self.direktiven);

        for d in &mut direktiven {
            match d {
                Direktive::Buchung(b) => {
                    // fehlenden Betrag ausgleichen
                    let leer: Vec<usize> =
                        b.postings.iter().enumerate().filter(|(_, p)| p.betrag.is_none()).map(|(i, _)| i).collect();
                    let summe: Decimal = b.postings.iter().filter_map(|p| p.betrag).sum();
                    match leer.as_slice() {
                        [] if !summe.is_zero() => neue_fehler.push((b.quelle.clone(), t!(
                            "Soll ≠ Haben: Buchung ergibt {summe} EUR statt 0",
                            "debit ≠ credit: the transaction adds up to {summe} EUR instead of 0"
                        ))),
                        [i] => b.postings[*i].betrag = Some(-summe),
                        [_, _, ..] => neue_fehler.push((b.quelle.clone(), t!("mehr als ein Posting ohne Betrag", "more than one posting without an amount"))),
                        _ => {}
                    }
                    if b.postings.len() < 2 {
                        neue_fehler.push((b.quelle.clone(), t!("Buchung braucht mindestens zwei Postings", "a transaction needs at least two postings")));
                    }
                    for p in &b.postings {
                        self.konto_offen(&p.konto, b.datum, &b.quelle, &mut neue_fehler);
                    }
                }
                Direktive::Saldo { datum, konto, quelle, .. } | Direktive::Dokument { datum, konto, quelle, .. } => {
                    let (datum, konto, quelle) = (*datum, konto.clone(), quelle.clone());
                    self.konto_offen(&konto, datum, &quelle, &mut neue_fehler);
                }
                Direktive::Eroeffnung { .. } => {}
            }
        }
        self.direktiven = direktiven;

        // 2. Salden: Beancount prüft zu Tagesbeginn, also nur Buchungen vor dem Datum
        let saldo_checks: Vec<(NaiveDate, String, Decimal, Quelle)> = self
            .direktiven
            .iter()
            .filter_map(|d| match d {
                Direktive::Saldo { datum, konto, betrag, quelle } => Some((*datum, konto.clone(), *betrag, quelle.clone())),
                _ => None,
            })
            .collect();
        for (datum, konto, soll, quelle) in saldo_checks {
            let ist = self.saldo(&konto, datum);
            if ist != soll {
                neue_fehler.push((quelle, t!(
                    "Saldo {konto} am {datum}: laut Auszug {soll} EUR, gebucht {ist} EUR (Differenz {})",
                    "balance of {konto} on {datum}: {soll} EUR on the statement, {ist} EUR in the journal (difference {})",
                    soll - ist
                )));
            }
        }

        // 3. Dokumente
        for d in &self.direktiven {
            if let Direktive::Dokument { pfad, quelle, .. } = d {
                if !pfad.exists() {
                    neue_fehler.push((quelle.clone(), t!("Dokument fehlt: {}", "document is missing: {}", pfad.display())));
                }
            }
        }

        for (q, m) in neue_fehler {
            self.fehler(&q, m);
        }
    }

    fn konto_offen(&self, konto: &str, datum: NaiveDate, quelle: &Quelle, fehler: &mut Vec<(Quelle, Text)>) {
        match self.konten.get(konto) {
            None => fehler.push((quelle.clone(), t!("Konto nicht eröffnet: {konto}", "account is not opened: {konto}"))),
            Some((ab, _)) if *ab > datum => fehler.push((quelle.clone(), t!("Konto {konto} erst ab {ab} eröffnet", "account {konto} is only opened from {ab}"))),
            _ => {}
        }
    }

    /// Erfasst schon ein `include`-Muster diese Journaldatei (auch wenn es sie noch nicht gibt)?
    pub fn eingebunden(&self, datei: &Path) -> bool {
        let wie = glob::MatchOptions { require_literal_separator: true, ..Default::default() };
        self.includes.iter().filter_map(|m| glob::Pattern::new(m).ok()).any(|m| m.matches_path_with(datei, wie))
    }

    pub fn buchungen(&self) -> impl Iterator<Item = &Buchung> {
        self.direktiven.iter().filter_map(|d| if let Direktive::Buchung(b) = d { Some(b) } else { None })
    }

    /// Saldo eines Kontos (oder Kontenbaums) aus allen Buchungen **vor** `vor`.
    pub fn saldo(&self, konto_praefix: &str, vor: NaiveDate) -> Decimal {
        self.buchungen().filter(|b| b.datum < vor).map(|b| b.betrag(konto_praefix)).sum()
    }

    /// Summe eines Kontos (oder Kontenbaums) über einen Zeitraum, beide Grenzen inklusive.
    pub fn summe(&self, konto_praefix: &str, von: NaiveDate, bis: NaiveDate) -> Decimal {
        self.buchungen()
            .filter(|b| b.datum >= von && b.datum <= bis)
            .map(|b| b.betrag(konto_praefix))
            .sum()
    }
}
