//! Liest die Dateien eines ZIP-Archivs in den Speicher – nur so viel, wie Banken für CAMT-Auszüge brauchen:
//! unkomprimiert oder Deflate, ohne Verschlüsselung und ohne Zip64. Geschrieben wird nie etwas, Pfade im Archiv sind
//! deshalb ungefährlich. Grenzen für Anzahl und entpackte Größe schützen vor ZIP-Bomben.

use crate::bankdatei::MAX_BYTES;
use anyhow::{Result, anyhow, bail};
use belegbar_core::t;
use std::io::Read;

pub const MAX_DATEIEN: usize = 2000;
/// alle Dateien zusammen, entpackt
pub const MAX_GESAMT: usize = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct Eintrag {
    pub name: String,
    pub daten: Vec<u8>,
}

fn u16_(d: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(i..i.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn u32_(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// Alle Dateien (ohne Ordner und ohne `__MACOSX`)
pub fn lesen(d: &[u8]) -> Result<Vec<Eintrag>> {
    let kaputt = || anyhow!(t!("das ZIP-Archiv ist beschädigt", "the ZIP archive is damaged"));
    // Ende des Verzeichnisses: höchstens 64 KB Kommentar dahinter
    let ab = d.len().saturating_sub(22 + 65535);
    let ende = (ab..d.len().saturating_sub(21)).rev().find(|i| d[*i..].starts_with(b"PK\x05\x06")).ok_or_else(kaputt)?;
    let anzahl = u16_(d, ende + 10).ok_or_else(kaputt)?;
    let mut p = u32_(d, ende + 16).ok_or_else(kaputt)?;
    if anzahl > MAX_DATEIEN {
        bail!(t!("mehr als {MAX_DATEIEN} Dateien im ZIP", "more than {MAX_DATEIEN} files in the ZIP"));
    }
    let mut v = Vec::new();
    let mut gesamt = 0;
    for _ in 0..anzahl {
        if !d.get(p..).is_some_and(|r| r.starts_with(b"PK\x01\x02")) {
            return Err(kaputt());
        }
        let feld = |i: usize| u16_(d, p + i).ok_or_else(kaputt);
        let lang = |i: usize| u32_(d, p + i).ok_or_else(kaputt);
        let (flags, methode, pruefsumme, gepackt, groesse) = (feld(8)?, feld(10)?, lang(16)?, lang(20)?, lang(24)?);
        let (name_len, extra, kommentar, kopf) = (feld(28)?, feld(30)?, feld(32)?, lang(42)?);
        let name = String::from_utf8_lossy(d.get(p + 46..p + 46 + name_len).ok_or_else(kaputt)?).into_owned();
        p += 46 + name_len + extra + kommentar;
        if name.ends_with('/') || name.starts_with("__MACOSX/") {
            continue;
        }
        if flags & 1 != 0 {
            bail!(t!("{name}: das ZIP-Archiv ist verschlüsselt", "{name}: the ZIP archive is encrypted"));
        }
        if groesse > MAX_BYTES || gesamt + groesse > MAX_GESAMT {
            bail!(t!("der Inhalt des ZIP-Archivs ist zu groß", "the contents of the ZIP archive are too large"));
        }
        if !d.get(kopf..).is_some_and(|r| r.starts_with(b"PK\x03\x04")) {
            return Err(kaputt());
        }
        let anfang = kopf + 30 + u16_(d, kopf + 26).ok_or_else(kaputt)? + u16_(d, kopf + 28).ok_or_else(kaputt)?;
        let roh = anfang.checked_add(gepackt).and_then(|e| d.get(anfang..e)).ok_or_else(kaputt)?;
        let mut daten = Vec::new();
        match methode {
            0 => daten.extend_from_slice(roh),
            // nie mehr entpacken, als das Verzeichnis angibt
            8 => {
                flate2::read::DeflateDecoder::new(roh).take(groesse as u64 + 1).read_to_end(&mut daten).map_err(|_| kaputt())?;
            }
            _ => bail!(t!("{name}: unbekannte ZIP-Komprimierung", "{name}: unknown ZIP compression")),
        }
        let mut crc = flate2::Crc::new();
        crc.update(&daten);
        if daten.len() != groesse || crc.sum() as usize != pruefsumme {
            return Err(kaputt());
        }
        gesamt += daten.len();
        v.push(Eintrag { name, daten });
    }
    Ok(v)
}

/// ZIP-Archiv für Tests
pub mod beispiel {
    use std::io::Write;

    pub fn packen(dateien: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut aus, mut verzeichnis) = (Vec::new(), Vec::new());
        for (name, daten) in dateien {
            let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(daten).expect("in den Speicher");
            let gepackt = e.finish().expect("in den Speicher");
            let mut crc = flate2::Crc::new();
            crc.update(daten);
            let mut mitte = vec![20, 0, 0, 0, 8, 0, 0, 0, 0, 0];
            for z in [crc.sum(), gepackt.len() as u32, daten.len() as u32] {
                mitte.extend_from_slice(&z.to_le_bytes());
            }
            mitte.extend_from_slice(&(name.len() as u16).to_le_bytes());
            mitte.extend_from_slice(&[0, 0]);
            let kopf = aus.len() as u32;
            aus.extend_from_slice(b"PK\x03\x04");
            aus.extend_from_slice(&mitte);
            aus.extend_from_slice(name.as_bytes());
            aus.extend_from_slice(&gepackt);
            verzeichnis.extend_from_slice(b"PK\x01\x02\x14\x00");
            verzeichnis.extend_from_slice(&mitte);
            verzeichnis.extend_from_slice(&[0; 10]);
            verzeichnis.extend_from_slice(&kopf.to_le_bytes());
            verzeichnis.extend_from_slice(name.as_bytes());
        }
        let (ab, n) = (aus.len() as u32, (dateien.len() as u16).to_le_bytes());
        let laenge = verzeichnis.len() as u32;
        aus.extend(verzeichnis);
        aus.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00");
        aus.extend_from_slice(&n);
        aus.extend_from_slice(&n);
        aus.extend_from_slice(&laenge.to_le_bytes());
        aus.extend_from_slice(&ab.to_le_bytes());
        aus.extend_from_slice(&[0, 0]);
        aus
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liest_und_begrenzt() {
        let z = beispiel::packen(&[("../../boese.xml", b"<a/>"), ("ordner/", b""), ("b.xml", &[b'x'; 5000])]);
        let v = lesen(&z).unwrap();
        assert_eq!(v.iter().map(|e| (e.name.as_str(), e.daten.len())).collect::<Vec<_>>(), [("../../boese.xml", 4), ("b.xml", 5000)]);
        assert!(lesen(&z[..z.len() - 30]).is_err() && lesen(b"PK\x03\x04").is_err());
        // Verzeichnis nennt eine kleinere Größe, als herauskommt
        let bombe = beispiel::packen(&[("b", &vec![0; 1 << 20])]);
        let i = bombe.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        let mut falsch = bombe.clone();
        falsch[i + 24..i + 28].copy_from_slice(&10u32.to_le_bytes());
        assert!(lesen(&falsch).unwrap_err().to_string().contains("beschädigt"));
        falsch[i + 24..i + 28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(lesen(&falsch).unwrap_err().to_string().contains("zu groß"));
        let viele: Vec<(&str, &[u8])> = vec![("a", b""); MAX_DATEIEN + 1];
        assert!(lesen(&beispiel::packen(&viele)).unwrap_err().to_string().contains("mehr als"));
        // beliebige Verstümmelung darf nie abstürzen
        for n in 0..z.len() {
            let mut k = z.clone();
            k[n] ^= 0xFF;
            let _ = lesen(&k);
        }
    }
}
