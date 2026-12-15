//! Dieselben erfundenen Umsätze als CAMT.053, MT940 und CSV, wie Banken sie nach den Formatbeschreibungen ausgeben.

use chrono::NaiveDate;

pub const IBAN: &str = "DE39999999990012345678";

/// Umsatz: Tag, Cent, Name, Zweck, Ende-zu-Ende-Referenz
pub type U<'a> = (NaiveDate, i64, &'a str, &'a str, &'a str);

pub fn d(m: u32, t: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, t).unwrap()
}

/// März und April 2026, anschließend an die Testdaten (Saldo 968,20 €): zwei gleiche Umsätze an einem Tag, Umlaute, langer Zweck
pub fn umsaetze() -> Vec<U<'static>> {
    vec![
        (d(3, 2), -1190, "Software AG", "RE100003 Cloud Office Basis", "SW-2026-03"),
        (d(3, 10), -300, "Muster Handel KG", "Bestellung 4713", ""),
        (d(3, 10), -300, "Muster Handel KG", "Bestellung 4713", ""),
        (d(3, 31), -500, "", "Saldo der Abschlussposten", ""),
        (d(4, 1), 119000, "Müller & Söhne GmbH", "Rechnung 2026-17 vom 15.03.2026 Beratung für das Projekt Größenwahn", "RG-17"),
        (d(4, 15), 300, "Muster Handel KG", "Erstattung Bestellung 4713", ""),
    ]
}

/// Saldo vor dem ersten Umsatz
pub const ANFANG: i64 = 96820;

pub fn summe(u: &[U]) -> i64 {
    u.iter().map(|u| u.1).sum()
}

fn punkt(c: i64) -> String {
    format!("{}.{:02}", c.abs() / 100, c.abs() % 100)
}

fn komma(c: i64) -> String {
    format!("{}{}", if c < 0 { "-" } else { "" }, punkt(c).replace('.', ","))
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;")
}

/// `version` 2 oder 8; je Umsatz ein `Ntry`
pub fn camt(u: &[U], anfang: i64, von: NaiveDate, bis: NaiveDate, version: u32) -> Vec<u8> {
    let art = |c: i64| if c < 0 { "DBIT" } else { "CRDT" };
    let saldo = |code: &str, c: i64, tag: NaiveDate| {
        format!("<Bal><Tp><CdOrPrtry><Cd>{code}</Cd></CdOrPrtry></Tp><Amt Ccy=\"EUR\">{}</Amt><CdtDbtInd>{}</CdtDbtInd><Dt><Dt>{tag}</Dt></Dt></Bal>\n", punkt(c), art(c))
    };
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.{version:02}\"><BkToCstmrStmt><GrpHdr><MsgId>M1</MsgId><CreDtTm>{bis}T21:00:00</CreDtTm></GrpHdr>\n\
<Stmt><Id>S1</Id><ElctrncSeqNb>1</ElctrncSeqNb><CreDtTm>{bis}T21:00:00</CreDtTm><FrToDt><FrDtTm>{von}T00:00:00</FrDtTm><ToDtTm>{bis}T23:59:59</ToDtTm></FrToDt><Acct><Id><IBAN>{IBAN}</IBAN></Id><Ccy>EUR</Ccy><Ownr><Nm>Beispiel GmbH</Nm></Ownr></Acct>\n"
    );
    s += &saldo("OPBD", anfang, von);
    s += &saldo("CLBD", anfang + summe(u), bis);
    for (tag, c, name, zweck, e2e) in u {
        let (rolle, eigen) = if *c < 0 { ("Cdtr", "Dbtr") } else { ("Dbtr", "Cdtr") };
        let partei = |r: &str, n: &str| match (n, version >= 8) {
            ("", _) => String::new(),
            (n, true) => format!("<{r}><Pty><Nm>{}</Nm></Pty></{r}>", xml(n)),
            (n, false) => format!("<{r}><Nm>{}</Nm></{r}>", xml(n)),
        };
        let status = if version >= 8 { "<Sts><Cd>BOOK</Cd></Sts>" } else { "<Sts>BOOK</Sts>" };
        let e2e = if e2e.is_empty() { "NOTPROVIDED" } else { e2e };
        s += &format!(
            "<Ntry><Amt Ccy=\"EUR\">{}</Amt><CdtDbtInd>{}</CdtDbtInd>{status}<BookgDt><Dt>{tag}</Dt></BookgDt><ValDt><Dt>{tag}</Dt></ValDt><NtryDtls><TxDtls><Refs><EndToEndId>{e2e}</EndToEndId></Refs><RltdPties>{}{}</RltdPties><RmtInf><Ustrd>{}</Ustrd></RmtInf></TxDtls></NtryDtls></Ntry>\n",
            punkt(*c),
            art(*c),
            partei(rolle, name),
            partei(eigen, "Beispiel GmbH"),
            xml(zweck)
        );
    }
    s += "</Stmt></BkToCstmrStmt></Document>\n";
    s.into_bytes()
}

