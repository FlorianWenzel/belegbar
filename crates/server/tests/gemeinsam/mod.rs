//! Gemeinsame Hilfen für die Integrationstests (auch von `crates/cli/tests` eingebunden):
//! Testrepositories mit lokalem Bare-Remote und erfundene Kontoauszüge als echte Text-PDFs.
#![allow(dead_code)]

pub mod bank;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

thread_local! {
    /// git-Umsetzung für die Umgebungen dieses Tests (`None`: Standard der Plattform)
    static BACKEND: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// Wählt die git-Umsetzung (`cli`/`libgit2`) für die folgenden [`Umgebung`]en dieses Threads.
pub fn backend_setzen(b: Option<&'static str>) {
    BACKEND.with(|c| c.set(b));
}

/// Gewählte git-Umsetzung dieses Threads
pub fn backend() -> Option<&'static str> {
    BACKEND.with(Cell::get)
}

pub fn testdaten() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdaten")
}

pub fn kopieren(von: &Path, nach: &Path) {
    std::fs::create_dir_all(nach).unwrap();
    for e in std::fs::read_dir(von).unwrap() {
        let e = e.unwrap();
        let ziel = nach.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            kopieren(&e.path(), &ziel);
        } else {
            std::fs::copy(e.path(), ziel).unwrap();
        }
    }
}

/// Führt git in `dir` aus und liefert stdout (Test schlägt bei Fehler fehl).
pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

pub fn einrichten(dir: &Path) {
    git(dir, &["config", "user.name", "Test Person"]);
    git(dir, &["config", "user.email", "test@example.org"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    git(dir, &["config", "tag.gpgsign", "false"]);
}

pub struct Umgebung {
    pub tmp: tempfile::TempDir,
    /// Bare-Repository (Remote „origin")
    pub remote: PathBuf,
    /// Datenverzeichnis = Arbeitskopie
    pub daten: PathBuf,
}

impl Umgebung {
    /// Testdaten als Repository mit Remote; `toml_zusatz` wird an belegbar.toml angehängt.
    pub fn neu(toml_zusatz: &str) -> Umgebung {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        let daten = tmp.path().join("daten");
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "--quiet", "--bare", "-b", "main"]);
        kopieren(&testdaten(), &daten);
        if !toml_zusatz.is_empty() {
            let mut t = std::fs::read_to_string(daten.join("belegbar.toml")).unwrap();
            t.push_str(toml_zusatz);
            std::fs::write(daten.join("belegbar.toml"), t).unwrap();
        }
        git(&daten, &["init", "--quiet", "-b", "main"]);
        einrichten(&daten);
        if let Some(b) = BACKEND.with(Cell::get) {
            // lokale Einstellung der Arbeitskopie (nicht versioniert)
            std::fs::write(daten.join(".git/belegbar-lokal.toml"), format!("[git]\nbackend = \"{b}\"\n")).unwrap();
        }
        git(&daten, &["add", "-A"]);
        git(&daten, &["commit", "--quiet", "-m", "Anfang"]);
        git(&daten, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&daten, &["push", "--quiet", "-u", "origin", "main"]);
        Umgebung { tmp, remote, daten }
    }

    /// Zweite Arbeitskopie (ein anderer Rechner)
    pub fn klon(&self, name: &str) -> PathBuf {
        let ziel = self.tmp.path().join(name);
        git(self.tmp.path(), &["clone", "--quiet", self.remote.to_str().unwrap(), ziel.to_str().unwrap()]);
        einrichten(&ziel);
        ziel
    }

    pub fn anzahl_commits(&self) -> usize {
        git(&self.daten, &["rev-list", "--count", "HEAD"]).parse().unwrap()
    }

    pub fn remote_main(&self) -> String {
        git(&self.remote, &["rev-parse", "main"])
    }
}

