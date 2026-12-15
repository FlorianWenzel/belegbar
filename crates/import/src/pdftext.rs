//! Textextraktion aus PDFs in reinem Rust – Ersatz für `pdftotext -layout`, wo poppler fehlt
//! (z. B. auf Android).
//!
//! Die Glyphen samt Position liefert `pdf-extract` (Schriften, ToUnicode, Textmatrizen); das
//! Layout baut dieses Modul selbst nach dem Vorbild von `pdftotext -layout`:
//!
//! 1. Glyphen einer Seite nach Grundlinie zu Zeilen gruppieren (Toleranz: ein Drittel der
//!    Schriftgröße), innerhalb der Zeile nach x sortieren.
//! 2. Lücken unter 0,15 em gehören zum Wort, bis 1 em sind ein Leerzeichen, größere Lücken
//!    trennen Spalten.
//! 3. Spalten werden an `x / Zeichenbreite` ausgerichtet, mit mindestens zwei Leerzeichen
//!    Abstand – so bleiben Spalten durch `\s{2,}` erkennbar, Wörter durch genau ein Leerzeichen.
//! 4. Gedrehter Text (z. B. die senkrechte Fußzeile am Seitenrand der FYRST-Auszüge) wird je
//!    Schreibrichtung in ein waagrechtes System gedreht, genauso gesetzt und – wie bei
//!    pdftotext – nach seiner Oberkante zwischen die waagrechten Zeilen einsortiert. Als
//!    Oberkante einer waagrechten Zeile gilt Grundlinie − 0,728 em (Typo-Ascender von
//!    Arial/Helvetica, den auch die Font-Deskriptoren üblicher PDF-Erzeuger angeben).
//!
//! Seiten werden wie bei pdftotext durch einen Seitenvorschub (`\x0c`) getrennt. Unsichtbarer
//! Text (z. B. eine OCR-Ebene) wird wie bei pdftotext mit ausgegeben.

use anyhow::{Result, anyhow};
use belegbar_core::t;
use pdf_extract::{MediaBox, OutputDev, OutputError, Transform};

/// Oberkante einer waagrechten Zeile über der Grundlinie, in em
const ASCENT: f64 = 0.728;

/// Ein Zeichen mit Position (Ursprung oben links, y = Grundlinie) und Breite in Punkt.
#[derive(Debug, Clone)]
struct Glyphe {
    /// Schreibrichtung in Grad (0 = waagrecht), auf ganze Grad gerundet
    richtung: i32,
    x: f64,
    y: f64,
    breite: f64,
    groesse: f64,
    /// Oberkante auf der Seite (für die Einordnung gedrehten Texts)
    oben: f64,
    text: String,
}

#[derive(Default)]
struct Sammler {
    seiten: Vec<Vec<Glyphe>>,
    hoehe: f64,
}

