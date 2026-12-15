//! CAMT.053 (Kontoauszug, ISO 20022) – alle Fassungen von `camt.053.001.02` bis `.001.13`, auch mehrere Auszüge je Datei und
//! mehrere Dateien in einem ZIP, wie Banken sie liefern.
//!
//! Namensräume zählen nicht, nur die Namen der Elemente. Gebucht wird je `Ntry` mit Status `BOOK` **eine** Buchung, wie auf
//! dem Kontoauszug; die Einzelposten einer Sammelbuchung (`TxDtls`) stehen als Metadaten dabei. Das Vorzeichen kommt
//! allein aus `CdtDbtInd`: Auch bei einem Storno (`RvslInd`) nennt es laut Norm die Richtung der Stornobuchung selbst.
//! CAMT.052 (Zwischenbericht) und CAMT.054 haben keinen verlässlichen Schlusssaldo und werden abgelehnt.

use crate::bankdatei::{self, Einzelauszug, Format, Kontoauszug, Umsatz, cent, konto_normal, nur_euro, sauber};
use crate::fyrst::Bewegung;
use crate::{mt940, zip};
use anyhow::{Context, Result, anyhow, bail};
use belegbar_core::t;
use chrono::NaiveDate;
use roxmltree::{Document, Node};
use rust_decimal::Decimal;
use std::str::FromStr;

type N<'a, 'i> = Node<'a, 'i>;

fn kinder<'a, 'i>(n: N<'a, 'i>, name: &'static str) -> impl Iterator<Item = N<'a, 'i>> {
    n.children().filter(move |k| k.is_element() && k.tag_name().name() == name)
}

