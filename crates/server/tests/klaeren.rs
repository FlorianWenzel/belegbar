//! „Wofür war das?": ungeklärte Buchungen klären, ändern, zurücksetzen – allein und zusammen mit einem
//! Beleg. Jeder git-Test läuft mit dem git-Programm und mit libgit2.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use belegbar_core::{Flag, belege as ablage};
use belegbar_import::erechnung::beispiele;
use belegbar_server::belege::{self, Datei};
use belegbar_server::dienste::{self, BuchungDto, Filter};
use belegbar_server::klaeren::{self, Angaben};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tower::ServiceExt;

mod gemeinsam;
use gemeinsam::*;

const KONTEN: &str = r#"
2020-01-01 open Expenses:Buerobedarf                       EUR
  skr04: "6815"
  name: "Bürobedarf"
2020-01-01 open Assets:Vorsteuer:Satz7                     EUR
2020-01-01 open Liabilities:Umsatzsteuer:Satz19            EUR
2020-01-01 open Liabilities:Umsatzsteuer:Satz7             EUR
2020-01-01 open Income:Erloese19                           EUR
  name: "Erlöse 19 %"
  ust: "19"
2020-01-01 open Income:Erloese7                            EUR
  name: "Erlöse 7 %"
  ust: "7"
2020-01-01 open Income:Frei                                EUR
  name: "Steuerfreie Erlöse"
  ust: "frei"
2020-01-01 open Income:Offen                               EUR
"#;

fn angaben(v: Value) -> Angaben {
    serde_json::from_value(v).unwrap()
}

fn tag(m: u32, t: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, t).unwrap()
}

/// Testdaten mit mehr Konten (auch 7 %) und einem importierten März-Auszug.
/// `buchungen`: (Tag, Cent, Gegenpartei, Zweck)
fn umgebung(buchungen: &[(u32, i64, &str, &str)]) -> (Umgebung, Vec<(PathBuf, String)>) {
    let u = Umgebung::neu("");
    let p = u.daten.join("konten.beancount");
    std::fs::write(&p, std::fs::read_to_string(&p).unwrap() + KONTEN).unwrap();
    let p = u.daten.join("belegbar.toml");
    let t = std::fs::read_to_string(&p).unwrap();
    let t = t.replace(
        "bank = \"Assets:Bank:Giro\"\n",
        "bank = \"Assets:Bank:Giro\" # Hauptkonto\nvorsteuer_7 = \"Assets:Vorsteuer:Satz7\"\nust_7 = \"Liabilities:Umsatzsteuer:Satz7\"\n",
    );
    std::fs::write(&p, t + "\n# letzter Kommentar\n[belege]\ntage_nachher = 40   # etwas länger\n").unwrap();
    git(&u.daten, &["commit", "-qam", "Konten"]);
    let liste: Vec<_> = buchungen.iter().map(|(t, c, g, z)| (tag(3, *t), *c, *g, *z)).collect();
    let pdf = auszug_pdf_frei(u.tmp.path(), "maerz.pdf", tag(3, 1), tag(3, 31), 96820, &liste);
    let pdfs = vec![(pdf, "maerz.pdf".to_string())];
    dienste::importieren(&u.daten, &pdfs, false, true).unwrap();
    (u, pdfs)
}

const MONAT: &str = "journal/2026/2026-03.beancount";
const KLAERUNGEN: &str = "journal/2026/klaerungen.toml";

fn lesen(u: &Umgebung, d: &str) -> String {
    std::fs::read_to_string(u.daten.join(d)).unwrap_or_default()
}

fn maerz(root: &Path) -> Vec<BuchungDto> {
    dienste::buchungen(root, &Filter { jahr: Some(2026), monat: Some(3), suche: None })
}

fn schluessel(root: &Path, i: usize) -> String {
    maerz(root)[i].schluessel.clone()
}

fn posten(b: &BuchungDto) -> Vec<(String, String)> {
    b.postings.iter().map(|p| (p.konto.clone(), p.betrag.to_string())).collect()
}

