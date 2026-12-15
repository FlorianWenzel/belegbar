//! Minimaler MCP-Server (Model Context Protocol). Transportunabhängig: [`body`] bearbeitet
//! eine JSON-RPC-Nachricht oder einen Batch; genutzt von „Streamable HTTP“ (zustandslos,
//! `POST /mcp` mit einfacher `application/json`-Antwort) und von stdio (`belegbar mcp`, siehe
//! [`crate::stdio`]). Die Werkzeuge nutzen dieselben Funktionen wie die REST-API (`dienste`).

use crate::{belege, klaeren};
use crate::dienste::{self, DienstFehler, Filter};
use crate::Zustand;
use belegbar_import::Optionen;
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::path::PathBuf;

pub const PROTOKOLL_STANDARD: &str = "2025-06-18";
/// Unterstützte Protokollversionen
pub const PROTOKOLLE: [&str; 2] = ["2025-06-18", "2025-03-26"];
/// Ab dieser Version gibt es keine JSON-RPC-Batches mehr
const OHNE_BATCH: &str = "2025-06-18";

/// Anleitung für den MCP-Client, mit Firma und Konten aus `belegbar.toml`.
pub fn anleitung(z: &Zustand) -> String {
    let (firma, konten) = match dienste::konfig(&z.root) {
        Ok(k) => (format!("der Firma {}", k.firma.name), k.konten),
        Err(_) => ("einer Firma".to_string(), Default::default()),
    };
    let git = if dienste::git_aktiv(&z.root) && z.commit {
        "Das Datenverzeichnis ist ein git-Repository: jede Änderung (Import, UStVA, Belege, Klärungen, Auslagen) wird \
genau ein (ggf. signierter) git-Commit mit nur den betroffenen Dateien; das Ergebnis nennt ihn im Feld `commit`. \
Dateien mit nicht committeten Änderungen werden nicht überschrieben. git_status und verlauf zeigen den Stand, \
sync gleicht mit dem Remote ab (fetch, fast-forward, push bzw. rebase; Konflikte werden nicht automatisch gelöst)."
    } else if dienste::git_aktiv(&z.root) {
        "Das Datenverzeichnis ist ein git-Repository, Belegbar läuft aber mit --kein-commit: Änderungen werden \
nicht committet. git_status, verlauf und sync stehen trotzdem zur Verfügung."
    } else {
        "Das Datenverzeichnis ist nicht unter git-Versionskontrolle; Änderungen werden nur in Dateien geschrieben."
    };
    format!(
        "Belegbar: Buchhaltung {firma}. Das Journal liegt im Beancount-Format vor (nur EUR, Kontonummern als \
Metadatum `skr04`); die Buchungen stammen überwiegend aus Kontoauszügen (PDF, CAMT.053, MT940, CSV), die importiert, per Regeln \
aus belegbar.toml zugeordnet und gegen die Auszugssalden geprüft werden. Bankkonto: {bank}. Mit `!` \
markierte Buchungen und Buchungen auf {ungeklaert} sind noch ungeklärt (status: `offen`); buchung_klaeren hält fest, wofür sie waren – den \
Zweck und den Steuersatz nennt der Nutzer, nicht raten. Beträge sind Strings mit zwei \
Nachkommastellen; Vorzeichen nach Beancount (Soll positiv, Haben negativ). Rechnungen und Quittungen liegen im Eingang, bis sie einer Buchung zugeordnet sind \
(belege_offen). Lesen: status, buchungen, salden, ustva, import_vorschau, belege_offen, git_status, verlauf. Schreiben (nur nach \
Rückfrage beim Nutzer): ustva_buchen, importieren, beleg_hinzufuegen, beleg_zuordnen, buchung_klaeren, auslage_buchen, sync. {git}",
        bank = konten.bank,
        ungeklaert = konten.ungeklaert,
    )
}

