//! Import von CAMT.053, MT940 und CSV durch den ganzen Weg: Dienste, Journal, git, REST und MCP.

mod gemeinsam;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use belegbar_import::{Optionen, csv};
use belegbar_server::dienste::{self, ImportErgebnis};
use gemeinsam::bank::{self, ANFANG, IBAN, U, camt, d, mt940, summe, umsaetze};
use gemeinsam::{Umgebung, auszug_pdf, auszug_pdf_frei, git};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tower::ServiceExt;

fn datei(u: &Umgebung, name: &str, inhalt: &[u8]) -> (PathBuf, String) {
    let p = u.tmp.path().join(name);
    std::fs::write(&p, inhalt).unwrap();
    (p, name.to_string())
}

fn csv_optionen(inhalt: &[u8]) -> Optionen {
    Optionen { csv: Some(csv::vorschlagen(inhalt, &Default::default()).unwrap().format), ..Default::default() }
}

fn ein(u: &Umgebung, name: &str, inhalt: &[u8]) -> ImportErgebnis {
    ein_mit(u, name, inhalt, &if name.ends_with("csv") { csv_optionen(inhalt) } else { Optionen::default() })
}

fn ein_mit(u: &Umgebung, name: &str, inhalt: &[u8], o: &Optionen) -> ImportErgebnis {
    dienste::importieren_mit(&u.daten, &[datei(u, name, inhalt)], o, true).unwrap_or_else(|e| panic!("{name}: {}", e.meldung))
}

/// Muss scheitern und darf nichts ändern
fn scheitert(u: &Umgebung, name: &str, inhalt: &[u8], o: &Optionen) -> String {
    let kopf = gemeinsam::head(&u.daten);
    let e = dienste::importieren_mit(&u.daten, &[datei(u, name, inhalt)], o, true).map(|_| ()).expect_err("sollte scheitern");
    assert_eq!((gemeinsam::head(&u.daten), git(&u.daten, &["status", "--porcelain"]).as_str()), (kopf, ""), "{}", e.meldung);
    // Englisch vorhanden und nicht deutsch
    let en = e.meldung.in_sprache(belegbar_core::Sprache::En);
    assert!(!en.contains(" nicht ") && !en.contains(" bitte ") && en != e.meldung.as_str(), "{en}");
    e.meldung.to_string()
}

