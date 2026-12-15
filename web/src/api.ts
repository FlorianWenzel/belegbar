// Typed client for the Belegbar backend (`belegbar serve`, default http://127.0.0.1:7337).
// Decimals are transported as strings ("617.64"), dates as "YYYY-MM-DD".

export type Dezimal = string
export type Datum = string

export interface StatusFehler {
  datei: string
  zeile: number
  meldung: string
}

export interface OffenerPosten {
  datum: Datum
  payee: string
  text: string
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
}

export interface Posting {
  konto: string
  betrag: Dezimal
}

export type Flag = 'ok' | 'pruefen'

export interface Buchung {
  datum: Datum
  flag: Flag
  payee: string
  text: string
  meta: Record<string, string>
  postings: Posting[]
  beleg_url: string | null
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
  /** stored PDF */
  beleg: string
  /** month of the statement, e.g. "2026-07" */
  monat: string
  buchungen: number
  offen: number
  /** month file existed and was not overwritten */
  uebersprungen: boolean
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
}

export interface KlonAnfrage {
  url: string
  autor_name?: string
  autor_email?: string
  signieren: boolean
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

export const OFFLINE_MELDUNG = 'Server nicht erreichbar – `belegbar serve` starten'

/**
 * Access token of the server (`belegbar serve --token`, always in the app). The server injects it
 * into index.html as `<meta name="belegbar-token">`; a page from another origin cannot read it.
 */
export const token: string | null =
  typeof document !== 'undefined'
    ? (document.querySelector('meta[name="belegbar-token"]')?.getAttribute('content') ?? null)
    : null

function kopfzeilen(extra?: HeadersInit): Headers {
  const h = new Headers(extra)
  if (!h.has('Accept')) h.set('Accept', 'application/json')
  if (token) h.set('Authorization', `Bearer ${token}`)
  return h
}

async function request<T>(url: string, init?: RequestInit): Promise<T> {
  let res: Response
  try {
    res = await fetch(url, { ...init, headers: kopfzeilen(init?.headers) })
  } catch {
    throw new ApiError(OFFLINE_MELDUNG, 0, true)
  }
  // The Vite proxy answers 502/503/504 when the backend is down.
  if ([502, 503, 504].includes(res.status)) {
    throw new ApiError(OFFLINE_MELDUNG, res.status, true)
  }
  const text = await res.text()
  let body: unknown = undefined
  if (text) {
    try {
      body = JSON.parse(text)
    } catch {
      // Non-JSON answer, e.g. the SPA index.html because /api is not served.
      if (!res.ok) throw new ApiError(`HTTP ${res.status}: ${text.slice(0, 200)}`, res.status)
      throw new ApiError('Unerwartete Antwort vom Server (kein JSON)', res.status)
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

  import: (dateien: File[], force = false) => {
    const fd = new FormData()
    for (const f of dateien) fd.append('pdf', f, f.name)
    if (force) fd.append('force', 'true')
    return request<ImportAntwort>('/api/import', { method: 'POST', body: fd })
  },

  git: () => request<GitStatus>('/api/git'),

  sync: () => request<SyncErgebnis>('/api/git/sync', { method: 'POST' }),

  verlauf: (n = 20) => request<CommitInfo[]>(`/api/verlauf?n=${n}`),
}

const json = (body: unknown): RequestInit => ({
  method: 'POST',
  headers: { Accept: 'application/json', 'Content-Type': 'application/json' },
  body: JSON.stringify(body),
})

/** Setup endpoints of the app (`/api/app/*`); absent when served by `belegbar serve`. */
export const appApi = {
  /** null: not running inside the app */
  zustand: async (): Promise<AppZustand | null> => {
    try {
      return await request<AppZustand>('/api/app/zustand')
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
