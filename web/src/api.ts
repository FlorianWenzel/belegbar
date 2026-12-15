// Typed client for the Belegbar backend (`belegbar serve`, default http://127.0.0.1:7337).
// Decimals are transported as strings ("617.64"), dates as "YYYY-MM-DD".
// Messages (`fehler`, `hinweise`, …) come in the language named in the request header X-Belegbar-Sprache.
import { sprache, t, type Sprache } from './sprache/index.ts'

export type Dezimal = string
export type Datum = string

export interface StatusFehler {
  datei: string
  zeile: number
  meldung: string
}

/** booking without a purpose yet ("Ungeklärt") */
export interface OffenerPosten {
  /** key of the booking */
  buchung: string
  datum: Datum
  payee: string
  text: string
  betrag: Dezimal
  /** already on a proper account, only needs to be confirmed */
  bestaetigbar: boolean
  /** can be clarified in the dialog */
  klaerbar: boolean
}

/** Company data from belegbar.toml */
export interface Firma {
  name: string
  /** short name for the UI (falls back to name) */
  kurzname: string
  rechtsform: string | null
  finanzamt: string
}

/** Account roles from belegbar.toml */
export interface Konten {
  bank: string
  vorsteuer_19: string
  vorsteuer_7?: string
  ust_19: string
  ust_7?: string
  ust_forderung: string
  ust_verbindlichkeit: string
  ungeklaert: string
  gesellschafter_verrechnung: string
}

export interface Status {
  firma: Firma
  konten: Konten
  buchungen: number
  saldenpruefungen: number
  fehler: StatusFehler[]
  offen: OffenerPosten[]
  /** warnings that are not journal errors, e.g. VAT booked after the quarter was closed */
  warnungen: string[]
  /** expense bookings without a linked receipt */
  ohne_beleg: number
  /** open receipts in the inbox */
  belege_offen: number
  fristen: Frist[]
}

export interface Frist {
  datum: Datum
  titel: string
  art: 'ustva' | 'eigene'
  erinnerung: Datum
  /** days until the deadline (negative: overdue) */
  tage: number
}

export interface Posting {
  konto: string
  betrag: Dezimal
}

export type Flag = 'ok' | 'pruefen'

export interface Buchung {
  datum: Datum
  flag: Flag
  /** flag `!` or on the collecting account */
  ungeklaert: boolean
  bestaetigbar: boolean
  /** purpose can be set or changed in the dialog */
  klaerbar: boolean
  payee: string
  text: string
  meta: Record<string, string>
  postings: Posting[]
  /** bank statement */
  beleg_url: string | null
  /** stable key of the booking */
  schluessel: string
  /** linked invoices/receipts */
  belege: { datei: string; url: string | null }[]
  datei: string
  zeile: number
}

export interface KontoSaldo {
  konto: string
  skr04: string
  name: string
  saldo: Dezimal
}

export interface Salden {
  datum: Datum
  konten: KontoSaldo[]
  summe: Dezimal
}

export interface UStVA {
  jahr: number
  quartal: number
  von: Datum
  bis: Datum
  /** Bemessungsgrundlage 19 % (net revenue on accounts with `ust: "19"`) */
  kz81: Dezimal
  /** booked output VAT 19 % */
  ust81: Dezimal
  /** Bemessungsgrundlage 7 % */
  kz86: Dezimal
  /** booked output VAT 7 % */
  ust86: Dezimal
  /** Vorsteuer (19 % and 7 %) */
  kz66: Dezimal
  /** Verbleibende Vorauszahlung (negativ = Erstattung) */
  kz83: Dezimal
  /** due date (moved to the next working day) */
  frist: Datum | null
  gebucht: boolean
  /** change of Kz 83 booked after the closing entry, not yet closed (0 if none) */
  nachtrag: Dezimal
  /** number of correction entries already booked */
  korrekturen: number
  /** plausibility hints */
  hinweise: string[]
}

export interface ImportErgebnis {
  /** journal file, e.g. "journal/2026/2026-07.beancount" (a second statement of a month: "…-b.beancount") */
  datei: string
  /** stored original file */
  beleg: string
  /** month of the statement, e.g. "2026-07" */
  monat: string
  buchungen: number
  offen: number
  /** month file existed and was not overwritten (or everything was booked already) */
  uebersprungen: boolean
  format: ImportFormat
  /** transactions of the file that were already in the journal */
  doppelt: number
  /** imported without a balance: not checked against one */
  ohne_saldo: boolean
  hinweise: string[]
}

export type ImportFormat = 'pdf' | 'camt' | 'mt940' | 'csv'