/// In Windows-1252, strukturiertes `:86:` mit Feldern zu 27 Zeichen; `von` ist der Tag des Anfangssaldos
pub fn mt940(u: &[U], anfang: i64, von: NaiveDate, bis: NaiveDate) -> Vec<u8> {
    let saldo = |c: i64, tag: NaiveDate| format!("{}{}EUR{}", if c < 0 { "D" } else { "C" }, tag.format("%y%m%d"), komma(c.abs()));
    let mut s = format!(":20:STARTUMS\r\n:25:99999999/0012345678\r\n:28C:00003/001\r\n:60F:{}\r\n", saldo(anfang, von));
    for (tag, c, name, zweck, e2e) in u {
        let teile = |t: &str| t.chars().collect::<Vec<_>>().chunks(27).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>();
        let mut felder = vec!["?00SEPA".to_string()];
        let mut n = 20;
        let mut zeilen = if e2e.is_empty() { vec![] } else { teile(&format!("EREF+{e2e}")) };
        zeilen.extend(teile(&format!("SVWZ+{zweck}")));
        for t in zeilen {
            felder.push(format!("?{n}{t}"));
            n += 1;
        }
        felder.extend(teile(name).into_iter().zip(32..).map(|(t, n)| format!("?{n}{t}")));
        let feld86: String = format!("{}{}", if *c < 0 { "116" } else { "166" }, felder.concat());
        let umbrochen = feld86.chars().collect::<Vec<_>>().chunks(61).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("\r\n");
        s += &format!(":61:{}{}{}R{}NTRFNONREF\r\n:86:{umbrochen}\r\n", tag.format("%y%m%d"), tag.format("%m%d"), if *c < 0 { "D" } else { "C" }, komma(c.abs()));
    }
    s += &format!(":62F:{}\r\n-\r\n", saldo(anfang + summe(u), bis));
    s.chars().map(|c| c as u8).collect()
}

/// Neueste zuerst, mit Vorspann; `saldo` schaltet die Saldospalte
pub fn csv(u: &[U], anfang: i64, saldo: bool) -> Vec<u8> {
    let mut s = format!("Umsätze Girokonto;;\nIBAN;{IBAN};\n\nBuchungstag;Wertstellung;Name Zahlungsbeteiligter;Verwendungszweck;Betrag;Waehrung;End-to-End-ID{}\n", if saldo { ";Saldo nach Buchung" } else { "" });
    let mut stand = anfang;
    let mut zeilen = Vec::new();
    for (tag, c, name, zweck, e2e) in u {
        stand += c;
        let t = tag.format("%d.%m.%Y");
        let mut z = format!("{t};{t};{name};\"{zweck}\";{};EUR;{e2e}", komma(*c));
        if saldo {
            z += &format!(";{}", komma(stand));
        }
        zeilen.push(z);
    }
    zeilen.reverse();
    s += &zeilen.join("\n");
    s += "\n";
    s.into_bytes()
}