fn p(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn geaenderte(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = git(dir, &["show", "--name-only", "--no-renames", "--format=", "HEAD"]).lines().map(String::from).collect();
    v.sort();
    v
}

fn sauber(u: &Umgebung) {
    assert_eq!(git(&u.daten, &["status", "--porcelain"]), "");
    let s = dienste::status(&u.daten).unwrap();
    assert!(s.fehler.is_empty(), "{:?}", s.fehler);
}

/// Neuimport mit force schreibt dieselben Bytes: kein Commit, nichts geändert
fn neuimport_gleich(u: &Umgebung, pdfs: &[(PathBuf, String)]) {
    let vorher = lesen(u, MONAT);
    let e = dienste::importieren(&u.daten, pdfs, true, true).unwrap();
    assert_eq!(lesen(u, MONAT), vorher);
    assert!(e.versioniert.commit.is_none());
    sauber(u);
}

fn beleg(u: &Umgebung, n: u8, angaben: Value) -> String {
    let d = Datei { name: "bon.jpg".into(), daten: vec![0xff, 0xd8, 0xff, n], text: None };
    belege::hinzufuegen(&u.daten, &[d], serde_json::from_value(angaben).unwrap(), None, true).unwrap().belege.remove(0).beleg.datei
}

// ---------------------------------------------------------------- Klären

fn klaeren_aendert_nur_die_buchung_und_uebersteht_neuimport() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, -500, "Kiosk Sonne", "Wasser"), (9, -1190, "Software AG", "Cloud Office")]);
    let vorher = lesen(&u, MONAT);
    let n = u.anzahl_commits();
    let s = schluessel(&u.daten, 0);
    let an = angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "19", "text": "Druckerpapier \"A4\"" }));

    // Vorschau schreibt nichts
    let v = klaeren::vorschau(&u.daten, &s, &an, None).unwrap();
    assert_eq!(v.buchungen[0].posten.iter().map(|p| belegbar_core::geld_text(p.betrag)).collect::<Vec<_>>(), ["10.00", "1.90"]);
    assert_eq!((v.buchungen[0].posten[0].name.as_str(), v.buchungen[0].posten[1].steuer), ("Bürobedarf", true));
    assert!(v.hinweise[0].contains("noch kein Beleg"), "{:?}", v.hinweise);
    assert_eq!((lesen(&u, MONAT), u.anzahl_commits()), (vorher.clone(), n));

    let g = klaeren::klaeren(&u.daten, &s, &an, true).unwrap();
    assert_eq!(g.versioniert.commit.unwrap().nachricht, "Buchung geklärt: Papier Huber 11,90 € → Bürobedarf");
    assert_eq!(u.anzahl_commits(), n + 1);
    assert_eq!(geaenderte(&u.daten), [MONAT, KLAERUNGEN]);
    sauber(&u);
    // nur Kopf und Gegenposten dieser einen Buchung
    let erwartet = vorher
        .replace("! \"Papier Huber\" \"Papier Huber Rechnung 17\"", "* \"Papier Huber\" \"Druckerpapier 'A4'\"")
        .replacen(
            "  Expenses:Ungeklaert                           11.90 EUR\n",
            "  Expenses:Buerobedarf                          10.00 EUR\n  Assets:Vorsteuer:Satz19                        1.90 EUR\n",
            1,
        );
    assert_eq!(lesen(&u, MONAT), erwartet);
    neuimport_gleich(&u, &pdfs);

    // auch nachdem die Monatsdatei ganz fehlt
    std::fs::remove_file(u.daten.join(MONAT)).unwrap();
    git(&u.daten, &["commit", "-qam", "weg"]);
    let e = dienste::importieren(&u.daten, &pdfs, false, true).unwrap();
    assert_eq!((lesen(&u, MONAT), e.importiert[0].offen), (erwartet, 1));

    // ändern: anderes Konto, ohne Steuer; Vorbelegung zeigt den bisherigen Stand
    let i = klaeren::auskunft(&u.daten, &s, None).unwrap();
    assert_eq!((i.konto.as_deref(), i.ust_satz.as_str(), i.ust_quelle, i.ungeklaert), (Some("Expenses:Buerobedarf"), "19", Some(klaeren::UstQuelle::Buchung), false));
    let g = klaeren::klaeren(&u.daten, &s, &angaben(json!({ "konto": "6837" })), true).unwrap();
    assert!(g.versioniert.commit.unwrap().nachricht.starts_with("Buchung geändert: Papier Huber"));
    assert_eq!(posten(&maerz(&u.daten)[0]), p(&[("Expenses:Software", "11.90"), ("Assets:Bank:Giro", "-11.90")]));
    assert_eq!(maerz(&u.daten)[0].text, "Druckerpapier 'A4'");
    assert_eq!(lesen(&u, KLAERUNGEN).matches("[[klaerung]]").count(), 1);
    neuimport_gleich(&u, &pdfs);

    // zurück auf ungeklärt: Journal wie ganz am Anfang, Datei mit den Entscheidungen entfällt
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "zuruecksetzen": true })), true).unwrap();
    assert_eq!(lesen(&u, MONAT), vorher);
    assert!(!u.daten.join(KLAERUNGEN).exists());
    neuimport_gleich(&u, &pdfs);

    // eine per Regel zugeordnete Buchung: Einzelentscheidung geht der Regel vor, auch „ungeklärt"
    let s = schluessel(&u.daten, 2);
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "7" })), true).unwrap();
    assert_eq!(posten(&maerz(&u.daten)[2])[1], ("Assets:Vorsteuer:Satz7".into(), "0.78".into()));
    neuimport_gleich(&u, &pdfs);
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "zuruecksetzen": true })), true).unwrap();
    assert!(maerz(&u.daten)[2].ungeklaert && lesen(&u, KLAERUNGEN).contains("offen = true"));
    neuimport_gleich(&u, &pdfs);
    // wieder genau das, was die Regel ergibt → kein Eintrag nötig
    let an = angaben(json!({ "konto": "Expenses:Software", "ust_satz": "19", "text": "Cloud Office 03/2026" }));
    klaeren::klaeren(&u.daten, &s, &an, true).unwrap();
    assert!(!u.daten.join(KLAERUNGEN).exists());
    assert_eq!(lesen(&u, MONAT), vorher);
    neuimport_gleich(&u, &pdfs);
}

