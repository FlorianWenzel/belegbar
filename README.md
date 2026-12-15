<a href="https://belegbar.dev"><picture><source media="(prefers-color-scheme: dark)" srcset="site/assets/logo/logo-de-dunkel.svg"><img src="site/assets/logo/logo-de-hell.svg" alt="Belegbar – Buchhaltung ohne Abo" height="90"></picture></a>

[English website](https://belegbar.dev) · [Deutsche Website](https://belegbar.dev/de/)

# Belegbar

*Belegbar is a small, local bookkeeping tool for a single German company (GmbH, also UG). It imports bank
statements (FYRST as PDF; CAMT.053, MT940 and CSV from other banks, experimental), assigns bookings with configurable rules, checks the journal against the statement
balances, computes the quarterly VAT return (UStVA) and offers a web UI, a REST API and an MCP server
(stdio and HTTP) for AI assistants. The journal is plain text in a Beancount-compatible format; code and
company data live in separate directories. If the data directory is a git repository, every change is
recorded as exactly one (optionally signed) commit. Receipts (scans, PDFs, ZUGFeRD/XRechnung e-invoices) are
filed next to the journal and linked to their bookings.* — [belegbar.dev](https://belegbar.dev)

## Funktionen

- **Import von Kontoauszügen** (FYRST als PDF, per `pdftotext` oder mit eingebauter Textextraktion;
  andere Banken als [CAMT.053, MT940 oder CSV](#andere-banken-camt053-mt940-csv-experimentell), **experimentell**): jeder Auszug wird gegen alten und neuen Saldo geprüft und als Monatsdatei
  `journal/<jahr>/<jahr>-<monat>.beancount` geschrieben (ein weiterer Auszug desselben Monats als
  `<jahr>-<monat>-b.beancount`, siehe [Import](#import-mehrere-auszüge-und-jahreszahlen)).
- **Buchungsregeln** in `belegbar.toml`: Gegenkonto, Payee, Buchungstext, 19 % Vorsteuer-Aufteilung und
  Metadaten (z. B. Rechnungsnummern) – ohne Code zu ändern. Nicht erkannte Umsätze bleiben „Ungeklärt".
- **„Wofür war das?"**: ungeklärte Buchungen in der Oberfläche klären – auf Wunsch im selben Schritt wie das
  Zuordnen der Rechnung, mit Steueraufteilung, neuen Konten und „bei … immer so"
  (siehe [Ungeklärte Buchungen](#ungeklärte-buchungen)).
- **Prüfen**: Soll = Haben, eröffnete Konten, Salden laut Kontoauszug, vorhandene Belege, offene Posten.
- **Salden** zu einem Stichtag, mit SKR04-Nummern aus dem Kontenplan.
- **UStVA** (vierteljährlich): Kz 81/86 (Umsätze 19 %/7 %), Kz 66 (Vorsteuer), Kz 83 und die
  Abschlussbuchung aller Steuerkonten gegen Forderung bzw. Verbindlichkeit beim Finanzamt; Korrektur bei
  Nachträgen (siehe [UStVA](#ustva)).
- **Belege**: Eingang für Rechnungen und Quittungen, E-Rechnungen (ZUGFeRD/Factur-X, XRechnung) werden exakt
  ausgelesen, Zuordnung zu Buchungen mit Vorschlägen, Listen „Buchungen ohne Beleg" und „Belege ohne Buchung",
  private Auslagen (siehe [Belege](#belege)).
- **Fristen**: UStVA-Termine und eigene Termine in der Übersicht, auf Android mit Erinnerung.
- **git-Versionierung**: jede Änderung durch Belegbar (Import, UStVA-Buchung) ist genau ein Commit mit
  genau den betroffenen Dateien – über das `git` des Systems, also auch SSH-signiert, wenn git so
  eingerichtet ist (Nachvollziehbarkeit nach GoBD). Dazu `sync`, Status und Verlauf.
- **Web-Oberfläche** (Vue 3 + PrimeVue), **REST-API** und **MCP-Server** (stdio über `belegbar mcp` oder
  HTTP unter `/mcp`), nur lokal, optional mit Zugriffstoken.
- **Deutsch und Englisch**: Die Oberfläche lässt sich je Gerät umschalten (siehe [Sprache](#sprache)).
- **App für Desktop und Android** (Tauri 2): dieselbe Oberfläche, Einrichtung per SSH-Deploy-Key, git
  auch ohne installiertes git (libgit2) und mit SSH-signierten Commits. Auf Android zusätzlich Belege scannen
  (mit Texterkennung auf dem Gerät), „Teilen an Belegbar", App-Sperre und Erinnerungen.
- **Beancount-kompatibel**: die Journale sind eine Teilmenge des Beancount-Formats und lassen sich mit
  Beancount/Fava unabhängig gegenprüfen.

## Schnellstart

Voraussetzungen: Rust (Edition 2024), Node.js (für die Oberfläche); empfohlen `pdftotext` aus poppler
(`brew install poppler`) – fehlt es, liest Belegbar die PDFs mit der eingebauten Textextraktion.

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
belegbar --daten ~/Buchhaltung klaeren                 # ungeklärte Buchungen; mit Schlüssel und --konto klären
belegbar --daten ~/Buchhaltung saldo 2027-01-01        # Stand zum 31.12.2026
belegbar --daten ~/Buchhaltung ustva 2026-Q4           # Zahlen anzeigen
belegbar --daten ~/Buchhaltung ustva 2026-Q4 --buchen  # Abschlussbuchung schreiben
belegbar --daten ~/Buchhaltung serve [--port 7337] [--web <dist-verzeichnis>] [--token <token>|auto]
belegbar --daten ~/Buchhaltung git status              # Branch, ↑/↓, geänderte Dateien, letzter Commit
belegbar --daten ~/Buchhaltung sync                    # mit dem Remote abgleichen
belegbar --daten ~/Buchhaltung verlauf [-n 20]         # letzte Commits mit Signatur und Dateien
belegbar --daten ~/Buchhaltung mcp                     # MCP-Server über stdio
```

Globale Optionen: `--daten <verzeichnis>` und `--kein-commit` (Änderungen schreiben, aber nicht committen;
gilt auch für `serve` und `mcp`).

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
  <jahr>-<monat>.beancount    importierte Kontoauszüge (vom Import erzeugt; weitere im selben Monat: …-b.beancount)
  ustva.beancount             UStVA-Abschlussbuchungen (von `ustva --buchen` angehängt)
  belege.beancount            Verknüpfungen Beleg ↔ Buchung (von Belegbar)
  klaerungen.toml             Entscheidungen zu einzelnen Buchungen, für den Neuimport (von Belegbar)
  auslagen.beancount          private Auslagen (von Belegbar)
  manuell.beancount           alles andere, von Hand
belege/bank/<jahr>/           Kontoauszüge im Original (vom Import abgelegt)
belege/eingang/<jahr>/        Belege, die noch keiner Buchung zugeordnet sind
belege/rechnungen/<jahr>/     zugeordnete Belege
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

Fehlt ein `include` für `belege.beancount` oder `auslagen.beancount`, ergänzt Belegbar es, wenn es die Datei zum
ersten Mal schreibt.

Unterstützt wird die Teilmenge, die eine Euro-Buchhaltung ohne Bestände und Fremdwährungen braucht:
`option`, `include` (mit Glob), `open`, Buchungen (`*`/`!`) mit Metadaten, `balance` und `document`.
Was Beancount ablehnen würde, lehnt auch Belegbar ab: Kontobestandteile müssen mit Großbuchstabe oder Ziffer
beginnen (`Assets:Bank`, nicht `Assets:bank`), Beträge sind einfache Dezimalzahlen (`1000.00`, kein `1_000`,
`1e3` oder `1,000`), jedes Konto wird nur einmal eröffnet, und geschützte Leerzeichen (U+00A0) außerhalb von
Strings sind ein Fehler.

## Import: mehrere Auszüge und Jahreszahlen

Der Dateiname richtet sich nach dem Monat des Auszugsendes. Welcher Auszug in einer Monatsdatei steht,
erkennt Belegbar am Zeitraum in ihrer Kopfzeile (`; FYRST-Kontoauszug 01.03.2026–15.03.2026`):

- derselbe Auszug (gleicher Zeitraum) → übersprungen; mit `--force` werden Monatsdatei **und** PDF ersetzt
  ([Klärungen](#ungeklärte-buchungen) und Belege bleiben, Änderungen von Hand in der Monatsdatei nicht);
- ein anderer Auszug desselben Monats → `journal/<jahr>/<jahr>-<monat>-b.beancount` (dann `-c`, …), PDF als
  `belege/bank/<jahr>/Kontoauszug_<von>_bis_<bis>_FYRST.pdf`; `include "journal/*/[0-9]*.beancount"` erfasst
  auch diese Dateien;
- ein Zeitraum, der sich mit einem schon importierten Auszug überschneidet → Fehler (sonst stünden
  Buchungen doppelt im Journal).

Das Jahr einer Buchung steht in der Zeile unter der Buchung; fehlt sie, leitet Belegbar es aus dem
Auszugszeitraum ab (auch über den Jahreswechsel). Buchungen außerhalb von [Beginn − 7 Tage, Ende] des
Zeitraums sind ein Fehler.

Das gilt für PDFs von FYRST. Für andere Formate gilt der nächste Abschnitt, auch wenn sich ein PDF mit ihnen überschneidet.

## Andere Banken: CAMT.053, MT940, CSV (experimentell)

**Experimentell:** nach den Formatbeschreibungen (ISO 20022, DFÜ-Abkommen Anlage 3) gebaut und mit erfundenen Daten getestet,
aber noch von niemandem mit echten Bankexporten erprobt. Das Ergebnis bitte mit dem Kontoauszug vergleichen.

```sh
belegbar import --vorschau umsaetze.xml          # nur zeigen: Zeitraum, Summen, Salden, schon Gebuchtes
belegbar import umsaetze.xml                     # CAMT.053 (auch ZIP) oder MT940
belegbar import umsaetze.csv --csv-merken --schlusssaldo 1234,56   # unbekannte CSV: Vorschlag übernehmen
belegbar import umsaetze.csv --ohne-saldo        # ausdrücklich ohne Saldenprüfung
```

Das Format wird am Inhalt erkannt. Der Weg ist sonst derselbe wie beim PDF: Regeln, Klärungen, Monatsdatei, Saldenprüfung, genau ein
Commit; die Originaldatei liegt unverändert unter `belege/bank/<jahr>/Kontoauszug_<von>_bis_<bis>_<FORMAT>.<endung>`, mit
`--auszug-pdf` auch der Auszug als PDF. Abgelehnt werden andere Währungen als Euro, Salden, die nicht aufgehen, Lücken zwischen
den Auszügen einer Datei, Buchungen in der Zukunft und alles, was sich nicht eindeutig lesen lässt.

- **CAMT.053** (alle Fassungen ab `.001.02`): nur Umsätze mit Status `BOOK`; eine Sammelbuchung bleibt **eine** Buchung wie auf dem
  Kontoauszug, ihre Einzelposten stehen als Metadaten `einzel-1`, … dabei. CAMT.052 und CAMT.054 werden abgelehnt: Ihnen fehlt
  ein verlässlicher Schlusssaldo.
- **MT940**: strukturiertes und freies `:86:`, UTF-8 oder Windows-1252, mehrere Auszüge je Datei.
- **CSV**: siehe unten.

### Was schon gebucht ist

Diese Exporte haben beliebige Zeiträume. Belegbar bucht nur, was fehlt, je Monat in eine eigene Datei (`…-b.beancount`, …). Regel:

- Ein Auszug nennt **alle** Umsätze eines Tages, deshalb wird **je Tag und Betrag gezählt**: `j` im Journal, `e` in der Datei → `e − j`
  sind neu. Zwei gleiche Umsätze an einem Tag bleiben so beide erhalten, auch über Formatgrenzen hinweg. Text und
  Ende-zu-Ende-Referenz (Metadatum `referenz`) entscheiden nur, *welche* neu sind; ist das unklar, bricht der Import ab.
- Ein Umsatz im Journal, den die Datei in ihrem Zeitraum **nicht** kennt, ist ein Widerspruch (z. B. anderer Buchungstag) → Fehler,
  nichts wird geschrieben. Ausnahme ist der letzte Tag: Dort darf das Journal schon mehr wissen.
- Beginnt die Datei laut Anfangssaldo erst *nach* Buchungen ihres ersten Tages, zählen diese nicht mit.
- Kommen am letzten Tag eines früheren Exports noch Umsätze dazu, rückt dessen `balance` auf den Beginn dieses Tages. Jede andere
  Saldenprüfung, die bisher stimmte, darf ein Import nicht brechen. Für einen Tag, der noch läuft, wird nur der Beginn geprüft.
- Passt der Anfangssaldo nicht zum Journal, gibt es einen Hinweis (wie beim PDF zeigt `pruefen` dann einen Fehler, bis der fehlende
  Auszug da ist). Bei einem eingegebenen Schlusssaldo ist es ein Fehler.
- `--force` ersetzt genau die Monatsdateien, die aus derselben Datei (gleicher Inhalt) stammen.

Steht unter `[import]` eine `iban`, werden Dateien anderer Konten abgelehnt; sonst müssen alle Dateien zum selben Konto gehören.

### CSV zuordnen

Beim ersten Mal schlägt Belegbar Trennzeichen, Zeichensatz, Kopfzeile, Datums- und Zahlenformat und die Spalten vor; in der Oberfläche
lässt sich alles mit Vorschau korrigieren. Das Ergebnis steht in `belegbar.toml` (Kommentare bleiben), und die nächste Datei mit
derselben Kopfzeile wird erkannt:

```toml
[import]
iban = "DE39 9999 9999 0012 3456 78"

[[import.csv]]
name = "Musterbank"
kopf = ["Buchungstag", "Wertstellung", "Name", "Verwendungszweck", "Betrag", "Währung"]
trennzeichen = ";"
zeichensatz = "windows-1252"     # utf-8, windows-1252, utf-16
datumsformat = "TT.MM.JJJJ"      # JJJJ-MM-TT, TT/MM/JJJJ, MM/TT/JJJJ, JJJJMMTT
dezimal = "komma"                # komma: 1.234,56 – punkt: 1,234.56
datum = "Buchungstag"
betrag = "Betrag"                # oder: soll = "…" und haben = "…"
gegenpartei = "Name"             # oder: zahler = "…" und empfaenger = "…"
zweck = ["Verwendungszweck"]
waehrung = "Währung"
# außerdem: saldo, soll_haben (S/H), valuta, vorgang, referenz, status (gebucht/vorgemerkt), konto
```

Kommt ein Spaltenname doppelt vor, heißt die zweite Spalte `Währung (2)`, eine ohne Namen `Spalte 5`. Ältere Versionen als 0.5.0 kennen
`[import]` nicht und melden einen Fehler in `belegbar.toml`; alle Geräte mit diesen Büchern brauchen also 0.5.0.

Ohne Saldospalte verlangt Belegbar den Schlusssaldo oder ausdrücklich „ohne Kontostand". Dann gibt es keine `balance`-Zeile, die
Monatsdatei trägt an ihrer `document`-Zeile `saldo: "ungeprueft"`, und Übersicht und `pruefen` warnen, bis eine spätere Saldenprüfung folgt.

## Ungeklärte Buchungen

**Ungeklärt** ist eine Buchung mit Flag `!` oder auf `konten.ungeklaert`; beides ist in Oberfläche, `pruefen` und API
derselbe Zustand. „Klären" (Übersicht, Journal, „Buchungen ohne Beleg") fragt **„Wofür war das?"**; beim Zuordnen
eines Belegs zu einer ungeklärten Buchung erscheint die Frage von selbst, und beides wird **ein** Commit.

- **Konto** nach Name suchen; bei Ausgaben stehen Aufwands-, bei Einnahmen Erlöskonten oben, das zuletzt beim selben
  Empfänger verwendete als Vorschlag. Ein fehlendes Aufwandskonto legt der Dialog in `konten.beancount` an (Name,
  SKR04-Nummer nur, wenn man sie angibt; Kontoname daraus abgeleitet, „Büro & Geräte" → `Expenses:BueroGeraete`).
- **Umsatzsteuer** 19 %, 7 % oder keine: vorbelegt vom Beleg, sonst „keine" mit Hinweis. Das Konto bestimmt die Art:
  `Income:…` → `ust_19`/`ust_7`, `Expenses:…` und `Assets:…` → `vorsteuer_19`/`vorsteuer_7`, auch bei Erstattungen in
  Gegenrichtung. Hat ein Erlöskonto `ust`, ist nur dieser Satz möglich. Gerundet wird wie beim Import.
- **„Passt so"** bestätigt eine Buchung mit `!`, die schon auf einem richtigen Konto steht.
- **„Bei … immer so"** schreibt eine [Buchungsregel](#buchungsregeln-regel) nach `belegbar.toml` (Kommentare und
  Formatierung bleiben): `gegenpartei` beginnt mit dem angezeigten Namen, gleiche Richtung. Abgelehnt werden zu kurze
  oder allgemeine Namen (z. B. PayPal) und Namen, die auch in Buchungen auf anderen Konten vorkommen – diese werden genannt.
  Andere ungeklärte Buchungen desselben Empfängers lassen sich gleich mit klären.
- **Ändern**: jede geklärte Buchung lässt sich im Journal wieder öffnen, ändern oder auf „Ungeklärt" zurücksetzen.
- **Verbuchtes UStVA-Quartal**: Ändert sich dort die Steuer, warnt Belegbar vor dem Speichern (API: `nachtrag_ok`);
  danach greift der [Nachtrag](#ustva).

### Wo die Entscheidung steht

Maßgeblich ist das **Journal**: Belegbar ändert dort nur die Zeilen der einen Buchung (Flag, Text, Gegenbuchungen), der
Rest der Datei bleibt Byte für Byte gleich. Weil `import --force` die Monatsdateien neu schreibt, steht das Ergebnis
zusätzlich in `journal/<jahr>/klaerungen.toml`:

```toml
version = 1

[[klaerung]]
buchung = "2026-02-10/-3.00/1983942d"
payee = "Muster Handel KG"
text = "Druckerpapier"
posten = [
  { konto = "Expenses:Buerobedarf", betrag = "2.52" },
  { konto = "Assets:Vorsteuer:Satz19", betrag = "0.48" },
]
```

`buchung` ist derselbe Schlüssel wie bei den [Belegen](#zuordnung), gleiche Buchungen eines Tages heißen `…#2`, `…#3`.
Rangfolge beim Import: **Eintrag in `klaerungen.toml` → erste passende Regel → ungeklärt**. Ergeben die Regeln schon
dasselbe (nach „immer so"), entfällt der Eintrag, damit spätere Änderungen an der Regel wirken. `offen = true` hält eine
Buchung ungeklärt, obwohl eine Regel passt. Eine nicht lesbare Datei bricht den Import ab. Wer in einer Monatsdatei von
Hand ändert, verliert das beim Neuimport wie bisher. Klären auf zwei Geräten ohne Netz kann in Monatsdatei oder
`klaerungen.toml` einen Konflikt ergeben; `sync` meldet ihn.

Auf der Kommandozeile:

```sh
belegbar klaeren                                        # Liste mit Schlüsseln
belegbar klaeren 2026-02-10/-3.00/1983942d              # Konten und Vorschläge
belegbar klaeren 2026-02-10/-3.00/1983942d --konto 6815 --ust 19 --text "Druckerpapier" [--immer] [--auch-gleiche]
belegbar klaeren <schlüssel> --beleg belege/eingang/2026/… --konto …   # Beleg im selben Commit zuordnen
belegbar klaeren <schlüssel> --neues-konto "Bürobedarf" [--skr04 6815] # oder --passt, --zuruecksetzen; --nur-pruefen, --nachtrag
```

## Belege

### Eingang

Über die Oberfläche (Seite „Belege", auch per Ziehen und Ablegen), die REST-API, das MCP-Werkzeug
`beleg_hinzufuegen` oder die Android-App kommen Belege (PDF, JPG, PNG, XRechnung-XML; höchstens 32 MB) nach
`belege/eingang/<jahr>/<JJJJ-MM-TT>_<name>-<sha6>.<endung>`, daneben eine Begleitdatei `….toml`:

```toml
datum = "2026-02-03"
betrag = "11.90"                 # brutto; Gutschriften negativ
waehrung = "EUR"
lieferant = "Software AG"
rechnungsnummer = "RE100002"
ust_satz = "19"                  # fehlt bei mehreren Sätzen
ust_betrag = "1.90"
quelle = "zugferd"               # scan, upload, zugferd, xrechnung, email-share
erfasst = "2026-02-04T09:12:00+01:00"
status = "offen"                 # offen, zugeordnet, ignoriert
sha256 = "ab588d…"
original = "Rechnung Feb.pdf"
```

Jedes Hinzufügen ist ein Commit. Derselbe Inhalt (SHA-256) wird nicht zweimal abgelegt. Eigene Einträge in der
Begleitdatei bleiben erhalten; eine nicht lesbare Begleitdatei meldet Belegbar, statt sie zu überschreiben.

**E-Rechnungen:** aus ZUGFeRD-/Factur-X-PDFs (eingebettetes XML, auch ZUGFeRD 1) und XRechnung-Dateien (UBL und
CII) übernimmt Belegbar Datum, Bruttobetrag, Lieferant, Rechnungsnummer und Umsatzsteuer exakt. Es validiert die
Rechnung nicht gegen die EN 16931.

### Zuordnung

Vorgeschlagen werden Buchungen ohne Beleg mit demselben Bruttobetrag (Betrag auf dem Bankkonto, Vorzeichen egal),
deren Datum höchstens 10 Tage vor und 30 Tage nach dem Belegdatum liegt (`[belege]`). Die Punktzahl (0–100)
berücksichtigt außerdem Datumsnähe, Ähnlichkeit des Lieferanten und die Rechnungsnummer. Belege in Fremdwährung
bekommen keine Vorschläge, lassen sich aber von Hand zuordnen.

Mit „Zuordnen" wandert der Beleg nach `belege/rechnungen/<jahr>/` (Name nach den erfassten Daten), und in
`journal/<jahr>/belege.beancount` entsteht eine `document`-Direktive am Aufwandskonto:

```
2026-02-05 document Expenses:Software "../../belege/rechnungen/2026/2026-02-03_software-ag-ab588d.pdf"
  buchung: "2026-02-05/-11.90/5c1f0e9a"
```

**Die Verknüpfung übersteht `import --force`**, weil sie nicht in der Monatsdatei steht, die der Import neu
schreibt. `buchung` ist ein aus der Buchung berechneter Schlüssel: Datum, Bankbetrag und Prüfsumme des Banktextes
(Metadatum `bank`, ohne Leerraum und Groß-/Kleinschreibung). Er hängt nicht von den Buchungsregeln ab und
funktioniert auch für früher importierte Auszüge. Mehrere gleiche Umsätze am selben Tag bekommen `#2`, `#3`, ….
Passt ein Schlüssel nicht mehr, gilt die einzige Buchung mit gleichem Datum und Betrag; sonst erscheint die
Verknüpfung unter „Verknüpfungen ohne Buchung". API und MCP zeigen den Beleg an der Buchung als Metadatum
`beleg_datei`. Wer eine Buchung von Hand schreibt, kann `beleg_datei: "belege/rechnungen/…"` auch direkt angeben.

Ist die Buchung noch [ungeklärt](#ungeklärte-buchungen), fragt Belegbar dabei „Wofür war das?" und speichert beides in
einem Commit.

Im Journal lässt sich eine Zuordnung wieder lösen; der Beleg kommt zurück in den Eingang.

**Buchungen ohne Beleg** sind Buchungen auf `Expenses:…` ohne verknüpften Beleg. `belegbar pruefen` nennt ihre
Anzahl als Warnung (kein Fehler, der Rückgabewert bleibt gleich). Ausnahmen: `beleg_noetig = false` in einer
Buchungsregel – gilt sofort auch für schon importierte Buchungen – oder `beleg_noetig: "nein"` an der Buchung.

### Private Auslagen

„Private Auslage" (MCP: `auslage_buchen`) bucht eine Ausgabe, die ein Gesellschafter privat bezahlt hat, nach
`journal/<jahr>/auslagen.beancount`: Aufwand, bei 19 % oder 7 % zusätzlich Vorsteuer, gegen
`konten.gesellschafter_verrechnung`. Der Beleg – neu oder aus dem Eingang – kommt direkt nach
`belege/rechnungen/`. Das Verrechnungskonto (und für 7 % `konten.vorsteuer_7`) muss eröffnet sein:

```
2020-01-01 open Liabilities:Gesellschafter:Verrechnung EUR
```

### Mehrere Geräte

Mit `[git] auto_push = true` (Standard in der App) holt Belegbar vor jedem Schreiben von Belegen den Stand des
Remotes und pusht danach; ist ein anderes Gerät schneller, wird abgeglichen und noch einmal gepusht. Ohne Netz
bleibt der Commit lokal und folgt beim nächsten Mal. Im Eingang gibt es keine Konflikte: Jeder Beleg hat eigene
Dateien, und die Prüfsumme im Namen verhindert gleiche Namen. Nur wer **ohne Netz auf zwei Geräten** Belege
desselben Jahres *zuordnet* (oder Auslagen bucht), kann in `belege.beancount` bzw. `auslagen.beancount` einen
Konflikt bekommen; `sync` meldet ihn und ändert nichts.

## Fristen

Die Übersicht zeigt die nächsten UStVA-Termine (10. Tag nach Quartalsende, mit Dauerfristverlängerung einen Monat
später; fällt er auf ein Wochenende oder einen bundesweiten Feiertag, der nächste Werktag) und eigene Termine.
Verbuchte Quartale verschwinden. Landesfeiertage berücksichtigt Belegbar nicht.

```toml
[fristen]
vorlauf_tage = 5
termine = [
  { datum = 2027-05-31, titel = "Unterlagen für den Jahresabschluss" },
  { datum = 2027-07-31, titel = "Steuererklärungen", vorlauf_tage = 14 },
]
```

## UStVA

`belegbar ustva 2026-Q2` zeigt:

| Kennzahl | Quelle |
|---|---|
| Kz 81 | Summe der Erlöskonten (`Income:…`) im Quartal, deren `open`-Direktive `ust: "19"` trägt (netto); Steuer dazu aus `konten.ust_19` |
| Kz 86 | wie Kz 81 mit `ust: "7"`; Steuer aus `konten.ust_7` |
| Kz 66 | Vorsteuer auf `konten.vorsteuer_19` (und `vorsteuer_7`) |
| Kz 83 | Umsatzsteuer 19 % + 7 % − Kz 66 (negativ = Erstattung) |

```
2026-01-01 open Income:Erloese19   EUR
  ust: "19"                        ; "7", oder "0"/"frei" für steuerfreie Erlöse
```

Statt einer falschen Zahl gibt es einen Fehler, wenn ein bebuchtes Erlöskonto kein `ust` hat, Umsätze zu 7 %
ohne `konten.ust_7` vorliegen, Umsätze ohne Steuer (oder Steuer ohne Umsätze) gebucht sind oder ein Konto mit
„Umsatzsteuer"/„Vorsteuer" im Namen bebucht ist, das keiner Rolle in `[konten]` entspricht. Weicht die
gebuchte Steuer um mehr als 10 Cent von Bemessungsgrundlage × Satz ab, erscheint ein Hinweis.

`--buchen` schreibt nach `journal/<jahr>/ustva.beancount` eine Abschlussbuchung (`ustva_abschluss: "2026-Q2"`),
die alle Steuerkonten des Quartals ausgleicht – gegen `ust_forderung` bei Erstattung, gegen
`ust_verbindlichkeit` bei Zahllast. Kommen danach noch Buchungen des Quartals hinzu, zeigt `ustva` den
**Nachtrag** (`nachtrag`, Änderung von Kz 83), `pruefen` warnt, und `--buchen` schreibt eine Korrekturbuchung
(`ustva_korrektur: "1"`, Text „UStVA Q2/2026 — Korrektur").

**Vorsteuer nach Zahlungsdatum:** Importierte Rechnungen werden zum Datum der Bankbuchung gebucht, die Vorsteuer
landet also im Quartal der Zahlung. Maßgeblich ist aber in der Regel das Quartal, in dem die Rechnung vorliegt.
Liegt die Rechnung in einem früheren Quartal als die Zahlung, die Vorsteuer bitte von Hand in
`manuell.beancount` zum Rechnungsdatum buchen – Belegbar ändert die Zuordnung nicht selbst.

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
| `[konten] vorsteuer_7` | Vorsteuer 7 % (Kz 66), optional | – |
| `[konten] ust_19` | Umsatzsteuer 19 % (Steuer zu Kz 81) | `Liabilities:Umsatzsteuer:Satz19` |
| `[konten] ust_7` | Umsatzsteuer 7 % (Steuer zu Kz 86), optional | – |
| `[konten] ust_forderung` | Forderung gegen das Finanzamt (Erstattung) | `Assets:Forderungen:Umsatzsteuer` |
| `[konten] ust_verbindlichkeit` | Verbindlichkeit gegenüber dem Finanzamt (Zahllast) | `Liabilities:Verbindlichkeiten:Umsatzsteuer` |
| `[konten] ungeklaert` | Sammelkonto für nicht erkannte Umsätze | `Expenses:Ungeklaert` |
| `[konten] gesellschafter_verrechnung` | Gegenkonto für private Auslagen | `Liabilities:Gesellschafter:Verrechnung` |
| `[belege] tage_vorher`, `tage_nachher` | Zeitfenster für Vorschläge: Buchung vor bzw. nach dem Belegdatum | `10`, `30` |
| `[fristen] ustva` | UStVA-Termine anzeigen und erinnern | `true` |
| `[fristen] dauerfristverlaengerung` | UStVA einen Monat später fällig | `false` |
| `[fristen] vorlauf_tage` | Erinnerung so viele Tage vorher | `3` |
| `[fristen] termine` | eigene Termine: Liste aus `datum`, `titel`, optional `vorlauf_tage` | leer |
| `[import] iban` | eigenes Konto; Dateien anderer Konten werden abgelehnt | – |
| `[[import.csv]]` | CSV-Formate, siehe [CSV zuordnen](#csv-zuordnen) | – |
| `[git] aktiv` | Änderungen committen | `true`, wenn das Datenverzeichnis in einem git-Repository liegt |
| `[git] backend` | `"cli"` (git-Programm des Systems) oder `"libgit2"` (eingebaut) | Android `libgit2`, sonst `cli` |
| `[git] remote` | Remote für `sync` und Push | `"origin"` |
| `[git] branch` | Branch, auf dem gearbeitet wird; auf einem anderen verweigert Belegbar Schreiben und `sync` | der ausgecheckte |
| `[git] deploy_key` | privater SSH-Schlüssel für fetch/push (`~` erlaubt, relativ = ab Datenverzeichnis) | – (SSH-Standard) |
| `[git] known_hosts` | known_hosts-Datei; unbekannte Hosts werden beim ersten Kontakt eingetragen, geänderte Schlüssel abgelehnt | – (SSH-Standard) |
| `[git] signieren` | Commits signieren: libgit2 SSH-Signatur mit `signatur_key`/`deploy_key`; cli `commit.gpgsign` (mit `gpg.format=ssh` und dem Schlüssel, falls gesetzt) bzw. `false` ausdrücklich aus | libgit2: aus; cli: wie git-Konfiguration |
| `[git] signatur_key` | privater SSH-Schlüssel zum Signieren | `deploy_key` |
| `[git] auto_push` | nach jedem Commit von Belegbar pushen | `false` |
| `[git] autor_name`, `autor_email` | Autor (und Committer) der Commits | `user.name`/`user.email` aus git |

**Lokale Einstellungen einer Arbeitskopie:** `belegbar.toml` ist versioniert und gilt auf allen Geräten.
Was nur auf einem Gerät gilt (Pfad zum Deploy-Key, known_hosts, Umsetzung, Signieren, Autor, `auto_push`),
steht in `<git-dir>/belegbar-lokal.toml` (also `.git/belegbar-lokal.toml`, nie committet) im Abschnitt
`[git]` und überschreibt die Werte aus `belegbar.toml`. Die App legt diese Datei beim Klonen an.

```toml
# .git/belegbar-lokal.toml
[git]
backend = "libgit2"
deploy_key = "/pfad/zum/id_ed25519"
known_hosts = "/pfad/zu/known_hosts"
signieren = true
auto_push = true
```

### Buchungsregeln (`[[regel]]`)

Die Regeln werden in der Reihenfolge der Datei geprüft; die **erste passende** gewinnt. Passt keine,
bleibt die Bewegung [ungeklärt](#ungeklärte-buchungen): Flag `!` auf `konten.ungeklaert` (Payee = Gegenpartei, Text = die ersten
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
| `ust_satz` | optional | statt `vorsteuer`: `19` oder `7`, aufgeteilt nach Kontoart – `Income:…` mit Umsatzsteuer, sonst mit Vorsteuer |
| `meta` | optional | Tabelle `{ schluessel = "Vorlage" }` mit festen Metadaten |
| `meta_regex` | optional | Tabelle `{ schluessel = 'regex' }`: Wert = erste Gruppe (sonst ganzer Treffer); passt der Ausdruck nicht, entfällt das Metadatum |
| `beleg_noetig` | optional | `false`: Buchungen dieser Regel brauchen keinen Beleg (Bankentgelte, USt-Erstattungen, Beiträge) |

Platzhalter in Vorlagen: `{monat}` (MM/JJJJ des Buchungsdatums), `{gegenpartei}`,
`{zweck}` (die ersten 80 Zeichen des Banktextes), `{1}` … `{9}` (Gruppen aus `regex`),
`{finanzamt}`, `{firma}`, `{konten.bank}`, `{konten.vorsteuer_19}`, `{konten.ust_19}`, `{konten.ust_forderung}`,
`{konten.ust_verbindlichkeit}`, `{konten.ungeklaert}`; `{{` und `}}` für geschweifte Klammern. Metadaten erscheinen in der Buchung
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

## Versionierung mit git

Liegt das Datenverzeichnis in einem git-Repository, hält Belegbar jede Änderung fest:

- **Ein Schreibvorgang = genau ein Commit** mit genau den Dateien, die er geschrieben hat (nie
  `git add -A`), z. B. `Import Kontoauszug 2026-07 (3 Buchungen)`, `Import 3 Kontoauszüge 2026-01 bis
  2026-03 (41 Buchungen)` oder `UStVA Q4/2026 verbucht (Kz 66: 12,48 €)`, jeweils mit dem Trailer
  `Belegbar-Version: <version>`. Andere geänderte oder vorgemerkte Dateien bleiben unberührt.
- **Keine überschriebenen Handarbeiten**: hat eine der Zieldateien nicht committete Änderungen, bricht
  Belegbar vor dem Schreiben mit einer Meldung ab.
- **Alles oder nichts**: schlägt der Commit fehl (z. B. Signieren unmöglich), stellt Belegbar die geschriebenen
  Dateien wieder her, nimmt sie aus dem Index und meldet den Fehler; ein erneuter Versuch schreibt vollständig.
- **Nur auf einem Branch**: bei detached HEAD verweigert Belegbar Schreiben und `sync` (auch ohne
  `[git] branch`); `git status`, `pruefen` und die Oberfläche warnen.
- Standardmäßig ruft Belegbar das **`git` des Systems** auf (`[git] backend = "cli"`). Damit gelten die
  eigenen Einstellungen – insbesondere signierte Commits (`git config commit.gpgsign true`, `gpg.format ssh`,
  `user.signingkey …`) – und jeder Git-Host über SSH oder HTTPS. Fehlt git, meldet Belegbar das; abschalten
  mit `[git] aktiv = false` oder einmalig mit `--kein-commit`.
- Alternativ **eingebaut** (`[git] backend = "libgit2"`, Standard auf Android): libgit2 mit libssh2 und
  OpenSSL, mitkompiliert. SSH mit `deploy_key` (sonst ssh-agent bzw. `~/.ssh/id_ed25519`), Host-Prüfung
  gegen `known_hosts`. Mit `signieren = true` signiert Belegbar die Commits selbst im SSH-Format
  (`sshsig`, Namensraum `git`, wie `gpg.format = ssh`); GitHub/GitLab zeigen sie als verifiziert, sobald der
  öffentliche Schlüssel dort als *Signing Key* eingetragen ist. Im Verlauf: `G` = gültig und Schlüssel
  bekannt (eigener Signaturschlüssel oder `gpg.ssh.allowedSignersFile`), `U` = gültig, Schlüssel unbekannt,
  `B` = ungültig, `E` = nicht prüfbar (z. B. OpenPGP). Beide Umsetzungen bestehen dieselben Tests.
- Mit `[git] auto_push = true` wird nach jedem Commit gepusht. Schlägt der Push fehl, bleibt der Commit
  erhalten; die Antwort enthält `push_fehler` (später `belegbar sync`).
- Mit `[git] deploy_key = "~/.ssh/buchhaltung_deploy"` laufen fetch und push mit
  `GIT_SSH_COMMAND="ssh -i <schlüssel> -o IdentitiesOnly=yes"` – praktisch für einen Deploy-Key mit
  Schreibrecht nur auf dieses Repository.

`belegbar sync` holt den Stand des Remotes (`git fetch`) und gleicht ab: ist nur das Remote weiter →
fast-forward; ist nur lokal weiter → push; haben beide neue Commits → Rebase der lokalen Commits und
push. Bei Konflikten wird der Rebase abgebrochen und die betroffenen Dateien werden genannt – Belegbar
löst Konflikte nie automatisch. Nach übernommenen Commits wird das Journal neu geprüft. Mit libgit2 ist
der „Rebase" ein Nachspielen der lokalen Commits per 3-Wege-Cherry-Pick im Speicher (Merge-Commits und
leer gewordene Commits entfallen wie bei `git rebase`); Arbeitskopie und Branch werden erst umgestellt,
wenn alle Commits konfliktfrei übertragen sind – sonst bleibt alles unverändert und die Konflikt-Dateien
werden gemeldet.

`belegbar git status` zeigt Branch, Remote (ohne Zugangsdaten), ↑ahead/↓behind (Stand des letzten fetch),
geänderte Dateien und den letzten Commit mit Signaturstatus; `belegbar verlauf -n 20` die letzten Commits
mit Autor, Signatur (`%G?`) und Dateien. In der Oberfläche: Anzeige in der Seitenleiste, Knopf
„Synchronisieren" und die Seite „Verlauf".

## MCP (Claude & Co.)

Belegbar bietet dieselben MCP-Werkzeuge auf zwei Wegen an:

**stdio** (empfohlen für Claude Code; der Client startet Belegbar selbst, kein Server nötig):

```sh
claude mcp add belegbar -- belegbar --daten /pfad/zum/datenverzeichnis mcp
```

`belegbar mcp` spricht JSON-RPC 2.0, eine Nachricht je Zeile auf stdin/stdout; Meldungen gehen nach
stderr. Das Datenverzeichnis wird wie sonst bestimmt (`--daten`, `BELEGBAR_DATEN`, Suche).

**HTTP**: `belegbar serve` stellt unter `http://127.0.0.1:7337/mcp` einen MCP-Server (Streamable HTTP,
zustandslos) bereit:

```sh
claude mcp add --transport http belegbar http://127.0.0.1:7337/mcp
# mit Zugriffstoken (belegbar serve --token …):
claude mcp add --transport http belegbar http://127.0.0.1:7337/mcp --header "Authorization: Bearer <token>"
```

Protokollversionen `2025-06-18` und `2025-03-26`. Ein `MCP-Protocol-Version`-Header muss eine davon nennen
(sonst 400), `POST /mcp` verlangt `Accept` mit `application/json` (oder `*/*`, sonst 406). JSON-RPC-Batches nur
mit 2025-03-26 (auch ohne Header, wie die Spezifikation es vorsieht; stdio: laut `initialize`), nie mit
`initialize`; jede Nachricht braucht `"jsonrpc": "2.0"` und eine `id` vom Typ String oder Zahl (sonst -32600).

### Zugriffsschutz

Der Server lauscht nur auf `127.0.0.1` und prüft bei **jeder** Anfrage – API, MCP, `/belege` und Oberfläche –,
dass `Host` und `Origin` auf localhost zeigen (gegen DNS-Rebinding). Andere Programme auf demselben Rechner
können API und MCP von `belegbar serve` aber standardmäßig nutzen. Mit `--token <token>` (oder
`BELEGBAR_TOKEN`; `--token auto` erzeugt eins und gibt es aus) verlangen `/api` und `/mcp`
`Authorization: Bearer <token>` (sonst 401). Die Oberfläche bekommt das Token als
`<meta name="belegbar-token">` in der ausgelieferten `index.html` – eine fremde Webseite kann es wegen der
Same-Origin-Policy nicht lesen. Die **App** erzeugt beim ersten Start immer ein Token (gespeichert in ihren
Einstellungen); „Einstellungen" zeigt den MCP-Befehl samt Header. `belegbar mcp` (stdio) braucht kein Token.
Ein Token in `belegbar.toml` gibt es bewusst nicht – die Datei ist versioniert.

Werkzeuge: `status`, `buchungen`, `salden`, `ustva`, `import_vorschau`, `belege_offen`, `git_status`, `verlauf` (lesend) sowie
`ustva_buchen`, `importieren`, `beleg_hinzufuegen`, `beleg_zuordnen`, `buchung_klaeren`, `auslage_buchen` (schreiben ins Journal und committen; Ergebnis mit `commit` und ggf. `push_fehler`) und
`sync` (git: holt, rebased und pusht). Die Anleitung des Servers nennt die Firma und die Konten aus
`belegbar.toml` und dass jede Änderung ein git-Commit wird. `buchung_klaeren` nur mit `buchung` liefert Konten und
Vorschläge, ohne zu schreiben; mit `nur_pruefen` eine Vorschau. `beleg_zuordnen` nimmt dieselben Angaben als `klaerung`.

## PDF-Text ohne poppler

Der FYRST-Import braucht den Text im Layout von `pdftotext -layout`. Ist poppler nicht installiert (z. B.
auf Android), nimmt Belegbar die eingebaute Extraktion in reinem Rust (`crates/import/src/pdftext.rs`,
auf Basis von `pdf-extract`): Glyphen nach Grundlinie zu Zeilen, Lücken bis 1 em als Leerzeichen, größere
als Spaltenabstand (mindestens zwei Leerzeichen), gedrehter Text (die senkrechte Fußzeile der Auszüge)
nach seiner Oberkante einsortiert wie bei pdftotext. Erzwingen mit `BELEGBAR_PDFTEXT=intern` bzw.
`BELEGBAR_PDFTEXT=pdftotext`. Vergleich beider Wege an eigenen Auszügen (Datum, Beträge, Texte, Salden):

```sh
cargo run -p belegbar-import --example pdftext_vergleich -- ~/Buchhaltung/belege/bank/2026
```

## Sprache

Die Oberfläche gibt es auf Deutsch (Standard, unabhängig von der Systemsprache) und Englisch. Umschalten: „Einstellungen" →
„Sprache / Language", in der App auch schon bei der Einrichtung und auf dem Sperrbildschirm. Die Wahl wirkt sofort und gilt
nur für dieses Gerät: Die App merkt sie sich in ihrer `einstellungen.json`, der Browser im `localStorage`. In den Daten steht
sie nicht.

- **Immer deutsch** bleibt, was in die Bücher geht (Journal, `klaerungen.toml`, Commit-Nachrichten, Konten), dazu
  Kommandozeile und MCP.
- **Beträge** liest jede Sprache auf ihre Art: „1.234,56" auf Deutsch, „1,234.56" auf Englisch. Was nicht eindeutig ist, wird
  abgelehnt; unter dem Feld steht der gelesene Wert. Die Werte zum Kopieren für ELSTER sind immer deutsch formatiert.
- **REST-API**: Der Kopf `X-Belegbar-Sprache: en` liefert die Meldungen (`fehler`, `hinweise`, `warnungen`, `gruende`, …) auf
  Englisch, ohne ihn sind sie deutsch. Feldnamen, Werte und Statuscodes sind in beiden Sprachen gleich.

*The user interface is available in English: Einstellungen (the last menu item) → "Sprache / Language" → English.*

## App (Desktop und Android)

`crates/app` ist eine Tauri-2-App („Belegbar", `dev.belegbar.app`). Sie startet den bekannten Server
eingebettet auf `127.0.0.1` und zeigt dieselbe Oberfläche aus `web/` (in das Programm eingebettet). Auf dem
Desktop lauscht sie auf Port 7347 (belegt → zufällig); solange die App läuft, ist also auch der
MCP-Endpunkt `http://127.0.0.1:7347/mcp` erreichbar (Adresse unter „Einstellungen"). API und MCP der App
verlangen immer ein [Zugriffstoken](#zugriffsschutz); „Einstellungen" zeigt den MCP-Befehl mit dem Header.

Beim ersten Start fragt die App nach dem Datenverzeichnis:

- **Repository klonen** (jeder Git-Host über SSH): Die App erzeugt einen ed25519-Schlüssel im
  App-Verzeichnis und zeigt den öffentlichen Teil zum Kopieren – bei GitHub/GitLab/Gitea als Deploy-Key mit
  Schreibzugriff eintragen, dann die SSH-Adresse angeben. Der Klon landet im App-Verzeichnis; die App
  schreibt `.git/belegbar-lokal.toml` (Deploy-Key, known_hosts, `auto_push = true`, optional Signieren und
  Autor).
- **Vorhandenen Ordner wählen** (nur Desktop): z. B. eine bestehende Arbeitskopie; dann gelten die eigenen
  git-Einstellungen.

Unter „Einstellungen": Datenverzeichnis, Remote, git-Umsetzung, Fingerabdruck und öffentlicher Schlüssel,
Signieren/Auto-Push, Wechseln bzw. Löschen der lokalen Kopie, MCP-Adresse. Die zusätzlichen Endpunkte der
App liegen unter `/api/app/*` (`zustand`, `schluessel`, `klonen`, `ordner`, `git`, `sprache`, `zuruecksetzen`; auf Android
auch `scannen`, `bilder`, `geteilt`, `pdf`, `entsperren`, `sperren`, `geraet`).
Ein leeres Repository kann die App (noch) nicht anlegen – das Datenverzeichnis zuerst am Rechner einrichten.

Desktop (macOS) bauen:

```sh
cargo install tauri-cli --locked --version "^2"
(cd web && npm install && npm run build)
cd crates/app
cargo tauri build --debug --bundles app      # → target/debug/bundle/macos/Belegbar.app
cargo tauri build --bundles app,dmg          # Release (dmg braucht eine grafische Sitzung)
```

## Android

Zusätzliche Funktionen der Android-App:

- **Scannen**: Dokumentscanner von ML Kit (mehrere Seiten, PDF) direkt in den Eingang. Er ist Teil der
  Google-Play-Dienste und wird beim ersten Mal geladen; gelingt das nicht, macht die Kamera-App ein Foto.
- **Texterkennung** auf gescannten, gewählten und geteilten Belegen: schlägt Datum, Betrag, Lieferant,
  Rechnungsnummer und Umsatzsteuer vor – bitte prüfen. Daten aus E-Rechnungen haben Vorrang.
- **Teilen an Belegbar**: PDF, Bilder und XML aus E-Mail, Dateien oder Fotos in den Eingang.
- **App-Sperre** (Einstellungen, Standard aus): Öffnen nur mit Fingerabdruck, Gesicht oder Gerätesperre; sperrt
  nach einer Minute im Hintergrund. Gesperrt beantwortet auch der eingebettete Server keine Anfragen. Die Dateien
  sind dadurch nicht zusätzlich verschlüsselt.
- **Erinnerungen an Fristen** (Einstellungen, Standard aus): Benachrichtigung am Erinnerungstag und am Tag der
  Frist, ab 9 Uhr (Android kann sie um bis zu eine Stunde verschieben).

**Datenschutz:** Bilder und erkannter Text bleiben auf dem Gerät. ML Kit selbst übermittelt aber laut Google
[Nutzungs- und Leistungsdaten](https://developers.google.com/ml-kit/terms) (keine Bilder, kein Text) an Google,
sobald Scanner oder Texterkennung benutzt werden. Deshalb fragt die App vor der ersten Benutzung; ohne Zustimmung wird
ML Kit nicht gestartet, und „Scannen" öffnet die Kamera-App. Das Google-Backup von Android ist für die App abgeschaltet.

### Bauen

Voraussetzungen: Android-SDK mit NDK (getestet mit NDK 29, Plattform 36), JDK 17, die Rust-Ziele und
tauri-cli:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
cargo install tauri-cli --locked --version "^2"
```

Bauen (Debug-APK für arm64, mit `~/.android/debug.keystore` signiert) – das Skript setzt `JAVA_HOME`,
`ANDROID_HOME` und `NDK_HOME` (Standard: Homebrew-Pfade), baut die Oberfläche und die APK:

```sh
scripts/android-build.sh                     # → crates/app/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
ZIELE="aarch64 x86_64" scripts/android-build.sh
scripts/android-build.sh --install           # zusätzlich per adb installieren und starten
```

Von Hand (entspricht dem Skript):

```sh
export JAVA_HOME=/opt/homebrew/opt/openjdk@17
export ANDROID_HOME=/opt/homebrew/share/android-commandlinetools
export NDK_HOME=$ANDROID_HOME/ndk/29.0.14206865
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
# openssl-src braucht llvm-ranlib (NDK ≥ r23 hat kein aarch64-linux-android-ranlib mehr)
export RANLIB_aarch64_linux_android=$(ls $NDK_HOME/toolchains/llvm/prebuilt/*/bin/llvm-ranlib)
(cd web && npm run build)
cd crates/app && cargo tauri android build --debug --apk --ci --target aarch64
adb install -r gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
adb shell am start -n dev.belegbar.app/.MainActivity
```

Im Emulator (ohne Fenster):

```sh
avdmanager create avd -n belegbar_test -k "system-images;android-35;google_apis;arm64-v8a" -d pixel_6
emulator -avd belegbar_test -no-window -no-audio -no-snapshot &
adb wait-for-device && adb install -r <apk> && adb shell am start -n dev.belegbar.app/.MainActivity
adb exec-out screencap -p > belegbar.png
```

Hinweise: Das Android-Projekt liegt in `crates/app/gen/android` (von `cargo tauri android init` erzeugt,
angepasst: `compileSdk`/`targetSdk` 36, `res/xml/network_security_config.xml`, die Klartext-HTTP nur für
`127.0.0.1` erlaubt, `NativPlugin.kt` mit Scanner, Texterkennung und Teilen, und die Keep-Regeln für ML Kit in
`proguard-rules.pro` – ohne sie fällt die Texterkennung nur im Release-Build aus). Auf Android gibt es weder `git` noch `pdftotext`: git läuft über libgit2, PDFs über
die eingebaute Extraktion. Kontoauszüge wählt man im Import über die Dateiauswahl von Android.

## REST-API

`GET /api/status`, `GET /api/konfig`, `GET /api/buchungen?jahr=&monat=&suche=`,
`GET /api/salden?datum=JJJJ-MM-TT`, `GET /api/ustva/<jahr>/<quartal>`,
`POST /api/ustva/<jahr>/<quartal>/buchen` (Abschluss bzw. Korrektur), `POST /api/import` (multipart, Felder
`datei` oder `pdf`, optional `force=true`; bei einer einzelnen Datei auch `zuordnung` (JSON wie `[[import.csv]]`), `schlusssaldo` oder
`ohne_saldo=true`, `auszug_pdf`; Antwort `{importiert: [{datei, beleg, monat, buchungen, offen, uebersprungen, format, doppelt, ohne_saldo,
hinweise}], commit, push_fehler?}`), `POST /api/import/vorschau` (dieselben Felder und `lesen` = `{trennzeichen, zeichensatz, kopfzeile}`; schreibt nichts), `GET /api/git` (Status oder
`{aktiv: false, grund}`), `POST /api/git/sync`, `GET /api/verlauf?n=20`, `GET /api/belege` (Eingang mit
Vorschlägen, Buchungen ohne Beleg), `POST /api/belege` (multipart: `datei`, bei einer Datei auch `datum`, `betrag`,
…), `POST /api/belege/zuordnen` (`{datei, buchung, klaerung?}`), `POST /api/belege/loesen` (`{datei}`),
`POST /api/belege/aendern` (`{datei, angaben, ignorieren}`), `POST /api/auslagen` (multipart: `datei` oder
`eingang`, dazu `datum`, `betrag`, `lieferant`, `text`, `konto`, `ust_satz`), `GET /api/aufwandskonten`,
`GET /api/buchungen/klaeren?buchung=&beleg=` (Konten, Vorschläge, Vorbelegung), `POST /api/buchungen/klaeren`
(`buchung` und genau eines von `konto`, `neues_konto: {name, skr04?}`, `bestaetigen`, `zuruecksetzen`; optional `ust_satz`,
`text`, `immer`, `muster`, `auch: [schlüssel]`, `nachtrag_ok`, `beleg` zum Zuordnen im selben Commit, `nur_pruefen` für die Vorschau). Die Antworten von Import und
UStVA-Buchung enthalten `commit` (`{hash, nachricht}` oder `null`) und bei fehlgeschlagenem Auto-Push
`push_fehler`. Belege unter `/belege/…`. Zugriff nur von localhost (Origin-/Host-Prüfung für alle Pfade);
mit Token zusätzlich `Authorization: Bearer` für `/api` und `/mcp`. XML-Belege werden nur als Text ausgeliefert. `GET /api/status` enthält `warnungen`
(z. B. UStVA-Nachträge), `ohne_beleg`, `belege_offen` und `fristen`, `GET /api/git` bei detached HEAD `warnung`.

## Entwicklung

```sh
cargo test                        # nutzt die erfundenen Daten in testdaten/ und temporäre git-Repositories
cd web && npm run dev             # Vite-Dev-Server, Proxy auf BELEGBAR_BACKEND (Standard :7337)
cd web && npm test                # Beträge je Sprache, Texte, gespeicherte Sprache
```

Aufbau: `crates/core` (Parser, Prüfungen, UStVA, Konfiguration, git mit den Umsetzungen cli und libgit2,
SSH-Schlüssel und -Signaturen), `crates/import` (Kontoauszug-Parser für PDF, CAMT.053, MT940 und CSV, Abgleich mit dem Journal, PDF-Text, Regeln, Ausgabe,
E-Rechnungen, Auswertung von Belegtext),
`crates/server` (axum, REST, MCP über HTTP und stdio), `crates/cli` (Programm `belegbar`), `crates/app`
(Tauri-App für Desktop und Android), `web/` (Oberfläche).

Texte der Oberfläche stehen in `web/src/sprache/de.ts` und `en.ts`; fehlt in einer Datei ein Schlüssel, scheitert
`npm run build`. Meldungen des Servers entstehen mit `t!("deutsch", "englisch")` (`crates/core/src/sprache.rs`, dort auch die
Liste der englischen Begriffe).

Die git-Integrationstests (`crates/server/tests/git.rs`, `belege.rs`, `klaeren.rs`) laufen je einmal mit dem git-Programm (`cli::…`)
und mit libgit2 (`libgit2::…`).

## Lizenz

Lizenziert unter der [MIT-Lizenz](LICENSE).

Das Journalformat ist mit [Beancount](https://github.com/beancount/beancount) kompatibel; Belegbar enthält aber keinen Beancount-Code und ist davon unabhängig.