fn text(u: &Umgebung, rel: &str) -> String {
    std::fs::read_to_string(u.daten.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn in_ordnung(u: &Umgebung, buchungen: usize) {
    let s = dienste::status(&u.daten).unwrap();
    assert!(s.fehler.is_empty(), "{:?}", s.fehler);
    assert_eq!(s.buchungen, 6 + buchungen);
    bean_check(&u.daten);
}

/// Mit Beancount gegenprüfen, wenn `BELEGBAR_BEANCHECK` gesetzt ist (lädt Beancount über uvx)
fn bean_check(daten: &Path) {
    if std::env::var_os("BELEGBAR_BEANCHECK").is_none() {
        return;
    }
    let o = std::process::Command::new("uvx").args(["--from", "beancount", "bean-check"]).arg(daten.join("main.beancount")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

/// Buchungen ohne das, was vom Dateinamen abhängt
fn buchungen(text: &str) -> String {
    text.lines().filter(|z| !z.starts_with(';') && !z.starts_with("  beleg:") && !z.contains(" document ")).collect::<Vec<_>>().join("\n")
}

fn alle_formate(u: &[U]) -> Vec<(&'static str, Vec<u8>)> {
    let (von, bis) = (u[0].0, u.last().unwrap().0);
    vec![
        ("a.xml", camt(u, ANFANG, von, bis, 2)),
        ("b.xml", camt(u, ANFANG, von, bis, 8)),
        ("c.sta", mt940(u, ANFANG, von.pred_opt().unwrap(), bis)),
        ("d.csv", bank::csv(u, ANFANG, true)),
    ]
}

#[test]
fn alle_formate_ergeben_dieselben_buchungen() {
    let mut ergebnis: Vec<(String, String)> = Vec::new();
    for (name, inhalt) in alle_formate(&umsaetze()) {
        let u = Umgebung::neu("");
        let vorher = u.anzahl_commits();
        let e = ein(&u, name, &inhalt);
        let z: Vec<(&str, usize, bool)> = e.importiert.iter().map(|i| (i.datei.as_str(), i.buchungen, i.uebersprungen)).collect();
        assert_eq!(z, [("journal/2026/2026-03.beancount", 4, false), ("journal/2026/2026-04.beancount", 2, false)], "{name}");
        assert_eq!(u.anzahl_commits(), vorher + 1);
        assert_eq!(e.versioniert.commit.unwrap().nachricht, "Import Kontoauszug 2026-03 bis 2026-04 (6 Buchungen)");
        in_ordnung(&u, 6);
        // Datei unverändert abgelegt und verknüpft
        let beleg = &e.importiert[0].beleg;
        assert_eq!(std::fs::read(u.daten.join(beleg)).unwrap(), inhalt);
        assert!(beleg.starts_with("belege/bank/2026/Kontoauszug_2026-03-02_bis_2026-04-15_"), "{beleg}");
        let (m, a) = (text(&u, "journal/2026/2026-03.beancount"), text(&u, "journal/2026/2026-04.beancount"));
        assert!(m.contains("2026-04-01 balance Assets:Bank:Giro 945.30 EUR") && a.contains("2026-04-16 balance Assets:Bank:Giro 2138.30 EUR"), "{m}{a}");
        assert!(m.contains(&format!("2026-03-31 document Assets:Bank:Giro \"../../{beleg}\"")));
        ergebnis.push((buchungen(&m), buchungen(&a)));
        // noch einmal: nichts Neues, kein Commit
        let e = ein(&u, name, &inhalt);
        assert!(e.importiert[0].uebersprungen && e.importiert[0].doppelt == 6 && e.versioniert.commit.is_none());
    }
    for e in &ergebnis[1..] {
        assert_eq!(*e, ergebnis[0]);
    }
    let m = &ergebnis[0].0;
    // Regeln wie beim PDF, gleiche Umsätze bleiben beide
    assert!(m.contains("2026-03-02 * \"Software AG\" \"Cloud Office 03/2026\"\n  bank: \"Software AG RE100003 Cloud Office Basis\"\n  rechnung: \"RE100003\"\n  referenz: \"SW-2026-03\"\n  Expenses:Software                             10.00 EUR"), "{m}");
    assert_eq!(m.matches("\"Muster Handel KG Bestellung 4713\"\n").count(), 4);
}

/// Jedes Format nach jedem anderen: nie etwas doppelt
#[test]
fn formate_ueberschneiden_sich() {
    let alle = umsaetze();
    let teil = &alle[..3];
    for (a, _) in alle_formate(&alle) {
        for (b, _) in alle_formate(&alle) {
            let u = Umgebung::neu("");
            let erst = alle_formate(teil).into_iter().find(|f| f.0 == a).unwrap().1;
            let dann = alle_formate(&alle).into_iter().find(|f| f.0 == b).unwrap().1;
            assert_eq!(ein(&u, a, &erst).importiert[0].buchungen, 3);
            let e = ein(&u, b, &dann);
            let z: Vec<(&str, usize, usize)> = e.importiert.iter().map(|i| (i.datei.as_str(), i.buchungen, i.doppelt)).collect();
            assert_eq!(z, [("journal/2026/2026-03-b.beancount", 1, 3), ("journal/2026/2026-04.beancount", 2, 0)], "{a} {b}");
            in_ordnung(&u, 6);
            assert!(dienste::warnungen(&dienste::laden(&u.daten), &dienste::konfig(&u.daten).unwrap()).is_empty());
        }
    }
}

#[test]
fn nach_und_vor_fyrst_pdf() {
    // PDF März (zwei Umsätze), dann ein Export über März und April
    let u = Umgebung::neu("");
    let pdf = auszug_pdf(u.tmp.path(), 3);
    dienste::importieren(&u.daten, &[(pdf.clone(), "m.pdf".into())], false, true).unwrap();
    let vom_pdf = text(&u, "journal/2026/2026-03.beancount");
    let mut x: Vec<U> = vec![(d(3, 5), -1190, "SOFTWARE AG", "RE100003 CLOUD OFFICE", "X1"), (d(3, 10), -300, "Muster Handel KG", "Bestellung 4703", "")];
    x.push((d(4, 2), -300, "Muster Handel KG", "Bestellung 48", ""));
    let e = ein(&u, "a.xml", &camt(&x, ANFANG, d(3, 1), d(4, 30), 2));
    let z: Vec<(&str, usize, usize)> = e.importiert.iter().map(|i| (i.datei.as_str(), i.buchungen, i.doppelt)).collect();
    assert_eq!(z, [("journal/2026/2026-04.beancount", 1, 2)]);
    in_ordnung(&u, 3);
    assert_eq!(text(&u, "journal/2026/2026-03.beancount"), vom_pdf);

    // umgekehrt: Export bis 5. März, dann das PDF für den ganzen Monat
    let u = Umgebung::neu("");
    ein(&u, "a.sta", &mt940(&x[..1], ANFANG, d(2, 28), d(3, 7)));
    let e = dienste::importieren(&u.daten, &[(pdf.clone(), "m.pdf".into())], false, true).unwrap();
    assert_eq!((e.importiert[0].datei.as_str(), e.importiert[0].buchungen, e.importiert[0].doppelt), ("journal/2026/2026-03-b.beancount", 1, 1));
    in_ordnung(&u, 2);
    let e = dienste::importieren(&u.daten, &[(pdf.clone(), "m.pdf".into())], false, true).unwrap();
    assert!(e.importiert[0].uebersprungen && e.versioniert.commit.is_none());
    // force schreibt genau seine Datei wieder gleich
    let e = dienste::importieren(&u.daten, &[(pdf, "m.pdf".into())], true, true).unwrap();
    assert!(!e.importiert[0].uebersprungen && e.versioniert.commit.is_none());
    in_ordnung(&u, 2);
}

#[test]
fn export_waehrend_des_tages() {
    let u = Umgebung::neu("");
    let x = umsaetze();
    // am 10. war erst eine der beiden gleichen Buchungen da
    let erst = camt(&x[..2], ANFANG, d(3, 1), d(3, 10), 2);
    ein(&u, "a.xml", &erst);
    assert!(text(&u, "journal/2026/2026-03.beancount").contains("2026-03-11 balance Assets:Bank:Giro 953.30 EUR"));
    let e = ein(&u, "b.xml", &camt(&x[..4], ANFANG, d(3, 1), d(3, 31), 2));
    assert_eq!((e.importiert.len(), e.importiert[0].buchungen, e.importiert[0].doppelt), (1, 2, 2));
    // die alte Prüfung rückt auf den Tagesbeginn, und das steht im Ergebnis
    assert!(text(&u, "journal/2026/2026-03.beancount").ends_with("2026-03-10 balance Assets:Bank:Giro 956.30 EUR\n"));
    assert!(e.importiert[0].hinweise.iter().any(|h| h.contains("rückt") || h.contains("Beginn dieses Tages")));
    assert!(git(&u.daten, &["status", "--porcelain"]).is_empty());
    in_ordnung(&u, 4);
    // der gleiche Umsatz in der zweiten Datei hat einen eigenen Schlüssel, der alte bleibt stabil
    let schluessel: Vec<String> = dienste::buchungen(&u.daten, &Default::default()).into_iter().filter(|b| b.datum == d(3, 10)).map(|b| b.schluessel).collect();
    assert_eq!(schluessel.len(), 2);
    assert!(schluessel.iter().all(|s| !s.contains('#')) && schluessel[0] != schluessel[1], "{schluessel:?}");
    // beide Dateien lassen sich mit force unverändert neu schreiben
    for (name, inhalt) in [("a.xml", erst), ("b.xml", camt(&x[..4], ANFANG, d(3, 1), d(3, 31), 2))] {
        let e = ein_mit(&u, name, &inhalt, &Optionen { force: true, ..Default::default() });
        assert!(!e.importiert[0].uebersprungen && e.versioniert.commit.is_none(), "{name}");
    }

    // zwei Auszüge am selben Tag mit demselben Betrag, jeder für sich
    let u = Umgebung::neu("");
    ein(&u, "a.xml", &camt(&x[..2], ANFANG, d(3, 1), d(3, 10), 2));
    let e = ein(&u, "b.xml", &camt(&x[2..3], ANFANG - 1490, d(3, 10), d(3, 10), 2));
    assert_eq!((e.importiert[0].buchungen, e.importiert[0].doppelt), (1, 0));
    in_ordnung(&u, 3);
    assert!(ein(&u, "b.xml", &camt(&x[2..3], ANFANG - 1490, d(3, 10), d(3, 10), 2)).importiert[0].uebersprungen);

    // beide zusammen in einem Import, auch in der anderen Reihenfolge des späteren Exports
    let u = Umgebung::neu("");
    let dateien = [datei(&u, "a.xml", &camt(&x[..2], ANFANG, d(3, 1), d(3, 10), 2)), datei(&u, "b.sta", &mt940(&x[..4], ANFANG, d(2, 28), d(3, 31))), datei(&u, "c.xml", &camt(&x[..2], ANFANG, d(3, 1), d(3, 10), 2))];
    let e = dienste::importieren(&u.daten, &dateien, false, true).unwrap();
    assert_eq!(e.importiert.iter().map(|i| (i.buchungen, i.uebersprungen)).collect::<Vec<_>>(), [(2, false), (2, false), (2, true)]);
    in_ordnung(&u, 4);
}

/// Zufällige, sich überschneidende Exporte in wechselnden Formaten, auch mitten am Tag abgeschnitten, aus einer Geschichte mit
/// vielen gleichen Umsätzen: Am Ende steht jeder Umsatz genau einmal im Journal.
#[test]
fn zufaellige_exporte_ergeben_jeden_umsatz_einmal() {
    for saat in 1..=25u64 {
        let mut z = saat.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut zufall = |n: usize| {
            z ^= z << 13;
            z ^= z >> 7;
            z ^= z << 17;
            (z % n as u64) as usize
        };
        let namen = ["Parkhaus am Markt", "Muster Handel KG", "Kiosk"];
        let mut alle: Vec<U> = (0..30)
            .map(|_| (d(3, 1) + chrono::Duration::days(zufall(45) as i64), [-300, -300, -450, 1000][zufall(4)], namen[zufall(3)], "Kartenzahlung", ""))
            .collect();
        alle.sort_by_key(|u| u.0);
        let u = Umgebung::neu("");
        let mut bis = 0;
        while bis < alle.len() {
            // Beginn: höchstens dort, wo das Journal aufhört, am Tagesanfang
            let mut von = zufall(bis + 1);
            while von > 0 && alle[von - 1].0 == alle[von].0 {
                von -= 1;
            }
            let neu = (von + 1 + zufall(14)).min(alle.len());
            let teil = &alle[von..neu];
            let anfang = ANFANG + summe(&alle[..von]);
            let (name, inhalt) = match zufall(4) {
                0 => ("a.xml", camt(teil, anfang, teil[0].0, teil[teil.len() - 1].0, 2)),
                1 => ("a.xml", camt(teil, anfang, teil[0].0, teil[teil.len() - 1].0, 8)),
                2 => ("a.sta", mt940(teil, anfang, teil[0].0.pred_opt().unwrap(), teil[teil.len() - 1].0)),
                _ => ("a.csv", bank::csv(teil, anfang, true)),
            };
            let o = if name == "a.csv" { csv_optionen(&inhalt) } else { Optionen::default() };
            let e = dienste::importieren_mit(&u.daten, &[datei(&u, name, &inhalt)], &o, false).unwrap_or_else(|e| panic!("Saat {saat}: {}", e.meldung));
            bis = bis.max(neu);
            let s = dienste::status(&u.daten).unwrap();
            assert!(s.fehler.is_empty() && s.buchungen == 6 + bis, "Saat {saat}: {} statt {}, {:?}, {:?}", s.buchungen - 6, bis, s.fehler, e.importiert);
        }
        let mut soll: Vec<(String, String)> = alle.iter().map(|u| (u.0.to_string(), format!("{} {}", u.1, u.2))).collect();
        let mut ist: Vec<(String, String)> = dienste::buchungen(&u.daten, &Default::default())
            .into_iter()
            .filter(|b| b.datum >= d(3, 1))
            .map(|b| (b.datum.to_string(), format!("{} {}", b.postings.last().unwrap().betrag * rust_decimal::Decimal::from(100), b.payee).replace(".00", "")))
            .collect();
        (soll.sort(), ist.sort());
        assert_eq!(ist, soll, "Saat {saat}");
        bean_check(&u.daten);
    }
}

#[test]
fn widersprueche_werden_abgelehnt() {
    let u = Umgebung::neu("");
    let x = umsaetze();
    let o = Optionen::default();
    ein(&u, "a.xml", &camt(&x[..4], ANFANG, d(3, 1), d(3, 31), 2));
    // anderer Buchungstag für denselben Umsatz
    let mut y = x.clone();
    y[0].0 = d(3, 3);
    let m = scheitert(&u, "b.xml", &camt(&y, ANFANG, d(3, 1), d(4, 30), 2), &o);
    assert!(m.contains("in der Datei fehlen") && m.contains("02.03.2026 -11,90 €"), "{m}");
    // ein Umsatz mehr an einem abgeschlossenen Tag
    let mut y = x.clone();
    y.insert(1, (d(3, 5), -100, "Neu", "x", ""));
    let m = scheitert(&u, "b.xml", &camt(&y, ANFANG + 100, d(3, 1), d(4, 30), 2), &o);
    assert!(m.contains("gegen den Saldo"), "{m}");
    // anderes Konto, erst laut Kopfzeile, dann laut Einstellung
    let fremd = String::from_utf8(camt(&x[4..], ANFANG - 2290, d(4, 1), d(4, 30), 2)).unwrap().replace(IBAN, "DE12999999990012345679");
    let m = scheitert(&u, "b.xml", fremd.as_bytes(), &o);
    assert!(m.contains("DE12999999990012345679") && m.contains(IBAN), "{m}");
    let u = Umgebung::neu(&format!("\n[import]\niban = \"{IBAN}\"\n"));
    assert!(scheitert(&u, "b.xml", fremd.as_bytes(), &o).contains("eingerichtet ist"));
    assert!(scheitert(&u, "b.sta", &mt940(&x, ANFANG, d(3, 1), d(4, 30)).iter().map(|b| if *b == b'8' { b'7' } else { *b }).collect::<Vec<_>>(), &o).contains("eingerichtet ist"));
    ein(&u, "c.sta", &mt940(&x, ANFANG, d(3, 1), d(4, 30)));
    // kaputt, leer, unbekannt
    for (name, inhalt, teil) in [("x.xml", &b"<a/>"[..], "kein Kontoauszug"), ("x.txt", b"Hallo", "weder CAMT.053"), ("x.csv", b"", "leer"), ("x.zip", b"PK\x03\x04", "beschädigt")] {
        let m = scheitert(&u, name, inhalt, &o);
        assert!(m.starts_with(name) && m.contains(teil), "{m}");
    }
    // Journal unvollständig lesbar: Doppelte wären nicht zu erkennen
    std::fs::write(u.daten.join("journal/2026/manuell.beancount"), "2026-03-01 quatsch\n").unwrap();
    git(&u.daten, &["commit", "--quiet", "-am", "kaputt"]);
    assert!(scheitert(&u, "a.xml", &camt(&x, ANFANG, d(3, 1), d(4, 30), 2), &o).contains("nicht vollständig lesbar"));
}

#[test]
fn anfang_passt_nicht() {
    let u = Umgebung::neu("");
    let x = umsaetze();
    // Lücke: wird importiert wie ein PDF, mit Hinweis; `pruefen` zeigt den Fehler, bis der fehlende Auszug da ist
    let e = ein(&u, "b.xml", &camt(&x[4..], ANFANG - 2290, d(4, 1), d(4, 30), 2));
    assert!(e.importiert[0].hinweise[0].contains("Fehlt davor ein Auszug"), "{:?}", e.importiert[0].hinweise);
    assert!(!dienste::status(&u.daten).unwrap().fehler.is_empty());
    ein(&u, "a.xml", &camt(&x[..4], ANFANG, d(3, 1), d(3, 31), 2));
    in_ordnung(&u, 6);
}

#[test]
fn csv_ohne_salden() {
    let u = Umgebung::neu("# Kommentar oben\n");
    let x = umsaetze();
    let c = bank::csv(&x, 0, false);
    let o = csv_optionen(&c);
    assert!(scheitert(&u, "u.csv", &c, &Optionen::default()).contains("kennt Belegbar noch nicht"));
    assert!(scheitert(&u, "u.csv", &c, &o).contains("nennt keinen Kontostand"));
    let saldo = |c: i64| Some(rust_decimal::Decimal::new(c, 2));
    let m = scheitert(&u, "u.csv", &c, &Optionen { schlusssaldo: saldo(ANFANG + summe(&x) + 1), ..o.clone() });
    assert!(m.contains("bitte den Schlusssaldo prüfen") || m.contains("Bitte den Schlusssaldo prüfen"), "{m}");

    // mit richtigem Schlusssaldo: Prüfung wie sonst, Zuordnung im selben Commit
    let vorher = u.anzahl_commits();
    let toml = text(&u, "belegbar.toml");
    let e = ein_mit(&u, "u.csv", &c, &Optionen { schlusssaldo: saldo(ANFANG + summe(&x)), ..o.clone() });
    assert_eq!(u.anzahl_commits(), vorher + 1);
    assert!(!e.importiert[0].ohne_saldo);
    let neu = text(&u, "belegbar.toml");
    assert!(neu.starts_with(&toml) && neu.contains("\n[[import.csv]]\nname = \"Konto …5678\"\nkopf = [\"Buchungstag\","), "{neu}");
    assert!(!neu.contains("[import]\n"));
    let m = text(&u, "journal/2026/2026-04.beancount");
    assert!(m.contains("Schlusssaldo von Hand eingegeben") && m.contains("2026-04-16 balance Assets:Bank:Giro 2138.30 EUR"), "{m}");
    in_ordnung(&u, 6);

    // nächste Datei derselben Bank ohne Zuordnung, ausdrücklich ohne Saldo
    let mut y = x.clone();
    y.push((d(5, 4), -100, "Neu", "x", ""));
    let e = ein_mit(&u, "v.csv", &bank::csv(&y, 0, false), &Optionen { ohne_saldo: true, ..Default::default() });
    assert_eq!((e.importiert[0].buchungen, e.importiert[0].doppelt, e.importiert[0].ohne_saldo), (1, 6, true));
    let m = text(&u, "journal/2026/2026-05.beancount");
    assert!(!m.contains(" balance ") && m.contains("; Ohne Kontostand importiert") && m.contains("\n  saldo: \"ungeprueft\"\n"), "{m}");
    let warnungen = || dienste::status(&u.daten).unwrap().warnungen;
    assert!(warnungen()[0].contains("2026-05.beancount (bis 04.05.2026) sind ohne Kontostand importiert"), "{:?}", warnungen());
    in_ordnung(&u, 7);
    // ein späterer Auszug mit Saldo holt die Prüfung nach
    y.push((d(5, 20), -100, "Neu", "y", ""));
    ein(&u, "c.xml", &camt(&y[4..], ANFANG - 2290, d(4, 1), d(5, 31), 8));
    assert!(warnungen().is_empty());
    in_ordnung(&u, 8);

    // geänderte Zuordnung ersetzt die alte mit derselben Kopfzeile, Kommentare bleiben
    let p = u.daten.join("belegbar.toml");
    std::fs::write(&p, text(&u, "belegbar.toml").replace("name = \"Konto …5678\"", "name = \"Konto …5678\" # meine Bank")).unwrap();
    git(&u.daten, &["commit", "--quiet", "-am", "Kommentar"]);
    let mut f = o.csv.clone().unwrap();
    f.valuta = None;
    let e = ein_mit(&u, "v.csv", &bank::csv(&y, 0, false), &Optionen { ohne_saldo: true, csv: Some(f), ..Default::default() });
    assert!(e.importiert[0].uebersprungen);
    assert_eq!(e.versioniert.commit.unwrap().nachricht, "CSV-Format „Konto …5678\" in belegbar.toml gespeichert");
    let neu = text(&u, "belegbar.toml");
    assert!(neu.matches("[[import.csv]]").count() == 1 && !neu.contains("valuta") && neu.contains("# meine Bank"), "{neu}");
}

/// Regression wie beim PDF (v0.1.0): Quelle ist die schon abgelegte Datei, mit force
#[test]
fn force_mit_abgelegter_datei() {
    for (name, inhalt) in alle_formate(&umsaetze()) {
        let u = Umgebung::neu("");
        let e = ein(&u, name, &inhalt);
        let abgelegt = u.daten.join(&e.importiert[0].beleg);
        let journal = text(&u, "journal/2026/2026-03.beancount");
        // von Hand beschädigt: force stellt die Datei wieder her
        std::fs::write(u.daten.join("journal/2026/2026-03.beancount"), journal.replace("Assets:Vorsteuer:Satz19 ", "Expenses:Ungeklaert     ")).unwrap();
        git(&u.daten, &["commit", "--quiet", "-am", "Hand"]);
        let e = dienste::importieren(&u.daten, &[(abgelegt.clone(), "x".into())], true, true).unwrap();
        assert_eq!(e.importiert.iter().map(|i| i.buchungen).sum::<usize>(), 6);
        assert_eq!(std::fs::read(&abgelegt).unwrap(), inhalt, "{name}");
        assert_eq!(text(&u, "journal/2026/2026-03.beancount"), journal);
        assert_eq!(e.importiert[0].doppelt, 0);
        in_ordnung(&u, 6);
    }
}

#[test]
fn klaerung_und_beleg_ueberstehen_force() {
    let u = Umgebung::neu("");
    let c = camt(&umsaetze(), ANFANG, d(3, 1), d(4, 30), 2);
    ein(&u, "a.xml", &c);
    let offen = dienste::status(&u.daten).unwrap().offen;
    let zweite = &offen.iter().find(|o| o.buchung.ends_with("#2")).unwrap().buchung;
    let an = belegbar_server::klaeren::Angaben { konto: Some("Expenses:Bankgebuehren".into()), text: Some("geklärt".into()), ..Default::default() };
    belegbar_server::klaeren::klaeren(&u.daten, zweite, &an, true).unwrap();
    let vorher = text(&u, "journal/2026/2026-03.beancount");
    let e = ein_mit(&u, "a.xml", &c, &Optionen { force: true, ..Default::default() });
    assert!(e.versioniert.commit.is_none());
    assert_eq!(text(&u, "journal/2026/2026-03.beancount"), vorher);
    // gelöschte Monatsdatei: neu eingelesen, mit Klärung
    std::fs::remove_file(u.daten.join("journal/2026/2026-03.beancount")).unwrap();
    git(&u.daten, &["commit", "--quiet", "-am", "weg"]);
    let e = ein(&u, "a.xml", &c);
    assert_eq!((e.importiert[0].buchungen, e.importiert[0].doppelt), (4, 2));
    assert_eq!(text(&u, "journal/2026/2026-03.beancount"), vorher);
    in_ordnung(&u, 6);
}

#[test]
fn pdf_dazulegen() {
    let u = Umgebung::neu("");
    let pdf = gemeinsam::text_pdf("Kontoauszug");
    let c = camt(&umsaetze(), ANFANG, d(3, 1), d(4, 30), 2);
    assert!(scheitert(&u, "a.xml", &c, &Optionen { auszug_pdf: Some(b"kein PDF".to_vec()), ..Default::default() }).contains("kein PDF"));
    ein_mit(&u, "a.xml", &c, &Optionen { auszug_pdf: Some(pdf.clone()), ..Default::default() });
    let rel = "belege/bank/2026/Kontoauszug_2026-03-01_bis_2026-04-30_CAMT_Auszug.pdf";
    assert_eq!(std::fs::read(u.daten.join(rel)).unwrap(), pdf);
    let t = text(&u, "journal/2026/2026-04.beancount");
    assert!(t.contains(&format!("2026-04-30 document Assets:Bank:Giro \"../../{rel}\"")));
    in_ordnung(&u, 6);
    // force ohne PDF behält die Verknüpfung
    ein_mit(&u, "a.xml", &c, &Optionen { force: true, ..Default::default() });
    assert_eq!(text(&u, "journal/2026/2026-04.beancount"), t);
}

#[test]
fn leerer_auszug_und_fyrst_daneben() {
    let u = Umgebung::neu("");
    let c = camt(&[], ANFANG, d(3, 1), d(3, 31), 2);
    let e = ein(&u, "a.xml", &c);
    assert_eq!((e.importiert[0].buchungen, e.importiert[0].uebersprungen), (0, false));
    assert!(text(&u, "journal/2026/2026-03.beancount").contains("2026-04-01 balance Assets:Bank:Giro 968.20 EUR"));
    in_ordnung(&u, 0);
    assert!(ein(&u, "a.xml", &c).importiert[0].uebersprungen);
    // ein PDF, das sich nicht überschneidet, nimmt den alten Weg
    let p = auszug_pdf_frei(u.tmp.path(), "p.pdf", d(4, 1), d(4, 30), ANFANG, &[(d(4, 3), -100, "A", "b")]);
    let e = dienste::importieren(&u.daten, &[(p, "p.pdf".into())], false, true).unwrap();
    assert_eq!(e.importiert[0].beleg, "belege/bank/2026/Kontoauszug_2026-04_FYRST.pdf");
    in_ordnung(&u, 1);
}

// ---------------------------------------------------------------- REST und MCP

async fn senden(daten: &Path, uri: &str, felder: &[(&str, Option<&str>, &[u8])], sprache: &str) -> (StatusCode, Value) {
    let mut b = Vec::new();
    for (name, datei, wert) in felder {
        let f = datei.map(|d| format!("; filename=\"{d}\"")).unwrap_or_default();
        b.extend_from_slice(format!("--X\r\ncontent-disposition: form-data; name=\"{name}\"{f}\r\n\r\n").as_bytes());
        b.extend_from_slice(wert);
        b.extend_from_slice(b"\r\n");
    }
    b.extend_from_slice(b"--X--\r\n");
    let app = belegbar_server::router(daten.to_path_buf(), daten.join("web-dist"));
    let r = Request::post(uri).header("content-type", "multipart/form-data; boundary=X").header("x-belegbar-sprache", sprache);
    let r = app.oneshot(r.body(Body::from(b)).unwrap()).await.unwrap();
    let s = r.status();
    (s, serde_json::from_slice(&axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap())
}

#[tokio::test]
async fn rest_vorschau_und_import() {
    let u = Umgebung::neu("");
    let kopf = gemeinsam::head(&u.daten);
    let c = bank::csv(&umsaetze(), 0, false);
    let f = ("datei", Some("u.csv"), &c[..]);
    let (s, v) = senden(&u.daten, "/api/import/vorschau", &[f], "de").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((&v["format"], &v["csv"]["bekannt"], &v["saldo_fehlt"], &v["anzahl"], &v["eingaenge"], &v["ausgaenge"]), (&json!("csv"), &json!(false), &json!(true), &json!(6), &json!("1193.00"), &json!("-22.90")));
    assert_eq!((&v["csv"]["kopfzeile"], &v["csv"]["spalten"][2], &v["umsaetze"][0]["gegenpartei"], &v["fehler"]), (&json!(4), &json!("Name Zahlungsbeteiligter"), &json!("Software AG"), &Value::Null));
    // andere Leseart und kaputte Zuordnung: Antwort mit Fehler statt HTTP-Fehler
    let (_, w) = senden(&u.daten, "/api/import/vorschau", &[f, ("lesen", None, br#"{"trennzeichen":";","kopfzeile":5}"#)], "de").await;
    assert_eq!(w["csv"]["kopfzeile"], 5);
    let mut z = v["csv"]["format"].clone();
    z["datum"] = json!("Verwendungszweck");
    let (s, w) = senden(&u.daten, "/api/import/vorschau", &[f, ("zuordnung", None, z.to_string().as_bytes())], "en").await;
    assert_eq!(s, StatusCode::OK);
    assert!(w["fehler"].as_str().unwrap().contains("is not a date in this format"), "{w}");
    assert_eq!(gemeinsam::head(&u.daten), kopf);

    let z = v["csv"]["format"].to_string();
    let (s, e) = senden(&u.daten, "/api/import", &[f, ("zuordnung", None, z.as_bytes())], "en").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(e["fehler"].as_str().unwrap().contains("doesn’t give a balance"), "{e}");
    let (s, e) = senden(&u.daten, "/api/import", &[f, ("zuordnung", None, z.as_bytes()), ("schlusssaldo", None, "2.138,30".as_bytes())], "de").await;
    assert_eq!(s, StatusCode::OK, "{e}");
    assert_eq!((&e["importiert"][0]["format"], &e["importiert"][1]["buchungen"]), (&json!("csv"), &json!(2)));
    let (_, v) = senden(&u.daten, "/api/import/vorschau", &[f], "de").await;
    assert_eq!((&v["csv"]["bekannt"], &v["doppelt"]), (&json!(true), &json!(6)));
    in_ordnung(&u, 6);
}

#[test]
fn mcp_import() {
    let u = Umgebung::neu("");
    let z = belegbar_server::Zustand::neu(u.daten.clone(), true);
    let (p, _) = datei(&u, "u.csv", &bank::csv(&umsaetze(), 0, false));
    let ruf = |name: &str, args: Value| {
        let v = belegbar_server::mcp::nachricht(&z, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
        (v["result"]["isError"].as_bool().unwrap(), v["result"]["content"][0]["text"].as_str().unwrap().to_string())
    };
    let (f, v) = ruf("import_vorschau", json!({ "pfad": p }));
    assert!(!f, "{v}");
    let v: Value = serde_json::from_str(&v).unwrap();
    let (f, e) = ruf("importieren", json!({ "pfade": [p] }));
    assert!(f && e.contains("kennt Belegbar noch nicht"), "{e}");
    let (f, e) = ruf("importieren", json!({ "pfade": [p], "zuordnung": v["csv"]["format"], "schlusssaldo": "2138.30" }));
    assert!(!f, "{e}");
    in_ordnung(&u, 6);
}