fn gleiche_buchungen_am_selben_tag() {
    let drei = [(5, -300, "Kiosk Sonne", "Wasser"), (5, -300, "Kiosk Sonne", "Wasser"), (5, -300, "Kiosk Sonne", "Wasser")];
    let (u, pdfs) = umgebung(&drei);
    let s: Vec<String> = (0..3).map(|i| schluessel(&u.daten, i)).collect();
    assert!(s[1].ends_with("#2") && s[2].ends_with("#3"));
    klaeren::klaeren(&u.daten, &s[1], &angaben(json!({ "konto": "Expenses:Buerobedarf", "text": "zweite" })), true).unwrap();
    let texte = |u: &Umgebung| maerz(&u.daten).iter().map(|b| (b.text.clone(), b.ungeklaert)).collect::<Vec<_>>();
    let offen = ("Kiosk Sonne Wasser".to_string(), true);
    assert_eq!(texte(&u), [offen.clone(), ("zweite".into(), false), offen.clone()]);
    neuimport_gleich(&u, &pdfs);
    // mehrere in einer Datei auf einmal, mit mehr Zeilen als vorher
    let g = klaeren::klaeren(&u.daten, &s[0], &angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "19", "auch": [s[2]] })), true).unwrap();
    assert_eq!(g.versioniert.commit.unwrap().nachricht, "2 Buchungen geklärt: Kiosk Sonne → Bürobedarf");
    assert_eq!(maerz(&u.daten).iter().map(|b| b.postings.len()).collect::<Vec<_>>(), [3, 2, 3]);
    neuimport_gleich(&u, &pdfs);
}

fn veralteter_schluessel_gilt_ueber_datum_und_betrag() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, -500, "Kiosk", "Wasser")]);
    let s = schluessel(&u.daten, 0);
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "konto": "Expenses:Buerobedarf" })), true).unwrap();
    let alt = format!("{}/00000000", s.rsplit_once('/').unwrap().0);
    std::fs::write(u.daten.join(KLAERUNGEN), lesen(&u, KLAERUNGEN).replace(&s, &alt)).unwrap();
    git(&u.daten, &["commit", "-qam", "anderer Banktext"]);
    neuimport_gleich(&u, &pdfs);
    // beim nächsten Ändern wird der alte Eintrag ersetzt
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "konto": "Expenses:Software" })), true).unwrap();
    assert!(!lesen(&u, KLAERUNGEN).contains("00000000") && lesen(&u, KLAERUNGEN).contains(&s));
    // kaputte Datei: Import und Klären brechen ab, statt Entscheidungen zu verlieren
    std::fs::write(u.daten.join(KLAERUNGEN), "version = 1\n[[klaerung]]\n").unwrap();
    git(&u.daten, &["commit", "-qam", "kaputt"]);
    assert!(dienste::importieren(&u.daten, &pdfs, true, true).unwrap_err().meldung.contains("klaerungen.toml"));
    assert_eq!(klaeren::klaeren(&u.daten, &s, &angaben(json!({ "konto": "Expenses:Software" })), true).unwrap_err().status, 409);
}

// ---------------------------------------------------------------- Steuer

fn steuer_nach_richtung_und_konto() {
    let (u, pdfs) = umgebung(&[
        (2, -1070, "Verlag Nord", "Buch"),
        (3, 11900, "Kunde Eins", "RE 1"),
        (4, 10699, "Kunde Zwei", "RE 2"),
        (5, 5000, "Kunde Drei", "RE 3"),
        (6, 2606, "Laden Vier", "Erstattung"),
        (7, -1, "Cent", "Test"),
        (8, -11900, "Kunde Eins", "Rückzahlung RE 1"),
        (9, 1000, "Erika Mustermann", "Einlage"),
        (10, -50000, "Vermieter", "Miete"),
    ]);
    let k = |i: usize, v: Value| klaeren::klaeren(&u.daten, &schluessel(&u.daten, i), &angaben(v), true);
    let gegen = |i: usize| posten(&maerz(&u.daten)[i])[..maerz(&u.daten)[i].postings.len() - 1].to_vec();
    k(0, json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "7" })).unwrap();
    assert_eq!(gegen(0), p(&[("Expenses:Buerobedarf", "10.00"), ("Assets:Vorsteuer:Satz7", "0.70")]));
    k(1, json!({ "konto": "Income:Erloese19", "ust_satz": "19" })).unwrap();
    assert_eq!(gegen(1), p(&[("Income:Erloese19", "-100.00"), ("Liabilities:Umsatzsteuer:Satz19", "-19.00")]));
    k(2, json!({ "konto": "Income:Erloese7", "ust_satz": "7" })).unwrap();
    assert_eq!(gegen(2), p(&[("Income:Erloese7", "-99.99"), ("Liabilities:Umsatzsteuer:Satz7", "-7.00")]));
    k(3, json!({ "konto": "Income:Frei" })).unwrap();
    // Erstattung eines Lieferanten: Vorsteuer wird gemindert, Rundung wie beim Import
    k(4, json!({ "konto": "Expenses:Software", "ust_satz": "19" })).unwrap();
    assert_eq!(gegen(4), p(&[("Expenses:Software", "-21.90"), ("Assets:Vorsteuer:Satz19", "-4.16")]));
    k(5, json!({ "konto": "Expenses:Software", "ust_satz": "19" })).unwrap();
    // Rückzahlung an einen Kunden: Umsatzsteuer, nicht Vorsteuer
    k(6, json!({ "konto": "Income:Erloese19", "ust_satz": "19" })).unwrap();
    assert_eq!(gegen(6), p(&[("Income:Erloese19", "100.00"), ("Liabilities:Umsatzsteuer:Satz19", "19.00")]));
    neuimport_gleich(&u, &pdfs);

    // Auswahl: bei Einnahmen Erlöskonten zuerst, Bank-, Steuer- und Sammelkonto fehlen
    let a = klaeren::auskunft(&u.daten, &schluessel(&u.daten, 7), None).unwrap();
    assert!(a.konten[0].konto.starts_with("Income:") && a.konten.iter().filter(|k| k.passend).count() == 4);
    assert!(a.konten.iter().any(|k| k.konto == "Equity:GezeichnetesKapital" && !k.passend));
    assert!(!a.konten.iter().any(|k| k.konto.contains("teuer:Satz") || k.konto.contains("Bank:Giro") || k.konto.contains("Ungeklaert")));
    assert_eq!(a.konten.iter().find(|k| k.konto == "Income:Frei").unwrap().ust_fest.as_deref(), Some("0"));
    let a = klaeren::auskunft(&u.daten, &schluessel(&u.daten, 0), None).unwrap();
    assert!(a.konten[0].konto.starts_with("Expenses:"));

    for (v, was) in [
        (json!({ "konto": "Income:Erloese19" }), "mit 19 % Umsatzsteuer"),
        (json!({ "konto": "Income:Erloese7", "ust_satz": "19" }), "mit 7 %"),
        (json!({ "konto": "Income:Frei", "ust_satz": "19" }), "steuerfreie"),
        (json!({ "konto": "Income:Offen", "ust_satz": "19" }), "kein Steuersatz"),
        (json!({ "konto": "Equity:GezeichnetesKapital", "ust_satz": "19" }), "keine Umsatzsteuer"),
        (json!({ "konto": "Expenses:Ungeklaert" }), "Sammelkonto"),
        (json!({ "konto": "Assets:Bank:Giro" }), "Bankkonto"),
        (json!({ "konto": "Assets:Vorsteuer:Satz19" }), "Steuerkonto"),
        (json!({ "konto": "Expenses:GibtEsNicht" }), "gibt es im Kontenplan nicht"),
        (json!({ "konto": "Income:Frei", "ust_satz": "16" }), "19, 7 oder 0"),
        (json!({}), "genau eines"),
        (json!({ "konto": "Income:Frei", "zuruecksetzen": true }), "genau eines"),
        (json!({ "bestaetigen": true }), "noch kein richtiges Konto"),
    ] {
        let e = k(7, v.clone()).unwrap_err();
        assert!(e.meldung.contains(was), "{v}: {}", e.meldung);
    }
    assert!(k(7, json!({ "konto": "Income:Offen" })).unwrap().vorschau.hinweise[0].contains("kein Steuersatz"));
    sauber(&u);

    // Rolle für 7 % fehlt
    let t = u.daten.join("belegbar.toml");
    std::fs::write(&t, lesen(&u, "belegbar.toml").replace("vorsteuer_7", "#").replace("ust_7", "#")).unwrap();
    assert!(k(0, json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "7" })).unwrap_err().meldung.contains("`vorsteuer_7`"));
}