/** How to read the CSV file of a bank; `[[import.csv]]` in belegbar.toml. Columns are named as in the header row. */
export interface CsvFormat {
  name: string
  kopf: string[]
  trennzeichen: string
  zeichensatz: 'utf-8' | 'windows-1252' | 'utf-16'
  datumsformat: 'TT.MM.JJJJ' | 'JJJJ-MM-TT' | 'TT/MM/JJJJ' | 'MM/TT/JJJJ' | 'JJJJMMTT'
  dezimal: 'komma' | 'punkt'
  datum: string
  valuta?: string
  betrag?: string
  soll?: string
  haben?: string
  soll_haben?: string
  saldo?: string
  gegenpartei?: string
  zahler?: string
  empfaenger?: string
  zweck?: string[]
  vorgang?: string
  referenz?: string
  waehrung?: string
  status?: string
  konto?: string
}

/** Overrides for guessing the layout of a CSV file */
export interface CsvLeseart {
  trennzeichen?: string
  zeichensatz?: CsvFormat['zeichensatz']
  /** line number of the header row */
  kopfzeile?: number
}

/** What an import would do; nothing is written */
export interface ImportVorschau {
  format: ImportFormat
  experimentell: boolean
  csv: {
    format: CsvFormat
    kopfzeile: number
    spalten: string[]
    /** lines above the header row */
    vorspann: string[]
    beispiel: string[][]
    datum_mehrdeutig: boolean
    /** mapping is already saved */
    bekannt: boolean
  } | null
  saldo_fehlt: boolean
  konto: string | null
  von: Datum | null
  bis: Datum | null
  anzahl: number
  eingaenge: Dezimal
  ausgaenge: Dezimal
  alter_saldo: Dezimal | null
  neuer_saldo: Dezimal | null
  umsaetze: { datum: Datum; betrag: Dezimal; gegenpartei: string; text: string }[]
  doppelt: number
  fehler: string | null
  hinweise: string[]
}

export interface ImportAngaben {
  force?: boolean
  zuordnung?: CsvFormat
  lesen?: CsvLeseart
  schlusssaldo?: Dezimal
  ohne_saldo?: boolean
  auszug_pdf?: File
}

/** The git commit a write operation created (null: git inactive or nothing to commit) */
export interface Commit {
  hash: string
  nachricht: string
}

export interface Versioniert {
  commit: Commit | null
  /** auto_push failed; the commit is kept locally */
  push_fehler?: string
}

export interface ImportAntwort extends Versioniert {
  importiert: ImportErgebnis[]
}

export type UStVAGebucht = UStVA & Versioniert

export interface CommitInfo {
  hash: string
  kurz: string
  /** ISO 8601 author date */
  datum: string
  autor: string
  email: string
  betreff: string
  /** git %G?: G good, U good/unknown trust, N unsigned, B bad, E cannot check, X/Y expired, R revoked */
  signatur: string
  signiert: boolean
  signatur_gueltig: boolean
  dateien: string[]
}

export interface GitStatus {
  aktiv: boolean
  /** git implementation: system git program or built-in libgit2 */
  backend?: 'cli' | 'libgit2'
  /** why git is inactive */
  grund?: string
  branch?: string
  remote?: string
  remote_url?: string
  /** relative to the last fetch */
  ahead?: number
  behind?: number
  letzter_fetch?: string
  geaendert?: string[]
  letzter_commit?: CommitInfo
  auto_push?: boolean
  /** e.g. detached HEAD or wrong branch – writes are refused */
  warnung?: string
}

export interface SyncErgebnis {
  aktion: 'aktuell' | 'vorgespult' | 'gepusht' | 'rebase'
  branch: string
  remote: string
  geholt: number
  gepusht: number
  meldung: string
  /** journal check after pulling commits */
  pruefung?: { buchungen: number; fehler: StatusFehler[] }
}

/** Public part of the app's SSH deploy key */
export interface Schluessel {
  /** OpenSSH line, e.g. "ssh-ed25519 AAAA… belegbar@android" */
  schluessel: string
  /** "SHA256:…" */
  fingerabdruck: string
}

