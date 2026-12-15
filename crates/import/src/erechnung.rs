//! E-Rechnungen: ZUGFeRD/Factur-X (XML als Anhang im PDF) und XRechnung (XML-Datei, UBL oder CII).
//!
//! Gelesen werden nur die Kopfdaten, die die Begleitdatei eines Belegs braucht. Die Werte stehen
//! exakt so im XML; geschätzt wird nichts. Gutschriften haben einen negativen Bruttobetrag.

use belegbar_core::belege::{Begleit, Herkunft};
use belegbar_core::sprache::Text;
use belegbar_core::t;
use chrono::NaiveDate;
use roxmltree::{Document, Node};
use rust_decimal::Decimal;
use std::str::FromStr;

/// Kopfdaten einer E-Rechnung.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ERechnung {
    pub datum: Option<NaiveDate>,
    /// Bruttobetrag (BT-112), bei Gutschriften negativ
    pub brutto: Option<Decimal>,
    pub waehrung: Option<String>,
    pub lieferant: Option<String>,
    pub nummer: Option<String>,
    /// nur bei genau einem Steuersatz
    pub ust_satz: Option<Decimal>,
    pub ust_betrag: Option<Decimal>,
}

impl ERechnung {
    /// Übernimmt die vorhandenen Werte in die Begleitdatei.
    pub fn uebernehmen(&self, b: &mut Begleit, quelle: Herkunft) {
        b.quelle = quelle;
        b.datum = self.datum.or(b.datum);
        b.betrag = self.brutto.or(b.betrag);
        b.lieferant = self.lieferant.clone().or(b.lieferant.take());
        b.rechnungsnummer = self.nummer.clone().or(b.rechnungsnummer.take());
        b.ust_satz = self.ust_satz.or(b.ust_satz);
        b.ust_betrag = self.ust_betrag.or(b.ust_betrag);
        if let Some(w) = &self.waehrung {
            b.waehrung = w.clone();
        }
    }
}

fn kind<'a, 'i>(n: Node<'a, 'i>, namen: &[&str]) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && namen.contains(&c.tag_name().name()))
}

/// Folgt einem Pfad lokaler Elementnamen; je Schritt sind Alternativen (ZUGFeRD 1 / 2) möglich.
fn pfad<'a, 'i>(n: Node<'a, 'i>, schritte: &[&[&str]]) -> Option<Node<'a, 'i>> {
    schritte.iter().try_fold(n, |n, s| kind(n, s))
}