/// Erstes Element unter dem Pfad
fn pfad<'a, 'i>(n: N<'a, 'i>, namen: &[&'static str]) -> Option<N<'a, 'i>> {
    namen.iter().try_fold(n, |n, name| kinder(n, name).next())
}

fn text(n: N, namen: &[&'static str]) -> Option<String> {
    let t = sauber(&pfad(n, namen)?.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>());
    (!t.is_empty()).then_some(t)
}

fn fehlt(was: &str) -> anyhow::Error {
    anyhow!(t!("`{was}` fehlt in der CAMT-Datei", "`{was}` is missing in the CAMT file"))
}

/// `<Dt>` oder `<DtTm>` in `n`
fn datum(n: N) -> Result<NaiveDate> {
    let t = text(n, &["Dt"]).or_else(|| text(n, &["DtTm"])).ok_or_else(|| fehlt("Dt"))?;
    tag(&t)
}

fn tag(t: &str) -> Result<NaiveDate> {
    t.get(..10)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .ok_or_else(|| anyhow!(t!("ungültiges Datum: {t}", "invalid date: {t}")))
}

/// `<Amt Ccy="EUR">` mit dem Vorzeichen aus `<CdtDbtInd>`
fn betrag(n: N) -> Result<Decimal> {
    let a = pfad(n, &["Amt"]).ok_or_else(|| fehlt("Amt"))?;
    nur_euro(a.attribute("Ccy").unwrap_or(""))?;
    let t = text(n, &["Amt"]).unwrap_or_default();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        bail!(t!("ungültiger Betrag: {t}", "invalid amount: {t}"));
    }
    let b = cent(Decimal::from_str(&t).map_err(|_| anyhow!(t!("ungültiger Betrag: {t}", "invalid amount: {t}")))?, &t)?;
    Ok(if haben(n)? { b } else { -b })
}

fn haben(n: N) -> Result<bool> {
    match text(n, &["CdtDbtInd"]).as_deref() {
        Some("CRDT") => Ok(true),
        Some("DBIT") => Ok(false),
        _ => Err(fehlt("CdtDbtInd")),
    }
}

/// Liest eine XML-Datei; `iban` ist das eingerichtete Konto.
pub fn lesen(daten: &[u8], iban: Option<&str>) -> Result<Kontoauszug> {
    bankdatei::verketten(Format::Camt, "xml", auszuege(daten)?, iban)
}

/// ZIP mit XML-Dateien (auch MT940-Dateien); anderes darin, etwa PDFs, wird mit Hinweis übergangen.
pub fn zip_lesen(daten: &[u8], iban: Option<&str>) -> Result<Kontoauszug> {
    let eintraege = zip::lesen(daten)?;
    if eintraege.iter().any(|e| e.name == "[Content_Types].xml") {
        bail!(bankdatei::excel());
    }
    let (mut v, mut uebergangen, mut format) = (Vec::new(), Vec::new(), None);
    for e in &eintraege {
        let name = e.name.clone();
        let (f, a) = match bankdatei::erkennen(&e.daten).with_context(|| name.clone())? {
            bankdatei::Art::Xml => (Format::Camt, auszuege(&e.daten).with_context(|| name)?),
            bankdatei::Art::Mt940 => (Format::Mt940, mt940::auszuege(&e.daten).with_context(|| name)?),
            _ => {
                uebergangen.push(name);
                continue;
            }
        };
        if *format.get_or_insert(f) != f {
            bail!(t!("das ZIP-Archiv enthält verschiedene Formate", "the ZIP archive contains different formats"));
        }
        v.extend(a);
    }
    let Some(format) = format else {
        bail!(t!("im ZIP-Archiv ist keine CAMT.053-Datei", "there is no CAMT.053 file in the ZIP archive"));
    };
    let mut k = bankdatei::verketten(format, "zip", v, iban)?;
    if !uebergangen.is_empty() {
        let liste = uebergangen.join(", ");
        k.hinweise.push(t!("Nicht gelesen im ZIP-Archiv: {liste}", "Not read in the ZIP archive: {liste}"));
    }
    Ok(k)
}

pub fn auszuege(daten: &[u8]) -> Result<Vec<Einzelauszug>> {
    let (inhalt, _) = bankdatei::dekodieren(daten)?;
    // roxmltree lädt nie externe Entitäten; eine DTD (und damit eigene Entitäten) lehnt es ab
    let optionen = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 5_000_000, ..Default::default() };
    let doc = Document::parse_with_options(&inhalt, optionen)
        .map_err(|e| anyhow!(t!("keine gültige XML-Datei: {e}", "not a valid XML file: {e}")))?;
    let wurzel = doc.root_element();
    let art = if wurzel.tag_name().name() == "Document" { wurzel.first_element_child().map_or("", |k| k.tag_name().name()) } else { "" };
    match art {
        "BkToCstmrStmt" => {}
        "BkToCstmrAcctRpt" => bail!(t!(
            "das ist ein Zwischenbericht (CAMT.052) ohne verlässlichen Schlusssaldo – bitte den Kontoauszug als CAMT.053 exportieren",
            "this is an interim report (CAMT.052) without a reliable closing balance – please export the statement as CAMT.053"
        )),
        "BkToCstmrDbtCdtNtfctn" => bail!(t!(
            "das ist eine Umsatzanzeige (CAMT.054) ohne Salden – bitte den Kontoauszug als CAMT.053 exportieren",
            "this is a notification (CAMT.054) without balances – please export the statement as CAMT.053"
        )),
        _ => bail!(t!(
            "diese XML-Datei ist kein Kontoauszug im Format CAMT.053",
            "this XML file is not a bank statement in the CAMT.053 format"
        )),
    }
    let nachricht = wurzel.first_element_child().expect("oben geprüft");
    kinder(nachricht, "Stmt").map(auszug).collect()
}