fn verbuchtes_quartal() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, -500, "Kiosk Sonne", "Wasser")]);
    dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap();
    let n = u.anzahl_commits();
    let s = schluessel(&u.daten, 0);
    let mut an = angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "19" }));
    assert_eq!(klaeren::vorschau(&u.daten, &s, &an, None).unwrap().nachtrag, ["2026-Q1"]);
    let e = klaeren::klaeren(&u.daten, &s, &an, true).unwrap_err();
    assert!(e.status == 409 && e.meldung.contains("2026-Q1"), "{}", e.meldung);
    assert_eq!(u.anzahl_commits(), n);
    // ohne Steueränderung keine Warnung
    klaeren::klaeren(&u.daten, &schluessel(&u.daten, 1), &angaben(json!({ "konto": "Expenses:Buerobedarf" })), true).unwrap();
    assert!(dienste::ustva(&u.daten, 2026, 1).unwrap().nachtrag.is_zero());
    an.nachtrag_ok = true;
    klaeren::klaeren(&u.daten, &s, &an, true).unwrap();
    // der vorhandene Nachtrag greift
    assert_eq!(dienste::ustva(&u.daten, 2026, 1).unwrap().nachtrag.to_string(), "-1.90");
    assert!(dienste::status(&u.daten).unwrap().warnungen[0].contains("Nachtrag"));
    assert_eq!(dienste::ustva_buchen(&u.daten, 2026, 1, true).unwrap().ustva.korrekturen, 1);
    neuimport_gleich(&u, &pdfs);
}

// ---------------------------------------------------------------- Bestätigen und neues Konto

fn passt_so() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, -500, "Kiosk Sonne", "Wasser")]);
    // von Hand aufgeteilt, Flag noch `!`
    let hand = lesen(&u, MONAT).replacen(
        "  Expenses:Ungeklaert                           11.90 EUR\n",
        "  Expenses:Buerobedarf                           4.00 EUR\n  Expenses:Software                              7.90 EUR\n",
        1,
    );
    std::fs::write(u.daten.join(MONAT), &hand).unwrap();
    git(&u.daten, &["commit", "-qam", "von Hand"]);
    let o = dienste::status(&u.daten).unwrap().offen;
    assert!(o[1].bestaetigbar && !o[2].bestaetigbar, "{o:?}");
    let s = schluessel(&u.daten, 0);
    assert!(klaeren::auskunft(&u.daten, &s, None).unwrap().aufgeteilt);
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "bestaetigen": true })), true).unwrap();
    assert_eq!(lesen(&u, MONAT), hand.replace("! \"Papier Huber\"", "* \"Papier Huber\""));
    neuimport_gleich(&u, &pdfs);
    assert!(klaeren::klaeren(&u.daten, &s, &angaben(json!({ "bestaetigen": true })), true).unwrap_err().meldung.contains("schon geklärt"));
}