fn antwort(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn rpc_fehler(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// Felder der Klärung für `buchung_klaeren` (mit `buchung`, `beleg`, `nur_pruefen`) und `beleg_zuordnen`
fn klaerung_felder(mit_buchung: bool) -> Value {
    let mut f = json!({
        "konto": { "type": "string", "description": "Konto aus `konten`, z. B. Expenses:Buerobedarf; auch eindeutige SKR04-Nummer oder Name" },
        "neues_konto": {
            "type": "object",
            "description": "statt konto: neues Aufwandskonto anlegen",
            "properties": {
                "name": { "type": "string", "description": "z. B. Bürobedarf" },
                "skr04": { "type": "string", "description": "nur, wenn der Nutzer die Nummer nennt" }
            },
            "required": ["name"],
            "additionalProperties": false
        },
        "ust_satz": { "type": "string", "enum": ["19", "7", "0"], "default": "0", "description": "enthaltene Umsatzsteuer laut Rechnung; 0 = keine" },
        "text": { "type": "string", "description": "kurze Beschreibung; fehlt sie, bleibt der Buchungstext" },
        "immer": { "type": "boolean", "default": false, "description": "bei diesem Empfänger künftig immer so" },
        "muster": { "type": "string", "description": "Anfang des Empfängernamens, an dem er erkannt wird; Standard: `empfaenger`" },
        "auch": { "type": "array", "items": { "type": "string" }, "description": "Schlüssel weiterer ungeklärter Buchungen aus `gleiche`" },
        "nachtrag_ok": { "type": "boolean", "default": false, "description": "Steuer in einem schon verbuchten UStVA-Quartal ändern (danach ustva_buchen für die Korrektur); Nutzer fragen" },
        "bestaetigen": { "type": "boolean", "default": false },
        "zuruecksetzen": { "type": "boolean", "default": false }
    });
    if mit_buchung {
        f["buchung"] = json!({ "type": "string", "description": "Schlüssel der Buchung (status: offen[].buchung, buchungen: schluessel)" });
        f["beleg"] = json!({ "type": "string", "description": "Beleg im Eingang, der im selben Schritt zugeordnet wird" });
        f["nur_pruefen"] = json!({ "type": "boolean", "default": false, "description": "nichts schreiben, nur das Ergebnis zeigen" });
    }
    f
}

fn werkzeuge() -> Value {
    let jahr_quartal = json!({
        "type": "object",
        "properties": {
            "jahr": { "type": "integer", "description": "Kalenderjahr, z. B. 2026" },
            "quartal": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Quartal 1–4" }
        },
        "required": ["jahr", "quartal"],
        "additionalProperties": false
    });
    json!([
        {
            "name": "status",
            "title": "Prüfergebnis",
            "description": "Prüft das Journal (Soll = Haben, eröffnete Konten, Salden laut Kontoauszug, vorhandene Belege) \
und liefert Anzahl Buchungen und Saldenprüfungen, alle Fehler mit Datei und Zeile sowie die ungeklärten \
Buchungen (`offen`: Flag `!` oder Sammelkonto; mit Schlüssel `buchung` für buchung_klaeren). Enthält auch Firma und Kontenrollen aus belegbar.toml, die Anzahl der Buchungen ohne Beleg (`ohne_beleg`) und offenen \
Belege (`belege_offen`) sowie die nächsten Fristen (`fristen`). Nur lesend.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "buchungen",
            "title": "Buchungen",
            "description": "Listet Buchungen nach Datum sortiert, mit Flag (ok/pruefen), Payee, Text, Metadaten, \
Postings (Konto, Betrag), Beleg-URL und Fundstelle im Journal. Optional gefiltert nach Jahr, Monat und \
Suchbegriff. Nur lesend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "jahr": { "type": "integer", "description": "nur Buchungen dieses Jahres, z. B. 2026" },
                    "monat": { "type": "integer", "minimum": 1, "maximum": 12, "description": "nur Buchungen dieses Monats (1–12)" },
                    "suche": { "type": "string", "description": "Suchbegriff, ohne Groß-/Kleinschreibung, in Payee, Text und Metadaten" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "salden",
            "title": "Kontensalden",
            "description": "Salden aller Konten mit Bewegung zu Beginn eines Tages (also ohne Buchungen dieses Tages), \
mit SKR04-Nummer, Kontoname und Summe (muss 0 sein). Für den Stand zum 31.12.2026 das Datum 2027-01-01 \
angeben. Standard: morgen, d. h. Stand nach allen heutigen Buchungen. Nur lesend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "datum": { "type": "string", "format": "date", "description": "Datum JJJJ-MM-TT" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "ustva",
            "title": "Umsatzsteuer-Voranmeldung",
            "description": "Berechnet die Zahlen der vierteljährlichen Umsatzsteuer-Voranmeldung: Kz 81/86 \
(Bemessungsgrundlage der Umsätze zu 19 %/7 % aus Erlöskonten mit Metadatum `ust`, dazu die gebuchte Steuer \
ust81/ust86), Kz 66 (Vorsteuer des Quartals) und Kz 83 (verbleibende Vorauszahlung = Umsatzsteuer − Vorsteuer, \
negativ = Erstattung), ob die Abschlussbuchung schon im Journal steht (`gebucht`) und ob danach noch Buchungen \
des Quartals hinzukamen (`nachtrag` ≠ 0). Fehler statt falscher Zahlen, wenn Erlös- oder Steuerkonten nicht \
eingerichtet sind. Nur lesend.",
            "inputSchema": jahr_quartal.clone(),
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "ustva_buchen",
            "title": "UStVA verbuchen",
            "description": "SCHREIBT INS JOURNAL: hängt an journal/<jahr>/ustva.beancount die Abschlussbuchung des \
Quartals an (alle Umsatzsteuer- und Vorsteuerkonten → Forderung bzw. Verbindlichkeit gegenüber dem Finanzamt) \
bzw. – wenn nach dem Abschluss noch Buchungen des Quartals hinzukamen (`nachtrag`) – eine Korrekturbuchung, und \
committet sie bei aktivem git (Ergebnis: Feld `commit` mit hash und nachricht, ggf. `push_fehler`). Nur möglich, \
wenn das Journal fehlerfrei ist und etwas zu verbuchen ist. Vorher mit `ustva` prüfen und den Nutzer fragen.",
            "inputSchema": jahr_quartal,
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "importieren",
            "title": "Kontoauszüge importieren",
            "description": "SCHREIBT INS DATENVERZEICHNIS: liest Kontoauszüge ein – FYRST als PDF, andere Banken als CAMT.053 (XML oder \
ZIP), MT940 oder CSV (diese drei experimentell); das Format wird am Inhalt erkannt. Prüft sie gegen alten und neuen \
Saldo, ordnet die Umsätze per Regeln aus belegbar.toml zu, legt die Datei unter belege/bank/<jahr>/ ab und schreibt journal/<jahr>/<jahr>-<monat>.beancount (ein weiterer \
Auszug desselben Monats: <jahr>-<monat>-b.beancount; überschneidende PDF-Zeiträume sind ein Fehler, bei den anderen Formaten werden schon gebuchte \
Umsätze ausgelassen, siehe `doppelt`). Eine schon \
importierte Datei wird nur mit force=true ersetzt (dabei gehen Änderungen von Hand in \
dieser Datei verloren; Klärungen und Belege bleiben). Erst wenn alle Dateien gültig sind, wird geschrieben; bei aktivem git entsteht genau ein \
Commit mit den geschriebenen Dateien. CSV: vorher import_vorschau aufrufen; unbekannte Formate brauchen `zuordnung`, Dateien ohne Kontostand \
`schlusssaldo` (vom Nutzer, nicht raten) oder `ohne_saldo`. Ergebnis: `importiert` (je Monatsdatei), `commit` (hash, nachricht oder null), \
ggf. `push_fehler`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pfade": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "absolute Pfade der Dateien auf diesem Rechner"
                    },
                    "force": { "type": "boolean", "default": false, "description": "schon importierte Datei ersetzen" },
                    "zuordnung": { "type": "object", "description": "nur CSV, nur eine Datei: `csv.format` aus import_vorschau, vom Nutzer bestätigt; wird in belegbar.toml gespeichert" },
                    "schlusssaldo": { "type": "string", "description": "Kontostand nach dem letzten Umsatz, wenn die Datei keinen nennt, z. B. \"1234.56\"" },
                    "ohne_saldo": { "type": "boolean", "default": false, "description": "ohne Kontostand importieren: keine Saldenprüfung; nur nach Rückfrage" },
                    "auszug_pdf": { "type": "string", "description": "absoluter Pfad des PDF-Auszugs, der dazugelegt wird" }
                },
                "required": ["pfade"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true }
        },
        {
            "name": "import_vorschau",
            "title": "Import ansehen",
            "description": "Zeigt, was `importieren` mit einer CAMT.053-, MT940- oder CSV-Datei täte: Format, Zeitraum, Summen, Salden, die ersten \
Umsätze, wie viele schon gebucht sind (`doppelt`) und was noch fehlt (`fehler`, `saldo_fehlt`). Bei einer unbekannten CSV enthält `csv.format` eine \
geratene Zuordnung der Spalten (`csv.spalten`, Beispielzeilen in `csv.beispiel`): dem Nutzer zeigen und bestätigen lassen. Nur lesend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pfad": { "type": "string", "description": "absoluter Pfad der Datei auf diesem Rechner" },
                    "zuordnung": { "type": "object", "description": "geänderte Zuordnung, Felder wie `csv.format`" },
                    "schlusssaldo": { "type": "string" }
                },
                "required": ["pfad"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "belege_offen",
            "title": "Offene Belege",
            "description": "Belege ohne Buchung (`eingang`, je mit Zuordnungsvorschlägen: Buchung, punkte 0–100, gruende) und \
Aufwandsbuchungen ohne Beleg (`ohne_beleg`, mit Schlüssel `buchung`). Buchungen aus Regeln mit beleg_noetig = false \
fehlen dort. Dazu ignorierte Belege und `verwaist`: Verknüpfungen, deren Buchung nicht gefunden wird. Nur lesend.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "beleg_hinzufuegen",
            "title": "Beleg ablegen",
            "description": "SCHREIBT INS DATENVERZEICHNIS: legt eine Rechnung oder Quittung (PDF, JPG, PNG oder XRechnung-XML) \
in belege/eingang/<jahr>/ ab, mit einer Begleitdatei (.toml). E-Rechnungen (ZUGFeRD/Factur-X, XRechnung) füllen die Daten \
selbst; sonst bitte angeben, was auf dem Beleg steht. Derselbe Inhalt (SHA-256) wird nicht zweimal abgelegt (`doppelt`). \
Ein git-Commit. Danach mit belege_offen die Vorschläge ansehen.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pfad": { "type": "string", "description": "absoluter Pfad der Datei auf diesem Rechner" },
                    "datum": { "type": "string", "format": "date", "description": "Belegdatum JJJJ-MM-TT" },
                    "betrag": { "type": "string", "description": "Bruttobetrag, z. B. \"29.75\"" },
                    "lieferant": { "type": "string" },
                    "rechnungsnummer": { "type": "string" },
                    "ust_satz": { "type": "string", "description": "Umsatzsteuersatz in Prozent, z. B. \"19\"" },
                    "ust_betrag": { "type": "string" },
                    "waehrung": { "type": "string", "default": "EUR" },
                    "notiz": { "type": "string" }
                },
                "required": ["pfad"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "beleg_zuordnen",
            "title": "Beleg zuordnen",
            "description": "SCHREIBT INS DATENVERZEICHNIS: ordnet einen Beleg aus dem Eingang einer Buchung zu (Schlüssel aus \
belege_offen), verschiebt ihn nach belege/rechnungen/<jahr>/ und schreibt die Verknüpfung nach journal/<jahr>/belege.beancount \
(übersteht einen erneuten Import). Ist die Buchung ungeklärt (`ungeklaert`), am besten im selben Schritt mit `klaerung` angeben, wofür \
sie war (wie bei buchung_klaeren). Ein git-Commit. Weichen die Beträge ab, steht das in `hinweis`. Vorher den Nutzer fragen.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "datei": { "type": "string", "description": "Beleg im Eingang, z. B. belege/eingang/2026/2026-03-02_haufe-1a2b3c.pdf" },
                    "buchung": { "type": "string", "description": "Schlüssel der Buchung, z. B. 2026-03-05/-29.75/9f86d081" },
                    "klaerung": {
                        "type": "object",
                        "description": "Antwort auf „Wofür war das?\", Felder wie bei buchung_klaeren",
                        "properties": klaerung_felder(false),
                        "additionalProperties": false
                    }
                },
                "required": ["datei", "buchung"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "buchung_klaeren",
            "title": "Buchung klären",
            "description": "SCHREIBT INS JOURNAL: beantwortet für eine ungeklärte Buchung „Wofür war das?\" (oder ändert eine schon \
geklärte). Ablauf: 1. nur mit `buchung` aufrufen – das schreibt nichts und liefert `konten`, `vorschlaege`, den vorbelegten \
`ust_satz` (mit `ust_quelle`; null = unbekannt, nicht raten) und `gleiche` ungeklärte Buchungen. 2. den Nutzer fragen, wofür die \
Zahlung war und welche Umsatzsteuer auf der Rechnung steht. 3. mit `nur_pruefen: true` die Aufteilung, `hinweise` und \
`nachtrag` ansehen, 4. schreiben. Genau eines angeben: `konto`, `neues_konto`, `bestaetigen` (Konto stimmt schon, nur das Flag `!` \
entfernen) oder `zuruecksetzen` (wieder ungeklärt). `immer` merkt die Zuordnung für den Empfänger (in belegbar.toml), nur auf \
ausdrücklichen Wunsch. Mit `beleg` wird ein Beleg aus dem Eingang im selben Commit zugeordnet. Die Entscheidung übersteht einen \
erneuten Import. SKR04-Nummern nie selbst ausdenken. Ein git-Commit.",
            "inputSchema": {
                "type": "object",
                "properties": klaerung_felder(true),
                "required": ["buchung"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "auslage_buchen",
            "title": "Private Auslage buchen",
            "description": "SCHREIBT INS JOURNAL: bucht eine Ausgabe, die ein Gesellschafter privat für die Firma bezahlt hat – \
Aufwand (bei ust_satz 19 oder 7 mit Vorsteuer) gegen das Verrechnungskonto (konten.gesellschafter_verrechnung) – nach \
journal/<jahr>/auslagen.beancount und legt den Beleg nach belege/rechnungen/<jahr>/. Beleg entweder als `pfad` oder als \
`eingang` (schon abgelegter Beleg). Ein git-Commit. Vorher den Nutzer fragen.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pfad": { "type": "string", "description": "absoluter Pfad des Belegs auf diesem Rechner" },
                    "eingang": { "type": "string", "description": "statt pfad: Beleg im Eingang (belege/eingang/…)" },
                    "datum": { "type": "string", "format": "date", "description": "Belegdatum JJJJ-MM-TT" },
                    "betrag": { "type": "string", "description": "Bruttobetrag, z. B. \"29.75\"" },
                    "lieferant": { "type": "string" },
                    "rechnungsnummer": { "type": "string" },
                    "ust_satz": { "type": "string", "description": "Umsatzsteuersatz in Prozent, z. B. \"19\"" },
                    "text": { "type": "string", "description": "Buchungstext" },
                    "konto": { "type": "string", "description": "Aufwandskonto, z. B. Expenses:Buerobedarf" }
                },
                "required": ["datum", "betrag", "lieferant", "text", "konto"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "git_status",
            "title": "git-Status",
            "description": "Stand der Versionierung des Datenverzeichnisses: Branch, Remote-URL (ohne Zugangsdaten), \
ahead/behind gegenüber dem Remote (Stand des letzten fetch, siehe letzter_fetch – es wird nicht gefetcht), \
Dateien mit nicht committeten Änderungen und letzter Commit (mit Signaturstatus). `{aktiv: false, grund}`, wenn \
das Datenverzeichnis nicht unter git steht. Nur lesend.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "verlauf",
            "title": "Änderungsverlauf",
            "description": "Die letzten n git-Commits des Datenverzeichnisses: Hash, Datum, Autor, Betreff, \
Signaturstatus (`%G?`: G gültig, N unsigniert, …) und geänderte Dateien. Nur lesend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "n": { "type": "integer", "minimum": 1, "maximum": 500, "default": 20, "description": "Anzahl Commits" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "sync",
            "title": "Mit Remote synchronisieren",
            "description": "SCHREIBT INS REPOSITORY UND PUSHT: git fetch; ist nur das Remote weiter → fast-forward; ist nur \
lokal weiter → push; beide → rebase der lokalen Commits auf den Remote-Stand und push. Bei Konflikten wird der \
Rebase abgebrochen und die Dateien werden gemeldet (nie automatisch gelöst). Nach übernommenen Commits wird das \
Journal geprüft (`pruefung`). Nur nach Rückfrage beim Nutzer.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true }
        }
    ])
}

fn ok_ergebnis<T: serde::Serialize>(wert: &T) -> Value {
    let text = serde_json::to_string_pretty(wert).unwrap_or_else(|e| format!("Serialisierung fehlgeschlagen: {e}"));
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

fn werkzeug_fehler(meldung: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": meldung }], "isError": true })
}

/// Argument lesen: fehlt → `None`, falscher Typ → Fehlermeldung.
fn arg<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<Option<T>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| format!("Argument `{name}` ungültig: {e}")),
    }
}

fn pflicht<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    arg(args, name)?.ok_or_else(|| format!("Argument `{name}` fehlt"))
}