fn text(n: Option<Node>) -> Option<String> {
    let t = n?.text()?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

fn zahl(n: Option<Node>) -> Result<Option<Decimal>, Text> {
    text(n).map(|t| Decimal::from_str(&t).map_err(|_| t!("ungültiger Betrag im XML: {t}", "invalid amount in the XML: {t}"))).transpose()
}

/// Betrag unter mehreren gleichnamigen Elementen: bevorzugt der in Rechnungswährung (`currencyID`),
/// denn bei Fremdwährung steht die Steuer zusätzlich in Landeswährung da.
fn in_waehrung<'a, 'i>(knoten: Vec<Node<'a, 'i>>, waehrung: Option<&str>) -> Option<Node<'a, 'i>> {
    knoten.iter().copied().find(|n| n.attribute("currencyID") == waehrung).or(knoten.first().copied())
}

fn alle<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> Vec<Node<'a, 'i>> {
    n.children().filter(|c| c.is_element() && c.tag_name().name() == name).collect()
}

/// Der Steuersatz, wenn es genau einen gibt.
fn ein_satz(saetze: Vec<Decimal>) -> Option<Decimal> {
    let erster = *saetze.first()?;
    saetze.iter().all(|s| *s == erster).then(|| erster.normalize())
}

/// Liest eine E-Rechnung aus XML (CII oder UBL).
pub fn xml_lesen(daten: &[u8]) -> Result<ERechnung, Text> {
    let roh = std::str::from_utf8(daten).map_err(|_| t!("XML ist nicht UTF-8-kodiert", "the XML is not UTF-8"))?;
    // DTDs lehnt roxmltree ab (keine Entity-Expansion)
    let doc = Document::parse(roh.trim_start_matches('\u{feff}')).map_err(|e| t!("XML nicht lesbar: {e}", "can’t read the XML: {e}"))?;
    let w = doc.root_element();
    match w.tag_name().name() {
        "CrossIndustryInvoice" | "CrossIndustryDocument" => cii(w),
        "Invoice" => ubl(w, false),
        "CreditNote" => ubl(w, true),
        n => Err(t!(
            "keine E-Rechnung: Wurzelelement <{n}> (erwartet CrossIndustryInvoice, Invoice oder CreditNote)",
            "not an e-invoice: root element <{n}> (expected CrossIndustryInvoice, Invoice or CreditNote)"
        )),
    }
}

/// Ohne Rechnungsnummer und Bruttobetrag ist es keine brauchbare Rechnung.
fn vollstaendig(mut r: ERechnung, gutschrift: bool) -> Result<ERechnung, Text> {
    if r.nummer.is_none() || r.brutto.is_none() {
        return Err(t!(
            "E-Rechnung unvollständig: Rechnungsnummer oder Bruttobetrag fehlt",
            "the e-invoice is incomplete: the invoice number or the total amount is missing"
        ));
    }
    if gutschrift {
        // Gutschriften nennen positive Beträge; für die Buchhaltung kehrt sich das Vorzeichen um
        r.brutto = r.brutto.map(|b| -b);
        r.ust_betrag = r.ust_betrag.map(|b| -b);
    }
    Ok(r)
}

fn cii(w: Node) -> Result<ERechnung, Text> {
    let kopf = kind(w, &["ExchangedDocument", "HeaderExchangedDocument"]).ok_or_else(|| t!("E-Rechnung ohne Kopf (ExchangedDocument)", "the e-invoice has no header (ExchangedDocument)"))?;
    let handel = kind(w, &["SupplyChainTradeTransaction", "SpecifiedSupplyChainTradeTransaction"])
        .ok_or_else(|| t!("E-Rechnung ohne SupplyChainTradeTransaction", "the e-invoice has no SupplyChainTradeTransaction"))?;
    let abrechnung = kind(handel, &["ApplicableHeaderTradeSettlement", "ApplicableSupplyChainTradeSettlement"])
        .ok_or_else(|| t!("E-Rechnung ohne Abrechnungsdaten", "the e-invoice has no settlement data"))?;
    let summen = kind(abrechnung, &["SpecifiedTradeSettlementHeaderMonetarySummation", "SpecifiedTradeSettlementMonetarySummation"])
        .ok_or_else(|| t!("E-Rechnung ohne Summen", "the e-invoice has no totals"))?;
    let waehrung = text(kind(abrechnung, &["InvoiceCurrencyCode"]));
    let datum = match text(pfad(kopf, &[&["IssueDateTime"], &["DateTimeString"]])) {
        Some(t) => Some(
            NaiveDate::parse_from_str(&t, "%Y%m%d")
                .or_else(|_| NaiveDate::parse_from_str(&t, "%Y-%m-%d"))
                .map_err(|_| t!("ungültiges Rechnungsdatum im XML: {t}", "invalid invoice date in the XML: {t}"))?,
        ),
        None => None,
    };
    let mut saetze = Vec::new();
    for s in alle(abrechnung, "ApplicableTradeTax") {
        saetze.extend(zahl(kind(s, &["RateApplicablePercent", "ApplicablePercent"]))?);
    }
    let gutschrift = text(kind(kopf, &["TypeCode"])).is_some_and(|t| t == "381");
    vollstaendig(
        ERechnung {
            datum,
            brutto: zahl(kind(summen, &["GrandTotalAmount"]))?,
            lieferant: text(pfad(
                handel,
                &[
                    &["ApplicableHeaderTradeAgreement", "ApplicableSupplyChainTradeAgreement"],
                    &["SellerTradeParty"],
                    &["Name"],
                ],
            )),
            nummer: text(kind(kopf, &["ID"])),
            ust_satz: ein_satz(saetze),
            ust_betrag: zahl(in_waehrung(alle(summen, "TaxTotalAmount"), waehrung.as_deref()))?,
            waehrung,
        },
        gutschrift,
    )
}

fn ubl(w: Node, gutschrift: bool) -> Result<ERechnung, Text> {
    let waehrung = text(kind(w, &["DocumentCurrencyCode"]));
    let summen = kind(w, &["LegalMonetaryTotal"]).ok_or_else(|| t!("E-Rechnung ohne LegalMonetaryTotal", "the e-invoice has no LegalMonetaryTotal"))?;
    let partei = pfad(w, &[&["AccountingSupplierParty"], &["Party"]]);
    let datum = match text(kind(w, &["IssueDate"])) {
        Some(t) => {
            Some(NaiveDate::parse_from_str(&t, "%Y-%m-%d").map_err(|_| t!("ungültiges Rechnungsdatum im XML: {t}", "invalid invoice date in the XML: {t}"))?)
        }
        None => None,
    };
    let mut saetze = Vec::new();
    let mut steuern = Vec::new();
    for t in alle(w, "TaxTotal") {
        steuern.extend(kind(t, &["TaxAmount"]));
        for s in alle(t, "TaxSubtotal") {
            saetze.extend(zahl(pfad(s, &[&["TaxCategory"], &["Percent"]]))?);
        }
    }
    let gutschrift = gutschrift || text(kind(w, &["InvoiceTypeCode"])).is_some_and(|t| t == "381");
    vollstaendig(
        ERechnung {
            datum,
            brutto: zahl(kind(summen, &["TaxInclusiveAmount"]))?,
            lieferant: partei.and_then(|p| {
                text(pfad(p, &[&["PartyLegalEntity"], &["RegistrationName"]])).or_else(|| text(pfad(p, &[&["PartyName"], &["Name"]])))
            }),
            nummer: text(kind(w, &["ID"])),
            ust_satz: ein_satz(saetze),
            ust_betrag: zahl(in_waehrung(steuern, waehrung.as_deref()))?,
            waehrung,
        },
        gutschrift,
    )
}

/// Dateinamen des Rechnungs-XML im PDF (ZUGFeRD 1/2, Factur-X, XRechnung-Profil)
const ANHAENGE: [&str; 3] = ["factur-x.xml", "zugferd-invoice.xml", "xrechnung.xml"];

/// Das in ein PDF eingebettete Rechnungs-XML, falls vorhanden.
pub fn xml_aus_pdf(pdf: &[u8]) -> Option<Vec<u8>> {
    let doc = lopdf::Document::load_mem(pdf).ok()?;
    doc.objects.values().find_map(|o| anhang(&doc, o, 0))
}

/// Sucht in einem Objekt (auch verschachtelt) eine Dateispezifikation mit passendem Namen.
fn anhang(doc: &lopdf::Document, o: &lopdf::Object, tiefe: usize) -> Option<Vec<u8>> {
    if tiefe > 16 {
        return None;
    }
    match o {
        lopdf::Object::Array(a) => a.iter().find_map(|o| anhang(doc, o, tiefe + 1)),
        lopdf::Object::Dictionary(d) => {
            let passt = [&b"UF"[..], b"F"].iter().any(|k| {
                d.get(k)
                    .ok()
                    .and_then(|n| doc.dereference(n).ok())
                    .and_then(|(_, n)| lopdf::decode_text_string(n).ok())
                    .is_some_and(|n| ANHAENGE.contains(&n.trim().to_lowercase().as_str()))
            });
            if passt && let Some(inhalt) = eingebettet(doc, d) {
                return Some(inhalt);
            }
            d.iter().find_map(|(_, o)| anhang(doc, o, tiefe + 1))
        }
        _ => None,
    }
}

fn eingebettet(doc: &lopdf::Document, spez: &lopdf::Dictionary) -> Option<Vec<u8>> {
    let ef = doc.dereference(spez.get(b"EF").ok()?).ok()?.1.as_dict().ok()?;
    let strom = [&b"UF"[..], b"F"].iter().find_map(|k| doc.dereference(ef.get(k).ok()?).ok()?.1.as_stream().ok())?;
    if strom.dict.has(b"Filter") { strom.decompressed_content().ok() } else { Some(strom.content.clone()) }
}

/// Liest die Rechnungsdaten aus einer Belegdatei, wenn sie eine E-Rechnung ist.
///
/// XML muss eine lesbare E-Rechnung sein (sonst Fehler). Ein PDF ohne Rechnungs-XML ist ein
/// gewöhnlicher Beleg (`None`); ein vorhandenes, aber unlesbares XML ist ein Fehler, damit die Daten
/// nicht stillschweigend fehlen. Bilder: immer `None`.
pub fn lesen(daten: &[u8], endung: &str) -> Result<Option<(ERechnung, Herkunft)>, Text> {
    match endung.to_ascii_lowercase().as_str() {
        "xml" => Ok(Some((xml_lesen(daten)?, Herkunft::Xrechnung))),
        "pdf" => match xml_aus_pdf(daten) {
            Some(x) => Ok(Some((xml_lesen(&x).map_err(|e| t!("eingebettete E-Rechnung: {e}", "embedded e-invoice: {e}"))?, Herkunft::Zugferd))),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Synthetische Beispiele für Tests (auch des Servers).
#[doc(hidden)]
pub mod beispiele {
    use lopdf::{Dictionary, Document, Object, Stream, dictionary};

    /// CII (ZUGFeRD 2 / Factur-X / XRechnung), erfunden
    pub const CII: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rsm:CrossIndustryInvoice xmlns:rsm="urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100"
  xmlns:ram="urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100"
  xmlns:udt="urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100">
  <rsm:ExchangedDocumentContext><ram:GuidelineSpecifiedDocumentContextParameter><ram:ID>urn:cen.eu:en16931:2017</ram:ID></ram:GuidelineSpecifiedDocumentContextParameter></rsm:ExchangedDocumentContext>
  <rsm:ExchangedDocument>
    <ram:ID>RE100002</ram:ID><ram:TypeCode>380</ram:TypeCode>
    <ram:IssueDateTime><udt:DateTimeString format="102">20260203</udt:DateTimeString></ram:IssueDateTime>
  </rsm:ExchangedDocument>
  <rsm:SupplyChainTradeTransaction>
    <ram:IncludedSupplyChainTradeLineItem><ram:SpecifiedTradeProduct><ram:Name>Cloud Office Basis</ram:Name></ram:SpecifiedTradeProduct></ram:IncludedSupplyChainTradeLineItem>
    <ram:ApplicableHeaderTradeAgreement>
      <ram:SellerTradeParty><ram:Name>Software AG</ram:Name></ram:SellerTradeParty>
      <ram:BuyerTradeParty><ram:Name>Beispiel GmbH</ram:Name></ram:BuyerTradeParty>
    </ram:ApplicableHeaderTradeAgreement>
    <ram:ApplicableHeaderTradeDelivery/>
    <ram:ApplicableHeaderTradeSettlement>
      <ram:InvoiceCurrencyCode>EUR</ram:InvoiceCurrencyCode>
      <ram:ApplicableTradeTax><ram:CalculatedAmount>1.90</ram:CalculatedAmount><ram:TypeCode>VAT</ram:TypeCode><ram:BasisAmount>10.00</ram:BasisAmount><ram:CategoryCode>S</ram:CategoryCode><ram:RateApplicablePercent>19.00</ram:RateApplicablePercent></ram:ApplicableTradeTax>
      <ram:SpecifiedTradeSettlementHeaderMonetarySummation>
        <ram:LineTotalAmount>10.00</ram:LineTotalAmount><ram:TaxBasisTotalAmount>10.00</ram:TaxBasisTotalAmount>
        <ram:TaxTotalAmount currencyID="EUR">1.90</ram:TaxTotalAmount>
        <ram:GrandTotalAmount>11.90</ram:GrandTotalAmount><ram:DuePayableAmount>11.90</ram:DuePayableAmount>
      </ram:SpecifiedTradeSettlementHeaderMonetarySummation>
    </ram:ApplicableHeaderTradeSettlement>
  </rsm:SupplyChainTradeTransaction>
</rsm:CrossIndustryInvoice>"#;

    /// UBL-Rechnung (XRechnung) mit zwei Steuersätzen, erfunden
    pub const UBL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ubl:Invoice xmlns:ubl="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"
  xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
  xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
  <cbc:ID>2026-0815</cbc:ID><cbc:IssueDate>2026-02-01</cbc:IssueDate><cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>
  <cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>
  <cac:AccountingSupplierParty><cac:Party>
    <cac:PartyName><cbc:Name>Fachbuch</cbc:Name></cac:PartyName>
    <cac:PartyLegalEntity><cbc:RegistrationName>Fachbuch &amp; Papier KG</cbc:RegistrationName></cac:PartyLegalEntity>
  </cac:Party></cac:AccountingSupplierParty>
  <cac:AccountingCustomerParty><cac:Party><cac:PartyLegalEntity><cbc:RegistrationName>Beispiel GmbH</cbc:RegistrationName></cac:PartyLegalEntity></cac:Party></cac:AccountingCustomerParty>
  <cac:TaxTotal><cbc:TaxAmount currencyID="EUR">2.60</cbc:TaxAmount>
    <cac:TaxSubtotal><cbc:TaxableAmount currencyID="EUR">10.00</cbc:TaxableAmount><cbc:TaxAmount currencyID="EUR">1.90</cbc:TaxAmount><cac:TaxCategory><cbc:ID>S</cbc:ID><cbc:Percent>19</cbc:Percent></cac:TaxCategory></cac:TaxSubtotal>
    <cac:TaxSubtotal><cbc:TaxableAmount currencyID="EUR">10.00</cbc:TaxableAmount><cbc:TaxAmount currencyID="EUR">0.70</cbc:TaxAmount><cac:TaxCategory><cbc:ID>S</cbc:ID><cbc:Percent>7</cbc:Percent></cac:TaxCategory></cac:TaxSubtotal>
  </cac:TaxTotal>
  <cac:LegalMonetaryTotal><cbc:TaxExclusiveAmount currencyID="EUR">20.00</cbc:TaxExclusiveAmount><cbc:TaxInclusiveAmount currencyID="EUR">22.60</cbc:TaxInclusiveAmount><cbc:PayableAmount currencyID="EUR">22.60</cbc:PayableAmount></cac:LegalMonetaryTotal>
</ubl:Invoice>"#;

    /// Minimales PDF mit einer Seite; mit `anhang` (Name, Inhalt) als eingebettete, komprimierte Datei.
    pub fn pdf(anhang: Option<(&str, &str)>) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let seiten = doc.new_object_id();
        let seite = doc.add_object(dictionary! { "Type" => "Page", "Parent" => seiten, "MediaBox" => vec![0.into(), 0.into(), 300.into(), 200.into()] });
        doc.objects.insert(
            seiten,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![seite.into()], "Count" => 1 }),
        );
        let mut katalog = dictionary! { "Type" => "Catalog", "Pages" => seiten };
        if let Some((name, inhalt)) = anhang {
            let mut strom = Stream::new(dictionary! { "Type" => "EmbeddedFile", "Subtype" => "text/xml" }, inhalt.as_bytes().to_vec());
            strom.compress().unwrap();
            let strom = doc.add_object(strom);
            let mut spez = Dictionary::new();
            spez.set("Type", "Filespec");
            spez.set("F", Object::string_literal(name));
            spez.set("UF", Object::string_literal(name));
            spez.set("EF", dictionary! { "F" => strom });
            let spez = doc.add_object(spez);
            katalog.set(
                "Names",
                dictionary! { "EmbeddedFiles" => dictionary! { "Names" => vec![Object::string_literal(name), spez.into()] } },
            );
        }
        let katalog = doc.add_object(katalog);
        doc.trailer.set("Root", katalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::beispiele::{CII, UBL, pdf};
    use super::*;

    fn dez(s: &str) -> Option<Decimal> {
        Some(s.parse().unwrap())
    }

    fn cii_erwartet() -> ERechnung {
        ERechnung {
            datum: NaiveDate::from_ymd_opt(2026, 2, 3),
            brutto: dez("11.90"),
            waehrung: Some("EUR".into()),
            lieferant: Some("Software AG".into()),
            nummer: Some("RE100002".into()),
            ust_satz: dez("19"),
            ust_betrag: dez("1.90"),
        }
    }

    #[test]
    fn cii_rechnung() {
        assert_eq!(xml_lesen(CII.as_bytes()).unwrap(), cii_erwartet());
        // BOM davor stört nicht
        assert!(xml_lesen(format!("\u{feff}{CII}").as_bytes()).is_ok());
    }

    #[test]
    fn cii_zugferd_1() {
        let alt = CII
            .replace("rsm:CrossIndustryInvoice", "rsm:CrossIndustryDocument")
            .replace("rsm:ExchangedDocument>", "rsm:HeaderExchangedDocument>")
            .replace("rsm:SupplyChainTradeTransaction", "rsm:SpecifiedSupplyChainTradeTransaction")
            .replace("ApplicableHeaderTrade", "ApplicableSupplyChainTrade")
            .replace("SettlementHeaderMonetary", "SettlementMonetary")
            .replace("RateApplicablePercent", "ApplicablePercent");
        assert_eq!(xml_lesen(alt.as_bytes()).unwrap(), cii_erwartet());
    }

    #[test]
    fn ubl_rechnung_mit_zwei_saetzen() {
        let r = xml_lesen(UBL.as_bytes()).unwrap();
        assert_eq!(r.lieferant.as_deref(), Some("Fachbuch & Papier KG"));
        assert_eq!(r.nummer.as_deref(), Some("2026-0815"));
        assert_eq!(r.datum, NaiveDate::from_ymd_opt(2026, 2, 1));
        assert_eq!((r.brutto, r.ust_betrag), (dez("22.60"), dez("2.60")));
        assert_eq!(r.ust_satz, None, "zwei Sätze: kein einzelner Satz");
    }

    #[test]
    fn gutschrift_ist_negativ() {
        let r = xml_lesen(UBL.replace("ubl:Invoice", "ubl:CreditNote").as_bytes()).unwrap();
        assert_eq!((r.brutto, r.ust_betrag), (dez("-22.60"), dez("-2.60")));
        let r = xml_lesen(CII.replace("<ram:TypeCode>380<", "<ram:TypeCode>381<").as_bytes()).unwrap();
        assert_eq!(r.brutto, dez("-11.90"));
    }

    #[test]
    fn steuer_in_rechnungswaehrung() {
        let x = CII.replace("EUR", "USD").replace(
            "<ram:TaxTotalAmount currencyID=\"USD\">",
            "<ram:TaxTotalAmount currencyID=\"EUR\">1.75</ram:TaxTotalAmount><ram:TaxTotalAmount currencyID=\"USD\">",
        );
        let r = xml_lesen(x.as_bytes()).unwrap();
        assert_eq!((r.waehrung.as_deref(), r.ust_betrag), (Some("USD"), dez("1.90")));
    }

    #[test]
    fn zugferd_pdf() {
        for name in ["factur-x.xml", "ZUGFeRD-invoice.xml", "xrechnung.xml"] {
            let (r, q) = lesen(&pdf(Some((name, CII))), "PDF").unwrap().unwrap();
            assert_eq!((r, q), (cii_erwartet(), Herkunft::Zugferd), "{name}");
        }
        assert_eq!(lesen(&pdf(None), "pdf").unwrap(), None);
        assert_eq!(lesen(&pdf(Some(("lieferschein.xml", CII))), "pdf").unwrap(), None, "fremder Anhang");
        assert!(lesen(&pdf(Some(("factur-x.xml", "<kaputt"))), "pdf").unwrap_err().contains("eingebettete"));
        assert_eq!(lesen(b"kein pdf", "pdf").unwrap(), None);
    }

    #[test]
    fn fehlerhaftes_xml() {
        assert!(xml_lesen(b"<a/>").unwrap_err().contains("keine E-Rechnung"));
        assert!(xml_lesen(CII.replace("GrandTotalAmount", "X").as_bytes()).unwrap_err().contains("unvollst"));
        assert!(xml_lesen(CII.replace(">11.90<", ">elf<").as_bytes()).unwrap_err().contains("ungültiger Betrag"));
        let dtd = "<!DOCTYPE a [<!ENTITY x \"y\">]><Invoice>&x;</Invoice>";
        assert!(xml_lesen(dtd.as_bytes()).is_err(), "DTDs sind nicht erlaubt");
    }

    #[test]
    fn in_begleitdatei_uebernehmen() {
        let mut b = Begleit { notiz: Some("bleibt".into()), lieferant: Some("alt".into()), ..Default::default() };
        cii_erwartet().uebernehmen(&mut b, Herkunft::Zugferd);
        assert_eq!((b.betrag, b.waehrung.as_str(), b.quelle), (dez("11.90"), "EUR", Herkunft::Zugferd));
        assert_eq!((b.lieferant.as_deref(), b.notiz.as_deref()), (Some("Software AG"), Some("bleibt")));
    }
}