fn neues_aufwandskonto() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, -500, "Kiosk Sonne", "Wasser")]);
    let vorher = lesen(&u, "konten.beancount");
    let k = |i: usize, v: Value| klaeren::klaeren(&u.daten, &schluessel(&u.daten, i), &angaben(v), true);
    let g = k(0, json!({ "neues_konto": { "name": "Büro & Geräte", "skr04": "6845" }, "ust_satz": "19" })).unwrap();
    assert_eq!(g.vorschau.neues_konto.as_deref(), Some("Expenses:BueroGeraete"));
    let neu = lesen(&u, "konten.beancount");
    assert_eq!(neu.strip_prefix(&vorher).unwrap(), "2020-01-01 open Expenses:BueroGeraete                      EUR\n  skr04: \"6845\"\n  name: \"Büro & Geräte\"\n");
    assert_eq!(geaenderte(&u.daten), [MONAT, KLAERUNGEN, "konten.beancount"]);
    neuimport_gleich(&u, &pdfs);
    // anderer Name, gleicher Kontobestandteil → eindeutig
    assert_eq!(k(1, json!({ "neues_konto": { "name": "Büro/Geräte" } })).unwrap().vorschau.neues_konto.as_deref(), Some("Expenses:BueroGeraete2"));
    for v in [json!({ "name": "büro & geräte" }), json!({ "name": "Neu", "skr04": "6837" })] {
        assert!(k(1, json!({ "neues_konto": v })).unwrap_err().meldung.contains("gibt es schon"));
    }
    for v in [json!({ "name": " " }), json!({ "name": "–" }), json!({ "name": "X", "skr04": "68x" })] {
        assert_eq!(k(1, json!({ "neues_konto": v })).unwrap_err().status, 400);
    }
    sauber(&u);
}

// ---------------------------------------------------------------- „Immer so"

fn immer_so() {
    let (u, pdfs) = umgebung(&[
        (5, -1190, "Papier Huber", "Rechnung 17"),
        (6, -2380, "Papier Huber", "Rechnung 18"),
        (7, 500, "Papier Huber", "Gutschrift"),
        (8, -900, "PayPal Europe S.a.r.l. et Cie S.C.A", "Shop"),
        (9, -900, "Abc", "Kurz"),
        (10, -1190, "Software AG", "Beratung"),
    ]);
    let toml = lesen(&u, "belegbar.toml");
    let s: Vec<String> = (0..6).map(|i| schluessel(&u.daten, i)).collect();
    let a = klaeren::auskunft(&u.daten, &s[0], None).unwrap();
    assert_eq!(a.empfaenger.as_deref(), Some("Papier Huber"));
    assert_eq!(a.gleiche.iter().map(|g| &g.buchung).collect::<Vec<_>>(), [&s[1]], "Gutschrift ist die andere Richtung");
    for (i, was) in [(3, "zu allgemein"), (4, "zu kurz")] {
        assert!(klaeren::auskunft(&u.daten, &s[i], None).unwrap().empfaenger_grund.unwrap().contains(was));
        let e = klaeren::klaeren(&u.daten, &s[i], &angaben(json!({ "konto": "Expenses:Software", "immer": true })), true).unwrap_err();
        assert!(e.status == 409 && e.meldung.contains(was), "{}", e.meldung);
    }
    // vorhandene Buchungen dieses Empfängers stehen auf einem anderen Konto → abgelehnt, mit Liste
    let an = angaben(json!({ "konto": "Expenses:Buerobedarf", "immer": true }));
    let v = klaeren::vorschau(&u.daten, &s[5], &an, None).unwrap().immer_fehler.unwrap();
    assert!(v.contains("05.02.2026 Software AG (-11,90 €): „Software-Abos\"") && v.contains("05.01.2026"), "{v}");
    assert_eq!(klaeren::klaeren(&u.daten, &s[5], &an, true).unwrap_err().status, 409);
    // fremdes Muster
    let e = klaeren::klaeren(&u.daten, &s[0], &angaben(json!({ "konto": "Expenses:Buerobedarf", "immer": true, "muster": "Huber" })), true).unwrap_err();
    assert!(e.meldung.contains("Anfang von"), "{}", e.meldung);
    sauber(&u);

    // gilt auch für die andere ungeklärte Buchung; alles in einem Commit
    let n = u.anzahl_commits();
    let g = klaeren::klaeren(&u.daten, &s[0], &angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "19", "immer": true, "auch": [s[1]] })), true).unwrap();
    assert_eq!((u.anzahl_commits(), g.vorschau.muster.as_deref()), (n + 1, Some("Papier Huber")));
    assert_eq!(geaenderte(&u.daten), ["belegbar.toml", MONAT], "die Zuordnung ergibt beide Buchungen, Einzelentscheidungen sind unnötig");
    let neu = lesen(&u, "belegbar.toml");
    let block = "\n[[regel]]\nname = \"Papier Huber\"\ngegenpartei = \"Papier Huber\"\nrichtung = \"ausgang\"\npayee = \"Papier Huber\"\n\
                 text = \"{zweck}\"\nkonto = \"Expenses:Buerobedarf\"\nvorsteuer = 19\n";
    assert!(neu.contains(block), "{neu}");
    assert_eq!(neu.replace(block, ""), toml, "alles andere samt Kommentaren unverändert");
    let m = maerz(&u.daten);
    assert_eq!(posten(&m[1])[0], ("Expenses:Buerobedarf".into(), "20.00".into()));
    assert!(m[2].ungeklaert);
    neuimport_gleich(&u, &pdfs);

    // künftige Auszüge erkennt der Import selbst
    let pdf = auszug_pdf_frei(u.tmp.path(), "april.pdf", tag(4, 1), tag(4, 30), 96820 - 6060, &[(tag(4, 8), -595, "Papier Huber", "Rechnung 19")]);
    let e = dienste::importieren(&u.daten, &[(pdf, "april.pdf".into())], false, true);
    assert_eq!(e.unwrap().importiert[0].offen, 0);

    // feste Zuordnung ändern: erst stehen andere Buchungen dagegen, zusammen mit ihnen geht es
    let an = |v: &str| angaben(json!({ "konto": "Expenses:Software", "ust_satz": "7", "immer": true, "text": v }));
    let e = klaeren::klaeren(&u.daten, &s[0], &an("Papier"), true).unwrap_err();
    assert!(e.meldung.contains("06.03.2026"), "{}", e.meldung);
}