/// Nimmt ein String-Argument heraus (der Rest wird als Ganzes gelesen).
fn entnehmen(args: &mut Value, name: &str) -> Result<Option<String>, String> {
    let wert = arg(args, name)?;
    if let Some(o) = args.as_object_mut() {
        o.remove(name);
    }
    Ok(wert)
}

/// Vorhandene Datei mit absolutem Pfad
fn pfad_pruefen(p: &str) -> Result<PathBuf, String> {
    let pfad = PathBuf::from(p);
    if !pfad.is_absolute() {
        return Err(format!("Pfad muss absolut sein: {p}"));
    }
    if !pfad.is_file() {
        return Err(format!("Datei nicht gefunden: {p}"));
    }
    Ok(pfad)
}

fn import_optionen(args: &Value) -> Result<Optionen, String> {
    let saldo: Option<String> = arg(args, "schlusssaldo")?;
    Ok(Optionen {
        force: arg(args, "force")?.unwrap_or(false),
        csv: arg(args, "zuordnung")?,
        schlusssaldo: saldo.map(|s| belegbar_import::csv::eingabe(&s)).transpose().map_err(|e| e.to_string())?,
        ohne_saldo: arg(args, "ohne_saldo")?.unwrap_or(false),
        auszug_pdf: None,
    })
}