pub fn head(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

/// Schreibt einen erfundenen FYRST-Kontoauszug für `monat` (3–12) 2026 als Text-PDF nach `dir`.
/// Er schließt an die Testdaten an (Saldo Ende Februar 968,20 €) und hat zwei Umsätze:
/// Software AG (per Regel mit Vorsteuer) und Muster Handel KG (ungeklärt).
pub fn auszug_pdf(dir: &Path, monat: u32) -> PathBuf {
    assert!((3..=12).contains(&monat));
    let cent = |c: i64| format!("{},{:02}", c / 100, c % 100);
    let alt = 96820 - (monat as i64 - 3) * 1490;
    let neu = alt - 1490;
    let letzter = chrono::NaiveDate::from_ymd_opt(2026, monat + 1, 1)
        .unwrap_or(chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap())
        .pred_opt()
        .unwrap();
    let vormonat = chrono::NaiveDate::from_ymd_opt(2026, monat, 1).unwrap().pred_opt().unwrap();
    let m = format!("{monat:02}");
    let text = format!(
        "Kontoauszug vom 01.{m}.2026 bis {bis}
Kontoinhaber: Beispiel GmbH

 Auszug     Seite   von   IBAN                          Alter Saldo per {vor}
 {monat}          1       1     DE00 0000 0000 0000 0000 00   EUR             + {alt}

 Buchung   Valuta    Vorgang                                     Soll           Haben

 05.{m}.    05.{m}.    SEPA Lastschrifteinzug von                  - 11,90
 2026      2026      Software AG
                     Verwendungszweck/ Kundenreferenz
                     RE1000{m} Cloud Office Basis
 10.{m}.    10.{m}.    SEPA Überweisung an                         - 3,00
 2026      2026      Muster Handel KG
                     Bestellung 47{m}

 Filialnummer        Kontonummer                    Neuer Saldo
 100                 0000000 00
                                                    EUR             + {neu}
",
        bis = letzter.format("%d.%m.%Y"),
        vor = vormonat.format("%d.%m.%Y"),
        alt = cent(alt),
        neu = cent(neu),
    );
    let pfad = dir.join(format!("auszug-2026-{m}.pdf"));
    std::fs::write(&pfad, text_pdf(&text)).unwrap();
    pfad
}

/// Erfundener FYRST-Auszug mit beliebigem Zeitraum als Text-PDF `dir/name`. `alt` = alter Saldo
/// in Cent, `buchungen` = (Buchungstag, Betrag in Cent – negativ = Belastung, Gegenpartei, Zweck).
pub fn auszug_pdf_frei(
    dir: &Path,
    name: &str,
    von: chrono::NaiveDate,
    bis: chrono::NaiveDate,
    alt: i64,
    buchungen: &[(chrono::NaiveDate, i64, &str, &str)],
) -> PathBuf {
    let cent = |c: i64| format!("{} {},{:02}", if c < 0 { "-" } else { "+" }, c.abs() / 100, c.abs() % 100);
    let neu = alt + buchungen.iter().map(|b| b.1).sum::<i64>();
    let mut zeilen = String::new();
    for (tag, betrag, gegen, zweck) in buchungen {
        let t = tag.format("%d.%m.");
        let j = tag.format("%Y");
        let vorgang = if *betrag < 0 { "SEPA Überweisung an" } else { "SEPA Überweisung von" };
        zeilen.push_str(&format!(
            " {t}    {t}    {vorgang:<40}    {}\n {j}      {j}      {gegen}\n                     {zweck}\n",
            cent(*betrag)
        ));
    }
    let text = format!(
        "Kontoauszug vom {von} bis {bis}
Kontoinhaber: Beispiel GmbH

 Auszug     Seite   von   IBAN                          Alter Saldo per {vor}
 1          1       1     DE00 0000 0000 0000 0000 00   EUR             {alt}

 Buchung   Valuta    Vorgang                                     Soll           Haben

{zeilen}
 Filialnummer        Kontonummer                    Neuer Saldo
 100                 0000000 00
                                                    EUR             {neu}
",
        von = von.format("%d.%m.%Y"),
        bis = bis.format("%d.%m.%Y"),
        vor = von.pred_opt().unwrap().format("%d.%m.%Y"),
        alt = cent(alt),
        neu = cent(neu),
    );
    let pfad = dir.join(name);
    std::fs::write(&pfad, text_pdf(&text)).unwrap();
    pfad
}

/// Minimales PDF (Courier, WinAnsi) mit einer Textzeile je Zeile von `text`.
pub fn text_pdf(text: &str) -> Vec<u8> {
    let mut inhalt = b"BT /F1 8 Tf 10 TL 20 800 Td\n".to_vec();
    for zeile in text.lines() {
        inhalt.push(b'(');
        for c in zeile.chars() {
            let b = match c {
                '€' => 0x80,
                c if (c as u32) < 256 => c as u32 as u8,
                _ => b'?',
            };
            if matches!(b, b'(' | b')' | b'\\') {
                inhalt.push(b'\\');
            }
            inhalt.push(b);
        }
        inhalt.extend_from_slice(b") Tj T*\n");
    }
    inhalt.extend_from_slice(b"ET");
    let mut stream = format!("<< /Length {} >>\nstream\n", inhalt.len()).into_bytes();
    stream.extend_from_slice(&inhalt);
    stream.extend_from_slice(b"\nendstream");
    let objekte: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        stream,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objekte.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend_from_slice(o);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objekte.len() + 1).as_bytes());
    for o in offsets {
        pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objekte.len() + 1).as_bytes());
    pdf
}