fn feste_zuordnung_wird_geaendert_statt_verdoppelt() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, 11900, "Kunde {Eins}", "RE 1"), (7, -50000, "Vermieter", "Miete")]);
    let s = schluessel(&u.daten, 0);
    let k = |s: &str, v: Value| klaeren::klaeren(&u.daten, s, &angaben(v), true).unwrap();
    k(&s, json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "19", "immer": true, "muster": "Papier" }));
    assert!(lesen(&u, "belegbar.toml").contains("payee = \"{gegenpartei}\""));
    neuimport_gleich(&u, &pdfs);
    // Kommentar in der Regel bleibt beim Ändern erhalten
    let t = lesen(&u, "belegbar.toml").replace("konto = \"Expenses:Buerobedarf\"", "konto = \"Expenses:Buerobedarf\" # Büro");
    std::fs::write(u.daten.join("belegbar.toml"), t).unwrap();
    git(&u.daten, &["commit", "-qam", "Kommentar"]);
    k(&s, json!({ "konto": "Expenses:Software", "ust_satz": "7", "immer": true, "muster": "Papier", "text": "Papier {A4}" }));
    let t = lesen(&u, "belegbar.toml");
    assert_eq!(t.matches("gegenpartei = \"Papier\"").count(), 1);
    assert!(t.contains("konto = \"Expenses:Software\" # Büro\nust_satz = 7\n") && t.contains("text = \"Papier {{A4}}\""), "{t}");
    neuimport_gleich(&u, &pdfs);
    // Einnahmen: Umsatzsteuer statt Vorsteuer, Klammern im Namen
    let s = schluessel(&u.daten, 1);
    k(&s, json!({ "konto": "Income:Erloese19", "ust_satz": "19", "immer": true }));
    assert!(lesen(&u, "belegbar.toml").contains("richtung = \"eingang\"\npayee = \"Kunde {{Eins}}\""));
    assert!(!u.daten.join(KLAERUNGEN).exists());
    neuimport_gleich(&u, &pdfs);
    // zurücksetzen trotz fester Zuordnung hält
    k(&s, json!({ "zuruecksetzen": true }));
    assert!(maerz(&u.daten)[1].ungeklaert);
    neuimport_gleich(&u, &pdfs);
}

// ---------------------------------------------------------------- Zusammen mit dem Beleg