/** State of the desktop/Android app (only present when running inside the app). */
export interface AppZustand {
  app: true
  /** "macos", "android", "linux", "windows" */
  plattform: string
  desktop: boolean
  eingerichtet: boolean
  daten?: string
  /** data directory was cloned by the app (lives in app storage) */
  app_klon: boolean
  /** why the stored data directory could not be opened */
  fehler?: string
  remote_url?: string
  backend?: 'cli' | 'libgit2'
  schluessel?: Schluessel
  signieren: boolean
  auto_push: boolean
  /** MCP endpoint while the app runs */
  mcp_url: string
  /** app lock enabled (Android) */
  sperre: boolean
  /** currently locked: the server refuses everything but the app state */
  gesperrt: boolean
  /** deadline notifications enabled (Android) */
  erinnerungen: boolean
  /** consent to Google ML Kit (Android); missing until the user was asked */
  mlkit?: boolean
  /** language of the app on this device */
  sprache: Sprache
}

export interface KlonAnfrage {
  url: string
  autor_name?: string
  autor_email?: string
  signieren: boolean
}

export type BelegQuelle = 'scan' | 'upload' | 'zugferd' | 'xrechnung' | 'email-share'

/** Editable data of a receipt (sidecar file) */
export interface BelegAngaben {
  datum?: Datum
  betrag?: Dezimal
  waehrung?: string
  lieferant?: string
  rechnungsnummer?: string
  ust_satz?: Dezimal
  ust_betrag?: Dezimal
  notiz?: string
}

export interface Beleg extends BelegAngaben {
  /** e.g. "belege/eingang/2026/2026-03-02_haufe-1a2b3c.pdf" */
  datei: string
  url: string | null
  quelle: BelegQuelle
  erfasst: string
  status: 'offen' | 'zugeordnet' | 'ignoriert'
  original?: string
  /** sidecar exists but cannot be read */
  fehler?: string
}

export interface Vorschlag {
  buchung: string
  datum: Datum
  payee: string
  text: string
  betrag: Dezimal
  ungeklaert: boolean
  /** 0–100 */
  punkte: number
  gruende: string[]
}

export interface BelegImEingang extends Beleg {
  vorschlaege: Vorschlag[]
}

export interface BuchungOhneBeleg {
  buchung: string
  datum: Datum
  payee: string
  text: string
  betrag: Dezimal
  konto: string
  ungeklaert: boolean
  klaerbar: boolean
}

export type UstSatz = '19' | '7' | '0'

export interface KontoWahl {
  konto: string
  name: string
  skr04: string | null
  /** fits the direction (expense/income); others are listed under "Weitere" */
  passend: boolean
  /** income account with a fixed VAT rate */
  ust_fest?: UstSatz
}

export interface KlaerenPosten {
  konto: string
  name: string
  betrag: Dezimal
  steuer: boolean
}

/** Everything the dialog "Wofür war das?" needs */
export interface KlaerenAuskunft {
  buchung: string
  datum: Datum
  payee: string
  text: string
  betrag: Dezimal
  ungeklaert: boolean
  bestaetigbar: boolean
  posten: KlaerenPosten[]
  konto: string | null
  aufgeteilt: boolean
  text_aenderbar: boolean
  ust_satz: UstSatz
  /** null: unknown, so "keine" is preselected */
  ust_quelle: 'beleg' | 'buchung' | null
  beleg: boolean
  konten: KontoWahl[]
  vorschlaege: { konto: string; grund: string }[]
  empfaenger: string | null
  empfaenger_grund?: string
  gleiche: { buchung: string; datum: Datum; text: string; betrag: Dezimal }[]
}

/** exactly one of konto, neues_konto, bestaetigen, zuruecksetzen */
export interface KlaerenAngaben {
  konto?: string
  neues_konto?: { name: string; skr04?: string }
  ust_satz?: UstSatz
  text?: string
  immer?: boolean
  auch?: string[]
  nachtrag_ok?: boolean
  bestaetigen?: boolean
  zuruecksetzen?: boolean
}

export interface KlaerenVorschau {
  buchungen: { buchung: string; datum: Datum; payee: string; text: string; betrag: Dezimal; ungeklaert: boolean; posten: KlaerenPosten[] }[]
  neues_konto?: string
  muster?: string
  /** why "immer so" is not possible; saving is refused */
  immer_fehler?: string
  /** closed VAT quarters affected; saving needs nachtrag_ok */
  nachtrag: string[]
  hinweise: string[]
}

export interface BelegeUebersicht {
  eingang: BelegImEingang[]
  ignoriert: Beleg[]
  ohne_beleg: BuchungOhneBeleg[]
  verwaist: { datei: string; buchung: string }[]
}

export interface BelegeHinzugefuegt extends Versioniert {
  belege: Beleg[]
  doppelt: { name: string; datei: string }[]
  hinweise: string[]
}

export interface Auslage {
  datum: Datum
  betrag: Dezimal
  lieferant: string
  text: string
  konto: string
  ust_satz: string
  rechnungsnummer?: string
}

