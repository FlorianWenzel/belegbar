# Belegbar

*Belegbar is a small, local bookkeeping tool for a single German company (GmbH/UG). It imports bank
statements (PDF), assigns bookings with configurable rules, checks the journal against the statement
balances, computes the quarterly VAT return (UStVA) and offers a web UI, a REST API and an MCP endpoint
for AI assistants. The journal is plain text in a Beancount-compatible format; code and company data
live in separate directories.* — [belegbar.dev](https://belegbar.dev)

## Funktionen

- **Import von Kontoauszügen** (PDF, derzeit FYRST; per `pdftotext`): jeder Auszug wird gegen alten und
  neuen Saldo geprüft und als Monatsdatei `journal/<jahr>/<jahr>-<monat>.beancount` geschrieben.
- **Buchungsregeln** in `belegbar.toml`: Gegenkonto, Payee, Buchungstext, 19 % Vorsteuer-Aufteilung und
  Metadaten (z. B. Rechnungsnummern) – ohne Code zu ändern. Nicht erkannte Umsätze landen mit `!` auf
  einem Sammelkonto.
- **Prüfen**: Soll = Haben, eröffnete Konten, Salden laut Kontoauszug, vorhandene Belege, offene Posten.
- **Salden** zu einem Stichtag, mit SKR04-Nummern aus dem Kontenplan.
- **UStVA** (vierteljährlich): Kz 66/83 und Abschlussbuchung der Vorsteuer als Erstattungsanspruch.
- **Web-Oberfläche** (Vue 3 + PrimeVue), **REST-API** und **MCP-Endpunkt** (`/mcp`), nur auf 127.0.0.1.
- **Beancount-kompatibel**: die Journale sind eine Teilmenge des Beancount-Formats und lassen sich mit
  Beancount/Fava unabhängig gegenprüfen.

## Schnellstart

Voraussetzungen: Rust (Edition 2024), Node.js (für die Oberfläche), `pdftotext` aus poppler
(`brew install poppler`).

```sh
cargo build --release
(cd web && npm install && npm run build)

# Beispiel mit den Testdaten (erfundene Beispiel GmbH)
./target/release/belegbar --daten testdaten pruefen
./target/release/belegbar --daten testdaten serve      # → http://127.0.0.1:7337
```

Eigene Buchhaltung: ein Datenverzeichnis anlegen (siehe unten), `beispiel/belegbar.toml` dorthin
kopieren und anpassen, dann z. B.

```sh
belegbar --daten ~/Buchhaltung import ~/Downloads/Kontoauszug_*.pdf
belegbar --daten ~/Buchhaltung pruefen
belegbar --daten ~/Buchhaltung saldo 2027-01-01        # Stand zum 31.12.2026
belegbar --daten ~/Buchhaltung ustva 2026-Q4           # Zahlen anzeigen
belegbar --daten ~/Buchhaltung ustva 2026-Q4 --buchen  # Abschlussbuchung schreiben
belegbar --daten ~/Buchhaltung serve [--port 7337] [--web <dist-verzeichnis>]
```

### Datenverzeichnis finden

1. `--daten <verzeichnis>` (globale Option, bei allen Befehlen),
2. sonst die Umgebungsvariable `BELEGBAR_DATEN`,
3. sonst das erste Verzeichnis ab dem aktuellen aufwärts mit `belegbar.toml`, ersatzweise mit
   `main.beancount`.

Das Verzeichnis muss `main.beancount` enthalten. Fehlt `belegbar.toml`, gelten die Standardwerte (keine
Regeln, Firmenname = Verzeichnisname).

Die Web-Oberfläche liefert `serve` aus `--web <verzeichnis>`, sonst aus `$BELEGBAR_WEB`, sonst aus
`web/dist` im Quellbaum, in dem das Programm gebaut wurde. Ohne gebaute Oberfläche laufen API und MCP
trotzdem.

## Aufbau des Datenverzeichnisses

```
belegbar.toml                 Firma, Kontenrollen, Buchungsregeln
main.beancount                Optionen und includes
konten.beancount              Kontenplan (open-Direktiven, Metadaten skr04 und name)
journal/<jahr>/
  eroeffnung.beancount        Eröffnungsbilanz
  <jahr>-<monat>.beancount    importierte Kontoauszüge (vom Import erzeugt)
  ustva.beancount             UStVA-Abschlussbuchungen (von `ustva --buchen` angehängt)
  manuell.beancount           alles andere, von Hand
belege/bank/<jahr>/           Kontoauszüge als PDF (vom Import abgelegt)
```

`main.beancount` bindet die Dateien per Glob ein, z. B.:

```
option "title" "Beispiel GmbH"
option "operating_currency" "EUR"
include "konten.beancount"
include "journal/*/eroeffnung.beancount"
include "journal/*/[0-9]*.beancount"
include "journal/*/ustva.beancount"
include "journal/*/manuell.beancount"
```

Unterstützt wird die Teilmenge, die eine Euro-Buchhaltung ohne Bestände und Fremdwährungen braucht:
`option`, `include` (mit Glob), `open`, Buchungen (`*`/`!`) mit Metadaten, `balance` und `document`.

## Konfiguration (`belegbar.toml`)

Vollständig kommentiertes Beispiel: [`beispiel/belegbar.toml`](beispiel/belegbar.toml).

| Schlüssel | Bedeutung | Standard |
|---|---|---|
| `[firma] name` | Firmenname (Oberfläche, MCP-Anleitung) | Verzeichnisname |
| `[firma] kurzname` | kurzer Name für die Seitenleiste | `name` |
| `[firma] rechtsform` | nur zur Information | – |
| `[firma] finanzamt` | Payee der UStVA-Abschlussbuchung; `{finanzamt}` in Regeln | `"Finanzamt"` |
| `[konten] bank` | Bankkonto der importierten Auszüge | `Assets:Bank` |
| `[konten] vorsteuer_19` | Vorsteuer 19 % (Kz 66) | `Assets:Vorsteuer:Satz19` |
| `[konten] ust_forderung` | Forderung gegen das Finanzamt | `Assets:Forderungen:Umsatzsteuer` |
| `[konten] ungeklaert` | Sammelkonto für nicht erkannte Umsätze | `Expenses:Ungeklaert` |

### Buchungsregeln (`[[regel]]`)

Die Regeln werden in der Reihenfolge der Datei geprüft; die **erste passende** gewinnt. Passt keine,
wird die Bewegung mit Flag `!` auf `konten.ungeklaert` gebucht (Payee = Gegenpartei, Text = die ersten
80 Zeichen des Verwendungszwecks).

| Schlüssel | Art | Bedeutung |
|---|---|---|
| `name` | optional | Bezeichnung für Fehlermeldungen |
| `enthaelt` | Bedingung | Liste; der Text enthält mindestens einen Begriff (Groß-/Kleinschreibung zählt) |
| `richtung` | Bedingung | `"eingang"` (Gutschrift) oder `"ausgang"` (Belastung) |
| `gegenpartei` | Bedingung | Gegenpartei (erste Zeile des Verwendungszwecks) beginnt mit diesem Text |
| `regex` | Bedingung | regulärer Ausdruck ([Rust-Syntax](https://docs.rs/regex)), muss passen; Gruppen als `{1}`, `{2}`, … |
| `payee` | Pflicht | Vorlage |
| `text` | Pflicht | Vorlage für den Buchungstext |
| `konto` | Pflicht | Gegenkonto (Vorlage) |
| `vorsteuer` | optional | `19`: Brutto in netto + 19 % Vorsteuer aufteilen (netto kaufmännisch auf Cent gerundet, Vorsteuer = Differenz) |
| `meta` | optional | Tabelle `{ schluessel = "Vorlage" }` mit festen Metadaten |
| `meta_regex` | optional | Tabelle `{ schluessel = 'regex' }`: Wert = erste Gruppe (sonst ganzer Treffer); passt der Ausdruck nicht, entfällt das Metadatum |

Platzhalter in Vorlagen: `{monat}` (MM/JJJJ des Buchungsdatums), `{1}` … `{9}` (Gruppen aus `regex`),
`{finanzamt}`, `{firma}`, `{konten.bank}`, `{konten.vorsteuer_19}`, `{konten.ust_forderung}`,
`{konten.ungeklaert}`; `{{` und `}}` für geschweifte Klammern. Metadaten erscheinen in der Buchung
erst aus `meta`, dann aus `meta_regex`, jeweils alphabetisch.

Beispiel – USt-Erstattung des Finanzamts:

```toml
[[regel]]
name = "USt-Erstattung"
regex = 'ERSTATT\.\S+ UMS\.ST (\d)VJ\.(\d{2})'
payee = "{finanzamt}"
text = "USt-Erstattung Q{1}/20{2}"
konto = "{konten.ust_forderung}"
meta = { ustva = "20{2}-Q{1}" }
```

Fehler in der Konfiguration (unbekannte Schlüssel, ungültige Ausdrücke, unbekannte Platzhalter) meldet
`belegbar pruefen` bzw. `serve` beim Start.

## MCP (Claude & Co.)

`belegbar serve` stellt unter `http://127.0.0.1:7337/mcp` einen MCP-Server (Streamable HTTP,
zustandslos) bereit. Einbinden in Claude Code:

```sh
claude mcp add --transport http belegbar http://127.0.0.1:7337/mcp
```

Werkzeuge: `status`, `buchungen`, `salden`, `ustva` (lesend) sowie `ustva_buchen` und `importieren`
(schreibend). Die Anleitung des Servers nennt die Firma und die Konten aus `belegbar.toml`.

## REST-API

`GET /api/status`, `GET /api/konfig`, `GET /api/buchungen?jahr=&monat=&suche=`,
`GET /api/salden?datum=JJJJ-MM-TT`, `GET /api/ustva/<jahr>/<quartal>`,
`POST /api/ustva/<jahr>/<quartal>/buchen`, `POST /api/import` (multipart, Felder `pdf`, optional
`force=true`). Belege unter `/belege/…`. Zugriff nur von localhost (Origin-/Host-Prüfung).

## Entwicklung

```sh
cargo test                        # nutzt die erfundenen Daten in testdaten/
cd web && npm run dev             # Vite-Dev-Server, Proxy auf BELEGBAR_BACKEND (Standard :7337)
```

Aufbau: `crates/core` (Parser, Prüfungen, UStVA, Konfiguration), `crates/import` (Kontoauszug-Parser,
Regeln, Ausgabe), `crates/server` (axum, REST, MCP), `crates/cli` (Programm `belegbar`), `web/`
(Oberfläche).

## Lizenz

Lizenziert nach Wahl unter [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE).

Das Journalformat ist mit [Beancount](https://github.com/beancount/beancount) kompatibel; Belegbar enthält aber keinen Beancount-Code und ist davon unabhängig.