fn beleg_und_klaerung_in_einem_commit() {
    let (u, pdfs) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17"), (6, -500, "Kiosk Sonne", "Wasser")]);
    let d = beleg(&u, 1, json!({ "datum": "2026-03-04", "betrag": "11.90", "lieferant": "Papier Huber", "ust_satz": "19", "ust_betrag": "1.90" }));
    let v = &belege::uebersicht(&u.daten).unwrap().eingang[0].vorschlaege;
    assert!(v[0].ungeklaert);
    let s = v[0].buchung.clone();
    let i = klaeren::auskunft(&u.daten, &s, Some(&d)).unwrap();
    assert_eq!((i.ust_satz.as_str(), i.ust_quelle), ("19", Some(klaeren::UstQuelle::Beleg)));
    // ohne Beleg keine stille Vermutung
    let i = klaeren::auskunft(&u.daten, &s, None).unwrap();
    assert_eq!((i.ust_satz.as_str(), i.ust_quelle), ("0", None));
    let hinweis = klaeren::vorschau(&u.daten, &s, &angaben(json!({ "konto": "Expenses:Buerobedarf" })), Some(&d)).unwrap().hinweise;
    assert!(hinweis[0].contains("19 % Umsatzsteuer, gewählt ist keine"), "{hinweis:?}");

    let n = u.anzahl_commits();
    let an = angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "19" }));
    let z = belege::zuordnen_und_klaeren(&u.daten, &d, &s, Some(&an), true).unwrap();
    assert_eq!(u.anzahl_commits(), n + 1);
    assert!(z.klaerung.unwrap().hinweise.is_empty());
    let nachricht = z.versioniert.commit.unwrap().nachricht;
    assert_eq!(nachricht, "Beleg zugeordnet: Papier Huber 11,90 € – Buchung geklärt: Papier Huber 11,90 € → Bürobedarf");
    let g = geaenderte(&u.daten);
    assert_eq!(g.len(), 8, "{g:?}"); // Beleg + Begleitdatei (alt/neu), Verknüpfung, include, Journal, Klärung
    let links = lesen(&u, "journal/2026/belege.beancount");
    assert!(links.contains("2026-03-05 document Expenses:Buerobedarf "), "{links}");
    let b = &maerz(&u.daten)[0];
    assert!(b.flag == Flag::Ok && b.belege.len() == 1);
    neuimport_gleich(&u, &pdfs);
    assert_eq!(maerz(&u.daten)[0].belege.len(), 1);

    // später geändert: die Verknüpfung zieht mit, der Steuersatz kommt aus der Buchung
    klaeren::klaeren(&u.daten, &s, &angaben(json!({ "konto": "Expenses:Software", "ust_satz": "19" })), true).unwrap();
    assert_eq!(lesen(&u, "journal/2026/belege.beancount"), links.replace("Expenses:Buerobedarf", "Expenses:Software"));
    assert_eq!(geaenderte(&u.daten), [MONAT, "journal/2026/belege.beancount", KLAERUNGEN]);

    // erst Beleg, dann klären: Satz kommt vom verknüpften Beleg; zweiter Beleg an derselben Buchung
    let s = schluessel(&u.daten, 1);
    let d = beleg(&u, 2, json!({ "betrag": "5.00", "lieferant": "Kiosk", "ust_satz": "7" }));
    belege::zuordnen(&u.daten, &d, &s, true).unwrap();
    assert!(maerz(&u.daten)[1].ungeklaert, "ohne Angabe bleibt sie ungeklärt");
    let i = klaeren::auskunft(&u.daten, &s, None).unwrap();
    assert_eq!((i.ust_satz.as_str(), i.ust_quelle, i.beleg), ("7", Some(klaeren::UstQuelle::Beleg), true));
    let d = beleg(&u, 3, json!({ "betrag": "5.00", "lieferant": "Kiosk" }));
    belege::zuordnen_und_klaeren(&u.daten, &d, &s, Some(&angaben(json!({ "konto": "Expenses:Buerobedarf", "ust_satz": "7" }))), true).unwrap();
    assert!(!lesen(&u, "journal/2026/belege.beancount").contains("Ungeklaert"), "beide Verknüpfungen am neuen Konto");
    assert_eq!(maerz(&u.daten)[1].belege.len(), 2);
    neuimport_gleich(&u, &pdfs);
}

fn fehlgeschlagen_laesst_alles_wie_vorher() {
    let (u, _) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17")]);
    let d = beleg(&u, 1, json!({ "datum": "2026-03-04", "betrag": "11.90" }));
    let s = schluessel(&u.daten, 0);
    let an = angaben(json!({ "neues_konto": { "name": "Papier" }, "ust_satz": "19", "immer": true }));
    let alle = || [MONAT, KLAERUNGEN, "konten.beancount", "belegbar.toml", "main.beancount", "journal/2026/belege.beancount"].map(|d| lesen(&u, d));
    let vorher = alle();
    let n = u.anzahl_commits();
    // Commit scheitert (Signieren unmöglich)
    let lokal = u.daten.join(".git/belegbar-lokal.toml");
    let gut = std::fs::read_to_string(&lokal).unwrap();
    std::fs::write(&lokal, format!("{gut}signieren = true\nsignatur_key = \"/gibt/es/nicht\"\n")).unwrap();
    for e in [klaeren::klaeren(&u.daten, &s, &an, true).unwrap_err(), belege::zuordnen_und_klaeren(&u.daten, &d, &s, Some(&an), true).unwrap_err()] {
        assert!(e.meldung.contains("Commit fehlgeschlagen"), "{}", e.meldung);
        assert_eq!((alle(), u.anzahl_commits()), (vorher.clone(), n));
        sauber(&u);
    }
    std::fs::write(&lokal, gut).unwrap();
    // nicht committete Handarbeit in jeder der Zieldateien
    for datei in [MONAT, "konten.beancount", "belegbar.toml"] {
        std::fs::write(u.daten.join(datei), lesen(&u, datei) + if datei.ends_with("toml") { "# Hand\n" } else { "; Hand\n" }).unwrap();
        let e = klaeren::klaeren(&u.daten, &s, &an, true).unwrap_err();
        assert!(e.status == 409 && e.meldung.contains(datei), "{}", e.meldung);
        git(&u.daten, &["checkout", "-q", "."]);
        sauber(&u);
    }
    assert_eq!(klaeren::klaeren(&u.daten, "2026-01-01/1.00/00000000", &an, true).unwrap_err().status, 404);
    belege::zuordnen_und_klaeren(&u.daten, &d, &s, Some(&an), true).unwrap();
    assert_eq!(u.anzahl_commits(), n + 1);
    assert!(lesen(&u, "journal/2026/belege.beancount").contains("document Expenses:Papier "));
    sauber(&u);
}

fn auto_push() {
    let (u, _) = umgebung(&[(5, -1190, "Papier Huber", "Rechnung 17")]);
    let lokal = u.daten.join(".git/belegbar-lokal.toml");
    std::fs::write(&lokal, std::fs::read_to_string(&lokal).unwrap() + "auto_push = true\n").unwrap();
    let g = klaeren::klaeren(&u.daten, &schluessel(&u.daten, 0), &angaben(json!({ "konto": "Expenses:Buerobedarf" })), true).unwrap();
    assert!(g.versioniert.push_fehler.is_none());
    assert_eq!(u.remote_main(), head(&u.daten));
}

