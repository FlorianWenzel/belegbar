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
  ust_forderung: string
  ungeklaert: string
}

export interface Status {
  firma: Firma
  konten: Konten
  buchungen: number
  saldenpruefungen: number
  fehler: StatusFehler[]
  offen: OffenerPosten[]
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
  /** Vorsteuer */
  kz66: Dezimal
  /** Verbleibende Vorauszahlung (negativ = Erstattung) */
  kz83: Dezimal
  gebucht: boolean
}

export interface ImportErgebnis {
  datei: string
  buchungen: number
  offen: number
  uebersprungen: number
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

async function request<T>(url: string, init?: RequestInit): Promise<T> {
  let res: Response
  try {
    res = await fetch(url, { headers: { Accept: 'application/json' }, ...init })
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
    request<UStVA>(`/api/ustva/${jahr}/${quartal}/buchen`, { method: 'POST' }),

  import: (dateien: File[], force = false) => {
    const fd = new FormData()
    for (const f of dateien) fd.append('pdf', f, f.name)
    if (force) fd.append('force', 'true')
    return request<ImportErgebnis[]>('/api/import', { method: 'POST', body: fd })
  },
}

export function fehlerText(e: unknown): string {
  if (e instanceof Error) return e.message
  return String(e)
}

export function istOffline(e: unknown): boolean {
  return e instanceof ApiError && e.offline
}
