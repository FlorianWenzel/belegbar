# Belegbar

*Belegbar is a small, local bookkeeping tool for a single German company (GmbH/UG). It imports bank
statements (PDF), assigns bookings with configurable rules, checks the journal against the statement
balances, computes the quarterly VAT return (UStVA) and offers a web UI, a REST API and an MCP server
(stdio and HTTP) for AI assistants. The journal is plain text in a Beancount-compatible format; code and
company data live in separate directories. If the data directory is a git repository, every change is
recorded as exactly one (optionally signed) commit.* — [belegbar.dev](https://belegbar.dev)

## Funktionen

- **Import von Kontoauszügen** (PDF, derzeit FYRST; per `pdftotext`, ohne poppler mit eingebauter
  Textextraktion): jeder Auszug wird gegen alten und neuen Saldo geprüft und als Monatsdatei
  `journal/<jahr>/<jahr>-<monat>.beancount` geschrieben (ein weiterer Auszug desselben Monats als
  `<jahr>-<monat>-b.beancount`, siehe [Import](#import-mehrere-auszüge-und-jahreszahlen)).
- **Buchungsregeln** in `belegbar.toml`: Gegenkonto, Payee, Buchungstext, 19 % Vorsteuer-Aufteilung und
  Metadaten (z. B. Rechnungsnummern) – ohne Code zu ändern. Nicht erkannte Umsätze landen mit `!` auf
  einem Sammelkonto.
- **Prüfen**: Soll = Haben, eröffnete Konten, Salden laut Kontoauszug, vorhandene Belege, offene Posten.
- **Salden** zu einem Stichtag, mit SKR04-Nummern aus dem Kontenplan.
- **UStVA** (vierteljährlich): Kz 81/86 (Umsätze 19 %/7 %), Kz 66 (Vorsteuer), Kz 83 und die
  Abschlussbuchung aller Steuerkonten gegen Forderung bzw. Verbindlichkeit beim Finanzamt; Korrektur bei
  Nachträgen (siehe [UStVA](#ustva)).
- **git-Versionierung**: jede Änderung durch Belegbar (Import, UStVA-Buchung) ist genau ein Commit mit
  genau den betroffenen Dateien – über das `git` des Systems, also auch SSH-signiert, wenn git so
  eingerichtet ist (Nachvollziehbarkeit nach GoBD). Dazu `sync`, Status und Verlauf.
- **Web-Oberfläche** (Vue 3 + PrimeVue), **REST-API** und **MCP-Server** (stdio über `belegbar mcp` oder
  HTTP unter `/mcp`), nur lokal, optional mit Zugriffstoken.
- **App für Desktop und Android** (Tauri 2): dieselbe Oberfläche, Einrichtung per SSH-Deploy-Key, git
  auch ohne installiertes git (libgit2) und mit SSH-signierten Commits.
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
Was Beancount ablehnen würde, lehnt auch Belegbar ab: Kontobestandteile müssen mit Großbuchstabe oder Ziffer
beginnen (`Assets:Bank`, nicht `Assets:bank`), Beträge sind einfache Dezimalzahlen (`1000.00`, kein `1_000`,
`1e3` oder `1,000`), jedes Konto wird nur einmal eröffnet, und geschützte Leerzeichen (U+00A0) außerhalb von
Strings sind ein Fehler.

## Import: mehrere Auszüge und Jahreszahlen

Der Dateiname richtet sich nach dem Monat des Auszugsendes. Welcher Auszug in einer Monatsdatei steht,
erkennt Belegbar am Zeitraum in ihrer Kopfzeile (`; FYRST-Kontoauszug 01.03.2026–15.03.2026`):

- derselbe Auszug (gleicher Zeitraum) → übersprungen; mit `--force` werden Monatsdatei **und** PDF ersetzt;
- ein anderer Auszug desselben Monats → `journal/<jahr>/<jahr>-<monat>-b.beancount` (dann `-c`, …), PDF als
  `belege/bank/<jahr>/Kontoauszug_<von>_bis_<bis>_FYRST.pdf`; `include "journal/*/[0-9]*.beancount"` erfasst
  auch diese Dateien;
- ein Zeitraum, der sich mit einem schon importierten Auszug überschneidet → Fehler (sonst stünden
  Buchungen doppelt im Journal).

Das Jahr einer Buchung steht in der Zeile unter der Buchung; fehlt sie, leitet Belegbar es aus dem
Auszugszeitraum ab (auch über den Jahreswechsel). Buchungen außerhalb von [Beginn − 7 Tage, Ende] des
Zeitraums sind ein Fehler.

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

Werkzeuge: `status`, `buchungen`, `salden`, `ustva`, `git_status`, `verlauf` (lesend) sowie `ustva_buchen`,
`importieren` (schreiben ins Journal und committen; Ergebnis mit `commit` und ggf. `push_fehler`) und
`sync` (git: holt, rebased und pusht). Die Anleitung des Servers nennt die Firma und die Konten aus
`belegbar.toml` und dass jede Änderung ein git-Commit wird.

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
App liegen unter `/api/app/*` (`zustand`, `schluessel`, `klonen`, `ordner`, `git`, `zuruecksetzen`).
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
angepasst: `compileSdk`/`targetSdk` 36 und `res/xml/network_security_config.xml`, die Klartext-HTTP nur für
`127.0.0.1` erlaubt). Auf Android gibt es weder `git` noch `pdftotext`: git läuft über libgit2, PDFs über
die eingebaute Extraktion. Kontoauszüge wählt man im Import über die Dateiauswahl von Android.

## REST-API

`GET /api/status`, `GET /api/konfig`, `GET /api/buchungen?jahr=&monat=&suche=`,
`GET /api/salden?datum=JJJJ-MM-TT`, `GET /api/ustva/<jahr>/<quartal>`,
`POST /api/ustva/<jahr>/<quartal>/buchen` (Abschluss bzw. Korrektur), `POST /api/import` (multipart, Felder
`pdf`, optional `force=true`; Antwort `{importiert: [{datei, beleg, monat, buchungen, offen, uebersprungen}],
commit, push_fehler?}`), `GET /api/git` (Status oder
`{aktiv: false, grund}`), `POST /api/git/sync`, `GET /api/verlauf?n=20`. Die Antworten von Import und
UStVA-Buchung enthalten `commit` (`{hash, nachricht}` oder `null`) und bei fehlgeschlagenem Auto-Push
`push_fehler`. Belege unter `/belege/…`. Zugriff nur von localhost (Origin-/Host-Prüfung für alle Pfade);
mit Token zusätzlich `Authorization: Bearer` für `/api` und `/mcp`. `GET /api/status` enthält `warnungen`
(z. B. UStVA-Nachträge), `GET /api/git` bei detached HEAD `warnung`.

## Entwicklung

```sh
cargo test                        # nutzt die erfundenen Daten in testdaten/ und temporäre git-Repositories
cd web && npm run dev             # Vite-Dev-Server, Proxy auf BELEGBAR_BACKEND (Standard :7337)
```

Aufbau: `crates/core` (Parser, Prüfungen, UStVA, Konfiguration, git mit den Umsetzungen cli und libgit2,
SSH-Schlüssel und -Signaturen), `crates/import` (Kontoauszug-Parser, PDF-Text, Regeln, Ausgabe),
`crates/server` (axum, REST, MCP über HTTP und stdio), `crates/cli` (Programm `belegbar`), `crates/app`
(Tauri-App für Desktop und Android), `web/` (Oberfläche).

Die git-Integrationstests (`crates/server/tests/git.rs`) laufen je einmal mit dem git-Programm (`cli::…`)
und mit libgit2 (`libgit2::…`).

## Lizenz

Lizenziert unter der [MIT-Lizenz](LICENSE).

Das Journalformat ist mit [Beancount](https://github.com/beancount/beancount) kompatibel; Belegbar enthält aber keinen Beancount-Code und ist davon unabhängig.