// ---------------------------------------------------------------- REST und MCP

#[tokio::test]
async fn rest_und_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("daten");
    kopieren(&testdaten(), &root);
    let app = belegbar_server::router(root.clone(), tmp.path().join("web"));
    let senden = |req: Request<Body>| {
        let app = app.clone();
        async move {
            let r = app.oneshot(req).await.unwrap();
            let s = r.status();
            let b = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
            (s, serde_json::from_slice::<Value>(&b).unwrap())
        }
    };
    let post = |uri: &str, v: Value| {
        Request::post(uri).header("content-type", "application/json").header("accept", "application/json").body(Body::from(v.to_string())).unwrap()
    };
    let get = |uri: String| Request::get(uri).body(Body::empty()).unwrap();
    let mcp = |name: &str, args: Value| post("/mcp", json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }));
    let inhalt = |v: &Value| serde_json::from_str::<Value>(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();

    let (_, v) = senden(get("/api/status".into())).await;
    let s = v["offen"][0]["buchung"].as_str().unwrap().to_string();
    let (st, v) = senden(get(format!("/api/buchungen/klaeren?buchung={s}"))).await;
    assert_eq!((st, &v["empfaenger"], &v["ust_satz"], &v["ust_quelle"]), (StatusCode::OK, &json!("Muster Handel KG"), &json!("0"), &Value::Null));
    assert_eq!(senden(get("/api/buchungen/klaeren".into())).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(senden(get("/api/buchungen/klaeren?buchung=x".into())).await.0, StatusCode::NOT_FOUND);
    let (st, v) = senden(post("/api/buchungen/klaeren", json!({ "buchung": s, "konto": "Expenses:Software", "ust_satz": 19, "nur_pruefen": true }))).await;
    assert_eq!((st, &v["buchungen"][0]["posten"][1]["betrag"]), (StatusCode::OK, &json!("0.48")), "{v}");
    for b in [json!({ "konto": "Expenses:Software" }), json!({ "buchung": s, "kontoo": "x" }), json!({ "buchung": s })] {
        assert_eq!(senden(post("/api/buchungen/klaeren", b)).await.0, StatusCode::BAD_REQUEST);
    }
    let (st, v) = senden(post("/api/buchungen/klaeren", json!({ "buchung": s, "konto": "Expenses:Software" }))).await;
    assert_eq!((st, &v["commit"]), (StatusCode::OK, &Value::Null), "kein git: {v}");
    let (_, v) = senden(get("/api/buchungen?jahr=2026&monat=2".into())).await;
    assert_eq!((&v[1]["ungeklaert"], &v[1]["klaerbar"]), (&json!(false), &json!(true)));

    // MCP: zurücksetzen, Auskunft (schreibt nichts), Beleg und Klärung zusammen
    let (_, v) = senden(mcp("buchung_klaeren", json!({ "buchung": s, "zuruecksetzen": true }))).await;
    assert_eq!(v["result"]["isError"], false, "{v}");
    let (_, v) = senden(mcp("buchung_klaeren", json!({ "buchung": s }))).await;
    assert_eq!(inhalt(&v)["ungeklaert"], true);
    let xml = tmp.path().join("r.xml");
    std::fs::write(&xml, beispiele::CII.replace("20260203", "20260209")).unwrap();
    let (_, v) = senden(mcp("beleg_hinzufuegen", json!({ "pfad": xml }))).await;
    let datei = inhalt(&v)["belege"][0]["datei"].clone();
    let (_, v) = senden(mcp("beleg_zuordnen", json!({ "datei": datei, "buchung": s, "klaerung": { "konto": "Expenses:Software", "ust_satz": "19" } }))).await;
    assert_eq!(v["result"]["isError"], false, "{v}");
    assert!(inhalt(&v)["hinweis"].as_str().unwrap().contains("weichen ab") && inhalt(&v)["klaerung"]["buchungen"][0]["ungeklaert"] == false);
    let (_, v) = senden(mcp("buchung_klaeren", json!({ "buchung": s, "konto": "Gibt es nicht" }))).await;
    assert_eq!(v["result"]["isError"], true);
    let l = belegbar_core::Ledger::load(&root.join("main.beancount"));
    assert!(l.fehler.is_empty() && ablage::schluessel_alle(&l, "Assets:Bank:Giro").iter().any(|(k, b)| *k == s && b.flag == Flag::Ok));
}

macro_rules! fuer_beide {
    ($modul:ident, $backend:literal, $($test:ident),+ $(,)?) => {
        mod $modul {
            $(#[test]
            fn $test() {
                super::gemeinsam::backend_setzen(Some($backend));
                super::$test()
            })+
        }
    };
}
macro_rules! alle_tests {
    ($modul:ident, $backend:literal) => {
        fuer_beide!(
            $modul, $backend,
            klaeren_aendert_nur_die_buchung_und_uebersteht_neuimport,
            gleiche_buchungen_am_selben_tag,
            veralteter_schluessel_gilt_ueber_datum_und_betrag,
            steuer_nach_richtung_und_konto,
            verbuchtes_quartal,
            passt_so,
            neues_aufwandskonto,
            immer_so,
            feste_zuordnung_wird_geaendert_statt_verdoppelt,
            beleg_und_klaerung_in_einem_commit,
            fehlgeschlagen_laesst_alles_wie_vorher,
            auto_push,
        );
    };
}
alle_tests!(cli, "cli");
alle_tests!(libgit2, "libgit2");