fn auszug(s: N) -> Result<Einzelauszug> {
    let konto_id = text(s, &["Acct", "Id", "IBAN"]).or_else(|| text(s, &["Acct", "Id", "Othr", "Id"]));
    if let Some(w) = text(s, &["Acct", "Ccy"]) {
        nur_euro(&w)?;
    }
    let inhaber = text(s, &["Acct", "Ownr", "Nm"]);
    let mut salden: [Option<(NaiveDate, Decimal)>; 3] = [None; 3]; // OPBD, PRCD, CLBD
    for b in kinder(s, "Bal") {
        let i = match text(b, &["Tp", "CdOrPrtry", "Cd"]).as_deref() {
            Some("OPBD") => 0,
            Some("PRCD") => 1,
            Some("CLBD") => 2,
            _ => continue, // verfügbarer Saldo, Zwischenstände
        };
        let neu = (datum(pfad(b, &["Dt"]).ok_or_else(|| fehlt("Dt"))?)?, betrag(b)?);
        if salden[i].is_some_and(|alt| alt != neu) {
            bail!(t!("der Auszug nennt denselben Saldo zweimal verschieden", "the statement gives the same balance twice with different values"));
        }
        salden[i] = Some(neu);
    }
    let [anfang, vortag, ende] = salden;
    if let (Some((_, a)), Some((_, v))) = (anfang, vortag)
        && a != v
    {
        bail!(t!(
            "Anfangssaldo (OPBD) und Schlusssaldo des Vortags (PRCD) widersprechen sich",
            "the opening balance (OPBD) and the previous closing balance (PRCD) contradict each other"
        ));
    }
    let (Some((von, alt)), Some((bis, neu))) = (anfang.or(vortag), ende) else {
        bail!(t!(
            "im Auszug fehlt der Anfangs- oder Schlusssaldo (OPBD bzw. PRCD, CLBD)",
            "the statement has no opening or closing balance (OPBD or PRCD, CLBD)"
        ));
    };
    let (mut umsaetze, mut vorgemerkt) = (Vec::new(), 0);
    for n in kinder(s, "Ntry") {
        // bis .001.07 steht der Status direkt in Sts, danach in Sts/Cd
        match text(n, &["Sts", "Cd"]).or_else(|| text(n, &["Sts"])).as_deref() {
            Some("BOOK") => umsaetze.push(umsatz(n, inhaber.as_deref())?),
            Some("PDNG" | "INFO" | "FUTR") => vorgemerkt += 1,
            s => {
                let s = s.unwrap_or("–");
                bail!(t!("unbekannter Buchungsstatus: {s}", "unknown booking status: {s}"));
            }
        }
    }
    let von = match text(s, &["FrToDt", "FrDtTm"]).or_else(|| text(s, &["FrToDt", "FrDt"])) {
        Some(t) => tag(&t)?.min(bis),
        None => bankdatei::erster_tag(von, bis, &umsaetze),
    };
    Ok(Einzelauszug { konto: konto_id.as_deref().and_then(konto_normal).or(konto_id), von, bis, alt, neu, umsaetze, vorgemerkt })
}

/// Name einer Partei: bis .001.07 `Dbtr/Nm`, danach `Dbtr/Pty/Nm`
fn partei(tx: N, rolle: &'static str) -> Option<String> {
    let p = pfad(tx, &["RltdPties", rolle])?;
    text(p, &["Nm"]).or_else(|| text(p, &["Pty", "Nm"])).or_else(|| text(p, &["Agt", "FinInstnId", "Nm"]))
}

struct Einzelheiten {
    name: Option<String>,
    zweck: Option<String>,
    referenz: Option<String>,
}