/** Error thrown for every failed API call. `offline` = server not reachable. */
export class ApiError extends Error {
  readonly status: number
  readonly offline: boolean
  constructor(message: string, status: number, offline = false) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.offline = offline
  }
}


/**
 * Access token of the server (`belegbar serve --token`, always in the app). The server injects it
 * into index.html as `<meta name="belegbar-token">`; a page from another origin cannot read it.
 */
export const token: string | null =
  typeof document !== 'undefined'
    ? (document.querySelector('meta[name="belegbar-token"]')?.getAttribute('content') ?? null)
    : null

function kopfzeilen(extra: HeadersInit | undefined, mitSprache: boolean): Headers {
  const h = new Headers(extra)
  if (mitSprache) h.set('X-Belegbar-Sprache', sprache.value)
  if (!h.has('Accept')) h.set('Accept', 'application/json')
  if (token) h.set('Authorization', `Bearer ${token}`)
  return h
}

async function request<T>(url: string, init?: RequestInit, mitSprache = true): Promise<T> {
  let res: Response
  try {
    res = await fetch(url, { ...init, headers: kopfzeilen(init?.headers, mitSprache) })
  } catch {
    throw new ApiError(t.value.api.offline, 0, true)
  }
  // The Vite proxy answers 502/503/504 when the backend is down.
  if ([502, 503, 504].includes(res.status)) {
    throw new ApiError(t.value.api.offline, res.status, true)
  }
  const text = await res.text()
  let body: unknown = undefined
  if (text) {
    try {
      body = JSON.parse(text)
    } catch {
      // Non-JSON answer, e.g. the SPA index.html because /api is not served.
      if (!res.ok) throw new ApiError(`HTTP ${res.status}: ${text.slice(0, 200)}`, res.status)
      throw new ApiError(t.value.api.keinJson, res.status)
    }
  }
  if (!res.ok) {
    const fehler =
      body && typeof body === 'object' && 'fehler' in body
        ? String((body as { fehler: unknown }).fehler)
        : `HTTP ${res.status}`
    throw new ApiError(fehler, res.status)
  }
  return body as T
}

export const api = {
  status: () => request<Status>('/api/status'),

  buchungen: (jahr: number) => request<Buchung[]>(`/api/buchungen?jahr=${jahr}`),

  /** Balances at the start of `datum`; omit for today. */
  salden: (datum?: Datum) =>
    request<Salden>(datum ? `/api/salden?datum=${encodeURIComponent(datum)}` : '/api/salden'),

  ustva: (jahr: number, quartal: number) => request<UStVA>(`/api/ustva/${jahr}/${quartal}`),

  ustvaBuchen: (jahr: number, quartal: number) =>
    request<UStVAGebucht>(`/api/ustva/${jahr}/${quartal}/buchen`, { method: 'POST' }),

  import: (dateien: File[], a: ImportAngaben = {}) =>
    request<ImportAntwort>('/api/import', { method: 'POST', body: importFormular(dateien, a) }),

  importVorschau: (datei: File, a: ImportAngaben = {}) =>
    request<ImportVorschau>('/api/import/vorschau', { method: 'POST', body: importFormular([datei], a) }),

  belege: () => request<BelegeUebersicht>('/api/belege'),

  belegeHinzufuegen: (dateien: File[]) => {
    const fd = new FormData()
    for (const f of dateien) fd.append('datei', f, f.name)
    return request<BelegeHinzugefuegt>('/api/belege', { method: 'POST', body: fd })
  },

  belegZuordnen: (datei: string, buchung: string) =>
    request<{ beleg: Beleg; hinweis?: string } & Versioniert>('/api/belege/zuordnen', json({ datei, buchung })),

  klaerenAuskunft: (buchung: string, beleg?: string) =>
    request<KlaerenAuskunft>(`/api/buchungen/klaeren?${new URLSearchParams({ buchung, ...(beleg ? { beleg } : {}) })}`),

  klaerenVorschau: (buchung: string, a: KlaerenAngaben, beleg?: string) =>
    request<KlaerenVorschau>('/api/buchungen/klaeren', json({ buchung, beleg, nur_pruefen: true, ...a })),

  /** with `beleg`: also assigns the receipt, in the same commit (the result is then in `klaerung`) */
  klaeren: (buchung: string, a: KlaerenAngaben, beleg?: string) =>
    request<KlaerenVorschau & { klaerung?: KlaerenVorschau; hinweis?: string } & Versioniert>('/api/buchungen/klaeren', json({ buchung, beleg, ...a })),

  belegLoesen: (datei: string) => request<{ beleg: Beleg } & Versioniert>('/api/belege/loesen', json({ datei })),

  /** replaces all editable data; missing fields are cleared */
  belegAendern: (datei: string, angaben: BelegAngaben, ignorieren = false) =>
    request<{ beleg: Beleg } & Versioniert>('/api/belege/aendern', json({ datei, angaben, ignorieren })),

  /** receipt: a new file or the path of a receipt in the inbox */
  auslageBuchen: (a: Auslage, beleg: File | string) => {
    const fd = new FormData()
    for (const [k, v] of Object.entries(a)) if (v) fd.append(k, v)
    if (typeof beleg === 'string') fd.append('eingang', beleg)
    else fd.append('datei', beleg, beleg.name)
    return request<{ beleg: Beleg; hinweise: string[] } & Versioniert>('/api/auslagen', { method: 'POST', body: fd })
  },

  aufwandskonten: () => request<{ konto: string; name: string | null; skr04: string | null }[]>('/api/aufwandskonten'),

  git: () => request<GitStatus>('/api/git'),

  sync: () => request<SyncErgebnis>('/api/git/sync', { method: 'POST' }),

  verlauf: (n = 20) => request<CommitInfo[]>(`/api/verlauf?n=${n}`),
}

