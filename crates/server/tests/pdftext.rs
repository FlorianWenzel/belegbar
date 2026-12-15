//! Eingebaute PDF-Textextraktion (reines Rust, für Android) gegen `pdftotext -layout` an den
//! erfundenen Auszügen der Tests. Der Vergleich mit echten Auszügen:
//! `cargo run -p belegbar-import --example pdftext_vergleich -- <verzeichnis>`.

use belegbar_import::fyrst;

mod gemeinsam;
use gemeinsam::*;

fn zusammenfassung(a: &fyrst::Auszug) -> Vec<String> {
    let mut z = vec![format!("{} {} {} {}", a.von, a.bis, a.alter_saldo, a.neuer_saldo)];
    z.extend(a.bewegungen.iter().map(|b| format!("{} {} {} [{}] {:?}", b.datum, b.valuta, b.betrag, b.vorgang, b.zeilen)));
    z
}

#[test]
fn intern_liest_erfundene_auszuege() {
    let tmp = tempfile::tempdir().unwrap();
    for monat in [3, 7, 12] {
        let pdf = auszug_pdf(tmp.path(), monat);
        let text = fyrst::pdf_text_intern(&pdf).unwrap();
        let a = fyrst::parse_text(&text, &pdf).unwrap();
        assert_eq!(a.bewegungen.len(), 2);
        assert_eq!(a.bewegungen[0].vorgang, "SEPA Lastschrifteinzug von");
        assert_eq!(a.bewegungen[0].text(), format!("Software AG RE1000{monat:02} Cloud Office Basis"));
        assert_eq!(a.bewegungen[1].text(), format!("Muster Handel KG Bestellung 47{monat:02}"));
        // gleiches Ergebnis wie mit poppler (falls installiert)
        // (Windows: Git bringt dort xpdf statt poppler mit, das ist kein Maßstab)
        if let Some(referenz) = fyrst::pdftotext(&pdf).unwrap().filter(|_| !cfg!(windows)) {
            let r = fyrst::parse_text(&referenz, &pdf).unwrap();
            assert_eq!(zusammenfassung(&a), zusammenfassung(&r));
        }
    }
}

#[test]
fn intern_meldet_kaputte_pdfs() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("kaputt.pdf");
    std::fs::write(&p, b"%PDF-1.4\nkein echtes PDF").unwrap();
    assert!(fyrst::pdf_text_intern(&p).is_err());
}