fn einzelheiten(tx: N, gutschrift: bool, storno: bool, inhaber: Option<&str>) -> Einzelheiten {
    let fremd = |n: &String| inhaber.is_none_or(|i| !i.eq_ignore_ascii_case(n));
    // Beim Storno bleiben die Rollen der ursprünglichen Zahlung
    let (zuerst, sonst) = if gutschrift != storno { (("Dbtr", "UltmtDbtr"), ("Cdtr", "UltmtCdtr")) } else { (("Cdtr", "UltmtCdtr"), ("Dbtr", "UltmtDbtr")) };
    let direkt = partei(tx, zuerst.0).filter(fremd);
    let letzter = partei(tx, zuerst.1).filter(fremd);
    // der andere Beteiligte zählt nur, wenn er nicht der Kontoinhaber ist (oder sein kann)
    let andere = || inhaber.and_then(|_| partei(tx, sonst.0).or_else(|| partei(tx, sonst.1))).filter(fremd);
    let abweichend = letzter.clone().filter(|l| direkt.as_ref().is_some_and(|d| d != l));
    let name = direkt.or(letzter).or_else(andere);

    let verwendung = pfad(tx, &["RmtInf"]).map(|r| {
        let frei: Vec<String> = kinder(r, "Ustrd").filter_map(|u| text(u, &[])).collect();
        if !frei.is_empty() {
            return frei.join(" ");
        }
        kinder(r, "Strd")
            .flat_map(|s| {
                let rechnung = kinder(s, "RfrdDocInf").filter_map(|d| text(d, &["Nb"]));
                let referenz = text(s, &["CdtrRefInf", "Ref"]);
                rechnung.chain(referenz).chain(kinder(s, "AddtlRmtInf").filter_map(|a| text(a, &[]))).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join(" ")
    });
    let mut referenz = text(tx, &["Refs", "EndToEndId"]).filter(|r| r != "NOTPROVIDED");
    let mut zweck = verwendung.filter(|v| !v.is_empty());
    if let Some(z) = zweck.as_deref().filter(|z| z.contains("SVWZ+")) {
        let s = mt940::sepa(&[z.to_string()]);
        referenz = referenz.or(s.referenz);
        zweck = Some(s.zweck);
    }
    if let Some(a) = abweichend {
        zweck = Some([zweck.unwrap_or_default(), mt940::abweichend(&a)].join(" ").trim().to_string());
    }
    Einzelheiten { name, zweck, referenz }
}

fn umsatz(n: N, inhaber: Option<&str>) -> Result<Umsatz> {
    let wert = betrag(n)?;
    let datum_ = datum(pfad(n, &["BookgDt"]).ok_or_else(|| fehlt("BookgDt"))?)?;
    let valuta = pfad(n, &["ValDt"]).map(datum).transpose()?.unwrap_or(datum_);
    let storno = matches!(text(n, &["RvslInd"]).as_deref(), Some("true" | "1"));
    let vorgang = text(n, &["AddtlNtryInf"]).unwrap_or_default();
    let posten: Vec<N> = kinder(n, "NtryDtls").flat_map(|d| kinder(d, "TxDtls")).collect();
    let gutschrift = haben(n)?;
    let (zeilen, referenz, einzel) = match posten.as_slice() {
        [] => (vec![], None, vec![]),
        [tx] => {
            let e = einzelheiten(*tx, gutschrift, storno, inhaber);
            (e.name.into_iter().chain(e.zweck).collect(), e.referenz, vec![])
        }
        viele => {
            let einzel: Vec<String> = viele
                .iter()
                .map(|tx| {
                    let e = einzelheiten(*tx, gutschrift, storno, inhaber);
                    let b = pfad(*tx, &["Amt"]).or_else(|| pfad(*tx, &["AmtDtls", "TxAmt", "Amt"]));
                    let b = b.and_then(|a| Some(format!("{} {}", a.text()?.trim(), a.attribute("Ccy")?)));
                    e.name.into_iter().chain(e.zweck).chain(b).collect::<Vec<_>>().join(" · ")
                })
                .filter(|e| !e.is_empty())
                .collect();
            let titel = if vorgang.is_empty() { "Sammelbuchung".to_string() } else { vorgang.clone() };
            (vec![titel, format!("{} Einzelposten: {}", viele.len(), einzel.join("; "))], None, einzel)
        }
    };
    let zeilen = if zeilen.is_empty() && !vorgang.is_empty() { vec![vorgang.clone()] } else { zeilen };
    Ok(Umsatz { b: Bewegung { datum: datum_, valuta, betrag: wert, vorgang, zeilen }, referenz, einzel })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOPF_02: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.02"><BkToCstmrStmt><GrpHdr><MsgId>1</MsgId></GrpHdr>"#;
    const ENDE: &str = "</BkToCstmrStmt></Document>";

    fn saldo(code: &str, betrag: &str, tag: &str) -> String {
        let (art, b) = betrag.strip_prefix('-').map_or(("CRDT", betrag), |b| ("DBIT", b));
        format!("<Bal><Tp><CdOrPrtry><Cd>{code}</Cd></CdOrPrtry></Tp><Amt Ccy=\"EUR\">{b}</Amt><CdtDbtInd>{art}</CdtDbtInd><Dt><Dt>{tag}</Dt></Dt></Bal>")
    }

    fn auszug(salden: &str, umsaetze: &str) -> String {
        format!("<Stmt><Id>A</Id><Acct><Id><IBAN>DE39999999990012345678</IBAN></Id><Ccy>EUR</Ccy><Ownr><Nm>Beispiel GmbH</Nm></Ownr></Acct>{salden}{umsaetze}</Stmt>")
    }

    fn eintrag(betrag: &str, art: &str, kopf: &str, rest: &str) -> String {
        format!("<Ntry><Amt Ccy=\"EUR\">{betrag}</Amt><CdtDbtInd>{art}</CdtDbtInd>{kopf}<BookgDt><Dt>2026-03-02</Dt></BookgDt><ValDt><Dt>2026-03-03</Dt></ValDt>{rest}</Ntry>")
    }

    fn l(xml: &str) -> Result<Kontoauszug> {
        lesen(xml.as_bytes(), None)
    }

    #[test]
    fn version_02_mit_allem() {
        let u = [
            eintrag("11.90", "DBIT", "<Sts>BOOK</Sts>", "<NtryDtls><TxDtls><Refs><EndToEndId>E-1</EndToEndId></Refs><RltdPties><Dbtr><Nm>Beispiel GmbH</Nm></Dbtr><Cdtr><Nm>Software AG</Nm></Cdtr><UltmtCdtr><Nm>Cloud SE</Nm></UltmtCdtr></RltdPties><RmtInf><Ustrd>RE1 Cloud</Ustrd><Ustrd>Office &amp; mehr</Ustrd></RmtInf></TxDtls></NtryDtls>"),
            // Rücklastschrift: Gutschrift, die Rollen bleiben wie bei der Belastung
            eintrag("11.90", "CRDT", "<RvslInd>true</RvslInd><Sts>BOOK</Sts>", "<NtryDtls><TxDtls><Refs><EndToEndId>NOTPROVIDED</EndToEndId></Refs><RltdPties><Dbtr><Nm>Beispiel GmbH</Nm></Dbtr><Cdtr><Nm>Software AG</Nm></Cdtr></RltdPties></TxDtls></NtryDtls>"),
            eintrag("5", "DBIT", "<Sts>BOOK</Sts>", "<AddtlNtryInf>Kontoführung</AddtlNtryInf>"),
            eintrag("99.00", "DBIT", "<Sts>PDNG</Sts>", ""),
            eintrag("30.00", "CRDT", "<Sts>BOOK</Sts>", "<NtryDtls><Btch><NbOfTxs>2</NbOfTxs></Btch><TxDtls><AmtDtls><TxAmt><Amt Ccy=\"EUR\">10.00</Amt></TxAmt></AmtDtls><RltdPties><Dbtr><Nm>Anna</Nm></Dbtr></RltdPties><RmtInf><Strd><CdtrRefInf><Ref>RF18</Ref></CdtrRefInf></Strd></RmtInf></TxDtls><TxDtls><RltdPties><Dbtr><Nm>Bert</Nm></Dbtr></RltdPties></TxDtls></NtryDtls><AddtlNtryInf>SEPA-Sammler</AddtlNtryInf>"),
        ]
        .concat();
        let salden = saldo("PRCD", "100.00", "2026-02-27") + &saldo("CLBD", "125.00", "2026-03-31") + &saldo("CLAV", "0.00", "2026-03-31");
        let k = l(&format!("{KOPF_02}{}{ENDE}", auszug(&salden, &u))).unwrap();
        let z: Vec<(String, String)> = k.umsaetze.iter().map(|u| (u.b.betrag.to_string(), u.b.text())).collect();
        let z: Vec<(&str, &str)> = z.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(z, [
            ("-11.9", "Software AG RE1 Cloud Office & mehr (abweichend: Cloud SE)"),
            ("11.9", "Software AG"),
            ("-5", "Kontoführung"),
            ("30", "SEPA-Sammler 2 Einzelposten: Anna · RF18 · 10.00 EUR; Bert"),
        ]);
        assert_eq!((k.umsaetze[0].referenz.as_deref(), k.umsaetze[1].referenz.as_deref(), k.umsaetze[3].einzel.len()), (Some("E-1"), None, 2));
        assert_eq!((k.von.to_string().as_str(), k.bis.to_string().as_str(), k.konto.as_deref()), ("2026-02-28", "2026-03-31", Some("DE39999999990012345678")));
        assert!(k.hinweise[0].contains("1 vorgemerkte"));
    }

    #[test]
    fn version_08_mit_namensraum_und_pty() {
        let u = "<c:Ntry><c:Amt Ccy='EUR'>1190.00</c:Amt><c:CdtDbtInd>CRDT</c:CdtDbtInd><c:Sts><c:Cd>BOOK</c:Cd></c:Sts><c:BookgDt><c:DtTm>2026-03-02T09:00:00+01:00</c:DtTm></c:BookgDt><c:NtryDtls><c:TxDtls><c:RltdPties><c:Dbtr><c:Pty><c:Nm>Müller\n &amp; Söhne</c:Nm></c:Pty></c:Dbtr></c:RltdPties><c:RmtInf><c:Ustrd>EREF+X1 SVWZ+Rechnung 17 ABWA+Nora</c:Ustrd></c:RmtInf></c:TxDtls></c:NtryDtls></c:Ntry>";
        let s = |x: String| x.replace("</", "</c:").replace('<', "<c:").replace("<c:/c:", "</c:");
        let salden = s(saldo("OPBD", "-10.00", "2026-03-02") + &saldo("CLBD", "1180.00", "2026-03-02"));
        let xml = format!("<c:Document xmlns:c='urn:iso:std:iso:20022:tech:xsd:camt.053.001.08'><c:BkToCstmrStmt><c:Stmt><c:FrToDt><c:FrDtTm>2026-03-02T00:00:00</c:FrDtTm></c:FrToDt>{salden}{u}</c:Stmt></c:BkToCstmrStmt></c:Document>");
        let k = l(&xml).unwrap();
        let b = &k.umsaetze[0];
        assert_eq!((b.b.gegenpartei(), b.b.zeilen[1].as_str(), b.referenz.as_deref()), ("Müller & Söhne", "Rechnung 17 ABWA+Nora", Some("X1")));
        // auch ISO-8859-1
        let latin: Vec<u8> = xml.chars().map(|c| c as u8).collect();
        assert_eq!(lesen(&latin, None).unwrap().umsaetze[0].b.gegenpartei(), "Müller & Söhne");
    }

    #[test]
    fn mehrere_auszuege_und_zip() {
        let tag = |t: u32, alt: &str, neu: &str, b: &str| {
            let u = eintrag(b, "CRDT", "<Sts>BOOK</Sts>", "").replace("2026-03-02", &format!("2026-03-{t:02}"));
            auszug(&(saldo("OPBD", alt, &format!("2026-03-{t:02}")) + &saldo("CLBD", neu, &format!("2026-03-{t:02}"))), &u)
        };
        let (a, b, c) = (tag(2, "0.00", "1.00", "1.00"), tag(3, "1.00", "3.00", "2.00"), tag(4, "3.00", "6.00", "3.00"));
        let k = l(&format!("{KOPF_02}{b}{a}{a}{c}{ENDE}")).unwrap();
        assert_eq!((k.umsaetze.len(), k.salden.unwrap().alt, k.salden.unwrap().neu), (3, Decimal::ZERO, Decimal::from(6)));
        let e = l(&format!("{KOPF_02}{a}{c}{ENDE}")).unwrap_err().to_string();
        assert!(e.contains("fehlt ein Auszug"), "{e}");

        let datei = |s: &str| format!("{KOPF_02}{s}{ENDE}");
        let z = zip::beispiel::packen(&[("3.xml", datei(&c).as_bytes()), ("2.xml", datei(&b).as_bytes()), ("1.xml", datei(&a).as_bytes()), ("auszug.pdf", b"%PDF-1.4")]);
        let k = zip_lesen(&z, None).unwrap();
        assert_eq!((k.umsaetze.len(), k.endung), (3, "zip"));
        assert!(k.hinweise[0].contains("auszug.pdf"));
        assert!(zip_lesen(&zip::beispiel::packen(&[("a.pdf", b"%PDF")]), None).is_err());
        assert!(zip_lesen(&zip::beispiel::packen(&[("[Content_Types].xml", b"<a/>")]), None).unwrap_err().to_string().contains("Excel"));

        // zwei Konten: nur mit eingerichteter IBAN, dann das richtige
        let fremd = c.replace("DE39999999990012345678", "DE12999999990012345679");
        let zwei = datei(&format!("{a}{fremd}"));
        assert!(l(&zwei).unwrap_err().to_string().contains("mehrere Konten"));
        assert_eq!(lesen(zwei.as_bytes(), Some("DE39999999990012345678")).unwrap().umsaetze.len(), 1);
    }

    #[test]
    fn ablehnen() {
        let gut = saldo("OPBD", "10.00", "2026-03-02") + &saldo("CLBD", "5.00", "2026-03-02");
        let u = eintrag("5.00", "DBIT", "<Sts>BOOK</Sts>", "");
        let x = |s: &str, u: &str| l(&format!("{KOPF_02}{}{ENDE}", auszug(s, u))).map(|_| ()).unwrap_err().to_string();
        assert!(l(&format!("{KOPF_02}{}{ENDE}", auszug(&gut, &u))).is_ok());
        assert!(x(&gut, "").contains("≠ neuer Saldo"));
        assert!(x(&saldo("OPBD", "10.00", "2026-03-02"), &u).contains("fehlt der Anfangs- oder Schlusssaldo"));
        assert!(x(&(gut.clone() + &saldo("PRCD", "11.00", "2026-03-01")), &u).contains("widersprechen"));
        assert!(x(&gut, &u.replace("\"EUR\"", "\"USD\"")).contains("Währung USD"));
        assert!(x(&gut, &u.replace("BOOK", "XXXX")).contains("Buchungsstatus"));
        assert!(x(&gut, &u.replace("5.00", "5.001")).contains("Nachkommastellen"));
        assert!(x(&gut, &u.replace("5.00", "-5.00")).contains("ungültiger Betrag"));
        assert!(x(&gut, &u.replace("<BookgDt><Dt>2026-03-02", "<BookgDt><Dt>2026-03-09")).contains("nach dem Schlusssaldo"));
        assert!(l("<Document><BkToCstmrAcctRpt/></Document>").unwrap_err().to_string().contains("CAMT.052"));
        assert!(l("<Document><BkToCstmrDbtCdtNtfctn/></Document>").unwrap_err().to_string().contains("CAMT.054"));
        assert!(l("<Invoice/>").is_err() && l("<a").is_err());
    }

    #[test]
    fn tief_verschachtelt() {
        let n = 300_000;
        assert!(l(&format!("<Document>{}{}</Document>", "<a>".repeat(n), "</a>".repeat(n))).is_err());
        assert!(l(&"<a>".repeat(n)).is_err());
    }

    #[test]
    fn keine_entitaeten() {
        for dtd in ["<!ENTITY x SYSTEM \"file:///etc/passwd\">", "<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;\">"] {
            let e = l(&format!("<?xml version=\"1.0\"?><!DOCTYPE Document [{dtd}]><Document><BkToCstmrStmt/></Document>")).unwrap_err();
            assert!(e.to_string().contains("keine gültige XML-Datei"), "{e}");
        }
    }
}