impl OutputDev for Sammler {
    fn begin_page(&mut self, _: u32, media_box: &MediaBox, _: Option<(f64, f64, f64, f64)>) -> Result<(), OutputError> {
        self.hoehe = media_box.ury - media_box.lly;
        self.seiten.push(Vec::new());
        Ok(())
    }
    fn end_page(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn output_character(&mut self, trm: &Transform, width: f64, _: f64, font_size: f64, text: &str) -> Result<(), OutputError> {
        // wie pdf-extract: Seitenlänge des Quadrats mit der Fläche des transformierten Schriftgrads
        let vx = font_size * (trm.m11 + trm.m21);
        let vy = font_size * (trm.m12 + trm.m22);
        let groesse = (vx * vy).abs().sqrt();
        if let Some(seite) = self.seiten.last_mut()
            && groesse > 0.0
            && !text.is_empty()
        {
            let richtung = (trm.m12.atan2(trm.m11).to_degrees().round() as i32).rem_euclid(360);
            let (x, y, breite) = (trm.m31, self.hoehe - trm.m32, width * groesse);
            let oben = if richtung == 0 {
                y - ASCENT * groesse
            } else {
                // Glyphe reicht in Schreibrichtung von y bis y − sin(r)·breite (y nach unten)
                y.min(y - (richtung as f64).to_radians().sin() * breite)
            };
            seite.push(Glyphe { richtung, x, y, breite, groesse, oben, text: text.to_string() });
        }
        Ok(())
    }
    fn begin_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

/// Text eines PDFs im Layout von `pdftotext -layout` (soweit für Kontoauszüge nötig).
pub fn layout_text(pdf: &[u8]) -> Result<String> {
    // lopdf/pdf-extract können bei kaputten Dateien in Panik geraten – als Fehler melden
    let ergebnis = std::panic::catch_unwind(|| -> Result<Sammler> {
        let doc = pdf_extract::Document::load_mem(pdf).map_err(|e| anyhow!(t!("PDF unlesbar: {e}", "can’t read the PDF: {e}")))?;
        let mut s = Sammler::default();
        pdf_extract::output_doc(&doc, &mut s).map_err(|e| anyhow!(t!("PDF-Text nicht lesbar: {e}", "can’t read the text of the PDF: {e}")))?;
        Ok(s)
    });
    let s = ergebnis.map_err(|_| anyhow!(t!("PDF unlesbar (interner Fehler beim Lesen)", "can’t read the PDF (internal error)")))??;
    let mut text = String::new();
    for seite in &s.seiten {
        text.push_str(&seite_text(seite));
        text.push('\x0c');
    }
    Ok(text)
}

/// Eine gesetzte Zeile mit ihrer Oberkante auf der Seite
struct Zeile {
    oben: f64,
    text: String,
}

/// Text einer Seite: waagrechte Zeilen von oben nach unten, gedrehte Zeilen nach ihrer
/// Oberkante dazwischen.
fn seite_text(glyphen: &[Glyphe]) -> String {
    let (waagrecht, gedreht): (Vec<Glyphe>, Vec<Glyphe>) = glyphen.iter().cloned().partition(|g| g.richtung == 0);
    let mut zeilen = setzen(&waagrecht);
    let mut richtungen: Vec<i32> = gedreht.iter().map(|g| g.richtung).collect();
    richtungen.sort();
    richtungen.dedup();
    for r in richtungen {
        let (sin, cos) = (r as f64).to_radians().sin_cos();
        let mut g: Vec<Glyphe> = gedreht
            .iter()
            .filter(|g| g.richtung == r)
            .map(|g| {
                // in Koordinaten mit y nach oben (wie im PDF) um −r drehen
                let (x, y) = (g.x, -g.y);
                let u = x * cos + y * sin;
                let v = -x * sin + y * cos;
                Glyphe { richtung: 0, x: u, y: -v, ..g.clone() }
            })
            .collect();
        let min = g.iter().map(|g| g.x).fold(f64::INFINITY, f64::min);
        for gl in &mut g {
            gl.x -= min;
        }
        for z in setzen(&g) {
            // vor der ersten waagrechten Zeile, deren Oberkante tiefer liegt
            let pos = zeilen.iter().position(|w| w.oben > z.oben).unwrap_or(zeilen.len());
            zeilen.insert(pos, z);
        }
    }
    let mut aus = String::new();
    for z in zeilen {
        aus.push_str(&z.text);
        aus.push('\n');
    }
    aus
}

/// Setzt waagrechte Glyphen zu Zeilen (sortiert nach Grundlinie).
fn setzen(glyphen: &[Glyphe]) -> Vec<Zeile> {
    let mut g: Vec<&Glyphe> = glyphen.iter().filter(|g| !g.text.chars().all(char::is_whitespace)).collect();
    if g.is_empty() {
        return Vec::new();
    }
    // Zeichenbreite für die Spaltenausrichtung: Median der Glyphenbreiten
    let mut breiten: Vec<f64> = g.iter().map(|g| g.breite).filter(|b| *b > 0.0).collect();
    breiten.sort_by(f64::total_cmp);
    let teilung = breiten.get(breiten.len() / 2).copied().unwrap_or(5.0).max(1.0);

    // Zeilen: nach Grundlinie gruppieren
    g.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let mut gruppen: Vec<Vec<&Glyphe>> = Vec::new();
    let mut zeilen_y = f64::NEG_INFINITY;
    for gl in g {
        match gruppen.last_mut() {
            Some(z) if (gl.y - zeilen_y).abs() <= gl.groesse / 3.0 => z.push(gl),
            _ => {
                zeilen_y = gl.y;
                gruppen.push(vec![gl]);
            }
        }
    }

    let mut zeilen = Vec::new();
    for mut z in gruppen {
        z.sort_by(|a, b| a.x.total_cmp(&b.x));
        let oben = z.iter().map(|g| g.oben).fold(f64::INFINITY, f64::min);
        let mut zeile = String::new();
        let mut spalte = 0usize; // Länge von `zeile` in Zeichen
        let mut ende: Option<f64> = None; // rechter Rand des letzten Zeichens
        for gl in z {
            match ende.map(|e| gl.x - e) {
                Some(l) if l < gl.groesse * 0.15 => {}
                Some(l) if l < gl.groesse => {
                    zeile.push(' ');
                    spalte += 1;
                }
                _ => {
                    // neue Spalte: an x ausrichten, mindestens zwei Leerzeichen Abstand
                    let ziel = (gl.x / teilung).round().max(0.0) as usize;
                    let min = if ende.is_some() { spalte + 2 } else { 0 };
                    let neu = ziel.max(min);
                    zeile.extend(std::iter::repeat_n(' ', neu - spalte));
                    spalte = neu;
                }
            }
            zeile.push_str(&gl.text);
            spalte += gl.text.chars().count();
            // überlappende Glyphen (z. B. doppelte Textebene) verschieben das Ende nicht zurück
            let rechts = gl.x + gl.breite;
            ende = Some(ende.map_or(rechts, |e| e.max(rechts)));
        }
        zeilen.push(Zeile { oben, text: zeile.trim_end().to_string() });
    }
    zeilen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gl(richtung: i32, x: f64, y: f64, t: &str) -> Glyphe {
        let oben = if richtung == 0 { y - ASCENT * 10.0 } else { y - 5.0 };
        Glyphe { richtung, x, y, breite: 5.0, groesse: 10.0, oben, text: t.into() }
    }

    #[test]
    fn woerter_und_spalten() {
        // „ab cd" mit normalem Wortabstand, dann eine weite Lücke zur nächsten Spalte
        let g = vec![
            gl(0, 10.0, 100.0, "a"),
            gl(0, 15.0, 100.2, "b"),
            gl(0, 23.0, 100.0, "c"),
            gl(0, 28.0, 100.0, "d"),
            gl(0, 200.0, 99.9, "-"),
            gl(0, 208.0, 100.0, "1"),
            gl(0, 10.0, 112.0, "x"),
        ];
        let t = seite_text(&g);
        let zeilen: Vec<&str> = t.lines().collect();
        assert_eq!(zeilen.len(), 2);
        assert!(zeilen[0].starts_with("  ab cd    "), "{t:?}");
        assert!(zeilen[0].ends_with("- 1"), "{t:?}");
        assert_eq!(zeilen[1].trim(), "x");
    }

    #[test]
    fn gedrehter_text_nach_oberkante() {
        // senkrecht von unten nach oben (90°): x fest, y nimmt ab (Ursprung oben); Oberkante 285
        let mut g = vec![gl(0, 10.0, 50.0, "k"), gl(0, 10.0, 300.0, "u")];
        for (i, c) in ["1", "2", "3"].iter().enumerate() {
            g.push(gl(90, 20.0, 300.0 - i as f64 * 5.0, c));
        }
        let t = seite_text(&g);
        let zeilen: Vec<&str> = t.lines().map(str::trim).collect();
        assert_eq!(zeilen, ["k", "123", "u"]);
    }
}
