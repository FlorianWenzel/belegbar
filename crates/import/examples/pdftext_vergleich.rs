//! Vergleicht für alle PDFs der angegebenen Verzeichnisse/Dateien das Ergebnis des FYRST-Parsers
//! auf Basis von `pdftotext -layout` mit dem der eingebauten Extraktion (reines Rust).
//!
//! ```sh
//! cargo run -p belegbar-import --example pdftext_vergleich -- <verzeichnis-oder-pdf>…
//! ```
//!
//! Gibt je Auszug „identisch" oder die genauen Unterschiede aus; Exit-Code 1 bei Unterschieden.
//! Mit `--text` werden zusätzlich die abweichenden Textzeilen gezeigt.

use belegbar_import::fyrst::{self, Auszug};
use std::path::{Path, PathBuf};

fn zusammenfassung(a: &Auszug) -> Vec<String> {
    let mut z = vec![format!("Zeitraum {} – {}", a.von, a.bis), format!("Saldo {} → {}", a.alter_saldo, a.neuer_saldo)];
    for (i, b) in a.bewegungen.iter().enumerate() {
        z.push(format!("#{i} {} {} {} [{}] {:?}", b.datum, b.valuta, b.betrag, b.vorgang, b.zeilen));
    }
    z
}

fn main() {
    let mut text = false;
    let mut pdfs: Vec<PathBuf> = Vec::new();
    for a in std::env::args().skip(1) {
        if a == "--text" {
            text = true;
            continue;
        }
        let p = PathBuf::from(&a);
        if p.is_dir() {
            let mut d: Vec<PathBuf> = std::fs::read_dir(&p)
                .expect("Verzeichnis lesbar")
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")))
                .collect();
            d.sort();
            pdfs.extend(d);
        } else {
            pdfs.push(p);
        }
    }
    let mut abweichend = 0;
    for pdf in &pdfs {
        let name = pdf.file_name().unwrap_or_default().to_string_lossy();
        let referenz = fyrst::pdftotext(pdf).expect("pdftotext").expect("pdftotext installiert");
        let intern = match fyrst::pdf_text_intern(pdf) {
            Ok(t) => t,
            Err(e) => {
                println!("{name}: eingebaute Extraktion fehlgeschlagen: {e:#}");
                abweichend += 1;
                continue;
            }
        };
        let r = fyrst::parse_text(&referenz, Path::new(pdf));
        let i = fyrst::parse_text(&intern, Path::new(pdf));
        match (r, i) {
            (Ok(r), Ok(i)) => {
                let (zr, zi) = (zusammenfassung(&r), zusammenfassung(&i));
                if zr == zi {
                    println!("{name}: identisch ({} Bewegungen)", r.bewegungen.len());
                } else {
                    abweichend += 1;
                    println!("{name}: UNTERSCHIEDE");
                    for k in 0..zr.len().max(zi.len()) {
                        let (a, b) = (zr.get(k), zi.get(k));
                        if a != b {
                            println!("  pdftotext: {}", a.map(String::as_str).unwrap_or("–"));
                            println!("  intern:    {}", b.map(String::as_str).unwrap_or("–"));
                        }
                    }
                }
            }
            (r, i) => {
                abweichend += 1;
                println!("{name}: pdftotext {:?} / intern {:?}", r.err().map(|e| e.to_string()), i.err().map(|e| e.to_string()));
            }
        }
        if text {
            let norm = |t: &str| t.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>();
            let (a, b) = (norm(&referenz), norm(&intern));
            for k in 0..a.len().max(b.len()) {
                if a.get(k) != b.get(k) {
                    println!("  Zeile {k}: {:?}\n           {:?}", a.get(k), b.get(k));
                }
            }
        }
    }
    println!("{} Auszüge, {} mit Unterschieden", pdfs.len(), abweichend);
    std::process::exit(if abweichend > 0 { 1 } else { 0 });
}