/// Belegdatei von der Platte; nur absolute Pfade, und nichts Übergroßes in den Speicher laden.
fn datei_lesen(p: &str) -> Result<belege::Datei, String> {
    let pfad = PathBuf::from(p);
    if !pfad.is_absolute() {
        return Err(format!("Pfad muss absolut sein: {p}"));
    }
    let m = std::fs::metadata(&pfad).ok().filter(|m| m.is_file()).ok_or_else(|| format!("Datei nicht gefunden: {p}"))?;
    if m.len() > belege::MAX_BYTES as u64 {
        return Err(format!("{p}: größer als {} MB", belege::MAX_BYTES / 1024 / 1024));
    }
    let name = pfad.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(belege::Datei { name, daten: std::fs::read(&pfad).map_err(|e| format!("{p}: {e}"))?, text: None })
}

fn werkzeug_aufrufen(z: &Zustand, name: &str, args: &Value) -> Result<Value, String> {
    let root = &z.root;
    let dienst = |r: Result<Value, DienstFehler>| r.map_err(|e| e.meldung.to_string());
    match name {
        "status" => dienst(dienste::status(root).map(|s| ok_ergebnis(&s))),
        "buchungen" => {
            let monat: Option<u32> = arg(args, "monat")?;
            if monat.is_some_and(|m| !(1..=12).contains(&m)) {
                return Err("Monat muss 1–12 sein".into());
            }
            let f = Filter { jahr: arg(args, "jahr")?, monat, suche: arg(args, "suche")? };
            Ok(ok_ergebnis(&dienste::buchungen(root, &f)))
        }
        "salden" => {
            let datum: Option<String> = arg(args, "datum")?;
            let datum = datum
                .map(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| format!("Datum ungültig: {d} (JJJJ-MM-TT)")))
                .transpose()?;
            Ok(ok_ergebnis(&dienste::salden(root, datum)))
        }
        "ustva" => dienst(dienste::ustva(root, pflicht(args, "jahr")?, pflicht(args, "quartal")?).map(|u| ok_ergebnis(&u))),
        "ustva_buchen" => {
            let (jahr, quartal) = (pflicht(args, "jahr")?, pflicht(args, "quartal")?);
            let _sperre = z.sperre();
            dienst(dienste::ustva_buchen(root, jahr, quartal, z.commit).map(|u| ok_ergebnis(&u)))
        }
        "importieren" => {
            let pfade: Vec<String> = pflicht(args, "pfade")?;
            let mut o = import_optionen(args)?;
            o.auszug_pdf = arg::<String>(args, "auszug_pdf")?.map(|p| datei_lesen(&p)).transpose()?.map(|d| d.daten);
            let pdfs = pfade.into_iter().map(|p| Ok((pfad_pruefen(&p)?, p))).collect::<Result<Vec<_>, String>>()?;
            let _sperre = z.sperre();
            dienst(dienste::importieren_mit(root, &pdfs, &o, z.commit).map(|i| ok_ergebnis(&i)))
        }
        "import_vorschau" => {
            let p: String = pflicht(args, "pfad")?;
            let pfad = pfad_pruefen(&p)?;
            dienst(dienste::import_vorschau(root, (&pfad, &p), &Default::default(), &import_optionen(args)?).map(|v| ok_ergebnis(&v)))
        }
        "belege_offen" => dienst(belege::uebersicht(root).map(|u| ok_ergebnis(&u))),
        "beleg_hinzufuegen" => {
            let mut args = args.clone();
            let datei = datei_lesen(&entnehmen(&mut args, "pfad")?.ok_or("Argument `pfad` fehlt")?)?;
            let angaben = serde_json::from_value(args).map_err(|e| format!("ungültige Angaben: {e}"))?;
            let _sperre = z.sperre();
            dienst(belege::hinzufuegen(root, &[datei], angaben, None, z.commit).map(|h| ok_ergebnis(&h)))
        }
        "beleg_zuordnen" => {
            let (datei, buchung): (String, String) = (pflicht(args, "datei")?, pflicht(args, "buchung")?);
            let klaerung: Option<klaeren::Angaben> = arg(args, "klaerung")?;
            let _sperre = z.sperre();
            dienst(belege::zuordnen_und_klaeren(root, &datei, &buchung, klaerung.as_ref(), z.commit).map(|r| ok_ergebnis(&r)))
        }
        "buchung_klaeren" => {
            let a = klaeren::Anfrage::aus_json(args.clone()).map_err(|e| e.to_string())?;
            if a.nur_auskunft() {
                return dienst(klaeren::auskunft(root, &a.buchung, a.beleg.as_deref()).map(|r| ok_ergebnis(&r)));
            }
            let _sperre = z.sperre();
            dienst(a.ausfuehren(root, z.commit).map(|r| ok_ergebnis(&r)))
        }
        "auslage_buchen" => {
            let mut args = args.clone();
            let beleg = match (entnehmen(&mut args, "pfad")?, entnehmen(&mut args, "eingang")?) {
                (Some(p), None) => belege::AuslageBeleg::Neu(datei_lesen(&p)?),
                (None, Some(e)) => belege::AuslageBeleg::Eingang(e),
                _ => return Err("genau eines angeben: `pfad` oder `eingang`".into()),
            };
            let auslage = serde_json::from_value(args).map_err(|e| format!("ungültige Angaben: {e}"))?;
            let _sperre = z.sperre();
            dienst(belege::auslage_buchen(root, auslage, beleg, z.commit).map(|r| ok_ergebnis(&r)))
        }
        "git_status" => dienst(dienste::git_status(root).map(|s| ok_ergebnis(&s))),
        "verlauf" => {
            let n: usize = arg(args, "n")?.unwrap_or(20);
            if !(1..=500).contains(&n) {
                return Err("n muss 1–500 sein".into());
            }
            dienst(dienste::verlauf(root, n).map(|v| ok_ergebnis(&v)))
        }
        "sync" => {
            let _sperre = z.sperre();
            dienst(dienste::sync(root).map(|s| ok_ergebnis(&s)))
        }
        _ => unreachable!(),
    }
}

