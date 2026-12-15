//! Minimaler MCP-Server (Model Context Protocol). Transportunabhängig: [`body`] bearbeitet
//! eine JSON-RPC-Nachricht oder einen Batch; genutzt von „Streamable HTTP“ (zustandslos,
//! `POST /mcp` mit einfacher `application/json`-Antwort) und von stdio (`belegbar mcp`, siehe
//! [`crate::stdio`]). Die Werkzeuge nutzen dieselben Funktionen wie die REST-API (`dienste`).

use crate::dienste::{self, DienstFehler, Filter};
use crate::Zustand;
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
        "Das Datenverzeichnis ist ein git-Repository: jede Änderung durch ustva_buchen oder importieren wird \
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
Metadatum `skr04`); die Buchungen stammen überwiegend aus Kontoauszügen (PDF), die importiert, per Regeln \
aus belegbar.toml zugeordnet und gegen die Auszugssalden geprüft werden. Bankkonto: {bank}. Mit `!` \
markierte Buchungen und Buchungen auf {ungeklaert} sind noch offen. Beträge sind Strings mit zwei \
Nachkommastellen; Vorzeichen nach Beancount (Soll positiv, Haben negativ). Lesen: status, buchungen, salden, \
ustva, git_status, verlauf. Schreiben (nur nach Rückfrage beim Nutzer): ustva_buchen, importieren, sync. {git}",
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
und liefert Anzahl Buchungen und Saldenprüfungen, alle Fehler mit Datei und Zeile sowie die noch offenen \
Buchungen (Flag `!` oder Sammelkonto für Ungeklärtes). Enthält auch Firma und Kontenrollen aus belegbar.toml. Nur lesend.",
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
            "description": "SCHREIBT INS DATENVERZEICHNIS: liest FYRST-Kontoauszüge (PDF) ein, prüft sie gegen alten und neuen \
Saldo, ordnet die Umsätze per Regeln aus belegbar.toml zu, legt das PDF unter belege/bank/<jahr>/ ab und schreibt journal/<jahr>/<jahr>-<monat>.beancount (ein weiterer \
Auszug desselben Monats: <jahr>-<monat>-b.beancount; überschneidende Zeiträume sind ein Fehler). Ein schon \
importierter Auszug wird nur mit force=true samt PDF ersetzt (dabei gehen manuelle Änderungen in \
dieser Datei verloren). Erst wenn alle PDFs gültig sind, wird geschrieben; bei aktivem git entsteht genau ein \
Commit mit den geschriebenen Dateien. Ergebnis: `importiert` (je Auszug), `commit` (hash, nachricht oder null), \
ggf. `push_fehler`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pfade": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "absolute Pfade der PDF-Dateien auf diesem Rechner"
                    },
                    "force": { "type": "boolean", "default": false, "description": "schon importierten Auszug (Monatsdatei und PDF) ersetzen" }
                },
                "required": ["pfade"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true }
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

fn werkzeug_aufrufen(z: &Zustand, name: &str, args: &Value) -> Result<Value, String> {
    let root = &z.root;
    let dienst = |r: Result<Value, DienstFehler>| r.map_err(|e| e.meldung);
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
            let force = arg(args, "force")?.unwrap_or(false);
            let mut pdfs = Vec::new();
            for p in pfade {
                let pfad = PathBuf::from(&p);
                if !pfad.is_absolute() {
                    return Err(format!("Pfad muss absolut sein: {p}"));
                }
                if !pfad.is_file() {
                    return Err(format!("Datei nicht gefunden: {p}"));
                }
                pdfs.push((pfad, p));
            }
            let _sperre = z.sperre();
            dienst(dienste::importieren(root, &pdfs, force, z.commit).map(|i| ok_ergebnis(&i)))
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