function importFormular(dateien: File[], a: ImportAngaben): FormData {
  const fd = new FormData()
  for (const f of dateien) fd.append('datei', f, f.name)
  for (const [k, v] of Object.entries(a)) {
    if (v instanceof File) fd.append(k, v, v.name)
    else if (v !== undefined && v !== false && v !== '') fd.append(k, typeof v === 'object' ? JSON.stringify(v) : String(v))
  }
  return fd
}

const json = (body: unknown): RequestInit => ({
  method: 'POST',
  headers: { Accept: 'application/json', 'Content-Type': 'application/json' },
  body: JSON.stringify(body),
})

/** Setup endpoints of the app (`/api/app/*`); absent when served by `belegbar serve`. */
export const appApi = {
  /** null: not running inside the app. `mitSprache = false`: the app answers in the language of the device */
  zustand: async (mitSprache = true): Promise<AppZustand | null> => {
    try {
      return await request<AppZustand>('/api/app/zustand', undefined, mitSprache)
    } catch (e) {
      if (e instanceof ApiError && !e.offline) return null
      throw e
    }
  },
  schluessel: (neu = false) => request<Schluessel>('/api/app/schluessel', json({ neu })),
  klonen: (a: KlonAnfrage) => request<AppZustand>('/api/app/klonen', json(a)),
  /** without path: native folder dialog (desktop) */
  ordner: (pfad?: string) => request<AppZustand>('/api/app/ordner', json({ pfad })),
  git: (e: { signieren?: boolean; auto_push?: boolean }) => request<AppZustand>('/api/app/git', json(e)),
  /** Android: document scanner (PDF + recognised text) → inbox */
  scannen: () => request<BelegeHinzugefuegt>('/api/app/scannen', { method: 'POST' }),
  /** Android: pick photos from the gallery → inbox */
  bilder: () => request<BelegeHinzugefuegt>('/api/app/bilder', { method: 'POST' }),
  /** Android: files shared to the app → inbox */
  geteilt: () => request<BelegeHinzugefuegt>('/api/app/geteilt', { method: 'POST' }),
  /** language of the app on this device (also while locked) */
  sprache: (s: Sprache) => request<AppZustand>('/api/app/sprache', json({ sprache: s })),
  entsperren: () => request<AppZustand>('/api/app/entsperren', { method: 'POST' }),
  sperren: () => request<AppZustand>('/api/app/sperren', { method: 'POST' }),
  /** settings of this device (Android): app lock, deadline notifications */
  geraet: (e: { sperre?: boolean; erinnerungen?: boolean; mlkit?: boolean }) => request<AppZustand>('/api/app/geraet', json(e)),
  /** Android: pages of a PDF as data: URLs */
  pdfSeiten: (datei: string) => request<{ seiten: string[] }>('/api/app/pdf', json({ datei })),
  zuruecksetzen: (loeschen = false) => request<AppZustand>('/api/app/zuruecksetzen', json({ loeschen })),
}

/** Short hash for toasts: "Commit a1b2c3d" */
export function commitText(c: Commit | null | undefined): string {
  return c ? `Commit ${c.hash.slice(0, 7)}` : ''
}

export function fehlerText(e: unknown): string {
  if (e instanceof Error) return e.message
  return String(e)
}

export function istOffline(e: unknown): boolean {
  return e instanceof ApiError && e.offline
}