/// Bearbeitet eine einzelne JSON-RPC-Nachricht. `None` = Benachrichtigung oder Antwort
/// des Clients, also keine Antwort (HTTP 202). Verlangt `"jsonrpc": "2.0"` und eine `id` vom Typ
/// String oder Zahl (sonst -32600 Invalid Request).
pub fn nachricht(z: &Zustand, msg: &Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(rpc_fehler(&Value::Null, -32600, "Invalid Request: Objekt erwartet"));
    };
    let id = obj.get("id").cloned();
    if let Some(i) = &id
        && !(i.is_string() || i.is_number())
    {
        return Some(rpc_fehler(&Value::Null, -32600, "Invalid Request: `id` muss String oder Zahl sein"));
    }
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_fehler(&id.unwrap_or(Value::Null), -32600, "Invalid Request: `\"jsonrpc\": \"2.0\"` fehlt"));
    }
    let Some(methode) = obj.get("method").and_then(Value::as_str) else {
        // Antwort des Clients auf eine (nie gestellte) Server-Anfrage
        if id.is_some() && (obj.contains_key("result") || obj.contains_key("error")) {
            return None;
        }
        return Some(rpc_fehler(&id.unwrap_or(Value::Null), -32600, "Invalid Request: `method` fehlt"));
    };
    let Some(id) = id else {
        // Benachrichtigung (notifications/initialized, notifications/cancelled, …)
        return None;
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    Some(match methode {
        "initialize" => {
            let gewuenscht = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = if PROTOKOLLE.contains(&gewuenscht) { gewuenscht } else { PROTOKOLL_STANDARD };
            antwort(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "belegbar", "title": "Belegbar", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": anleitung(z)
                }),
            )
        }
        "ping" => antwort(&id, json!({})),
        "tools/list" => antwort(&id, json!({ "tools": werkzeuge() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let bekannt = werkzeuge().as_array().unwrap().iter().any(|w| w["name"] == name);
            if !bekannt {
                return Some(rpc_fehler(&id, -32602, format!("Unbekanntes Werkzeug: {name}")));
            }
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(rpc_fehler(&id, -32602, "`arguments` muss ein Objekt sein"));
            }
            let ergebnis = werkzeug_aufrufen(z, name, &args).unwrap_or_else(|m| werkzeug_fehler(&m));
            antwort(&id, ergebnis)
        }
        _ => rpc_fehler(&id, -32601, format!("Method not found: {methode}")),
    })
}

/// Batches sind nur bis Protokollversion 2025-03-26 erlaubt (und nie mit `initialize`).
/// `protokoll` = ausgehandelte Version (HTTP: Header `MCP-Protocol-Version`; fehlt er, gilt laut
/// Spezifikation 2025-03-26). Fehler als JSON-RPC-Fehlerobjekt.
pub fn batch_pruefen(body: &Value, protokoll: Option<&str>) -> Result<(), Value> {
    let Value::Array(msgs) = body else { return Ok(()) };
    if protokoll == Some(OHNE_BATCH) {
        return Err(rpc_fehler(
            &Value::Null,
            -32600,
            format!("Invalid Request: JSON-RPC-Batches gibt es in Protokollversion {OHNE_BATCH} nicht"),
        ));
    }
    if msgs.is_empty() {
        return Err(rpc_fehler(&Value::Null, -32600, "Invalid Request: leerer Batch"));
    }
    if msgs.iter().any(|m| m.get("method").and_then(Value::as_str) == Some("initialize")) {
        return Err(rpc_fehler(&Value::Null, -32600, "Invalid Request: `initialize` darf nicht in einem Batch stehen"));
    }
    Ok(())
}

/// Bearbeitet den Body eines `POST /mcp` bzw. eine stdio-Zeile: einzelne Nachricht oder Batch
/// (nur 2025-03-26, siehe [`batch_pruefen`]).
pub fn body(z: &Zustand, body: &Value, protokoll: Option<&str>) -> Option<Value> {
    if let Err(f) = batch_pruefen(body, protokoll) {
        return Some(f);
    }
    match body {
        Value::Array(msgs) => {
            let antworten: Vec<Value> = msgs.iter().filter_map(|m| nachricht(z, m)).collect();
            (!antworten.is_empty()).then(|| Value::Array(antworten))
        }
        m => nachricht(z, m),
    }
}
