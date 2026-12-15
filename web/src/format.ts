import type { Dezimal, Datum } from './api'

const eur = new Intl.NumberFormat('de-DE', { style: 'currency', currency: 'EUR' })
const zahl = new Intl.NumberFormat('de-DE', { minimumFractionDigits: 2, maximumFractionDigits: 2 })

export function num(d: Dezimal | number | null | undefined): number {
  if (d === null || d === undefined || d === '') return 0
  const n = typeof d === 'number' ? d : Number(d)
  return Number.isFinite(n) ? n : 0
}

/** "617.64" → "617,64 €" */
export function geld(d: Dezimal | number | null | undefined): string {
  // Avoid "-0,00 €"
  const n = num(d)
  return eur.format(Math.abs(n) < 0.005 ? 0 : n)
}

/** "8.32" → "8,32" (ELSTER input format, no currency, no thousands separator) */
export function elster(d: Dezimal | number): string {
  const n = num(d)
  return (Math.abs(n) < 0.005 ? 0 : n).toFixed(2).replace('.', ',')
}

/** "8.32" → "8,32" with thousands separators */
export function betragOhneWaehrung(d: Dezimal | number): string {
  return zahl.format(num(d))
}

/** "2026-03-31" → "31.03.2026" */
export function datum(d: Datum | null | undefined): string {
  if (!d) return ''
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(d)
  return m ? `${m[3]}.${m[2]}.${m[1]}` : d
}

export function isoHeute(): Datum {
  return isoDatum(new Date())
}

export function isoDatum(d: Date): Datum {
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
}

export function aktuellesJahr(): number {
  return new Date().getFullYear()
}

export function aktuellesQuartal(): number {
  return Math.floor(new Date().getMonth() / 3) + 1
}

/** German amount as typed ("1.190,00", "11,9", "11.90") → "1190.00"; null if it is not an amount */
export function betragLesen(s: string): Dezimal | null {
  let t = s.replace(/[\s€]/g, '')
  if (t.includes(',')) t = t.replace(/\./g, '').replace(',', '.')
  else if (/^-?\d{1,3}(\.\d{3})+$/.test(t)) t = t.replace(/\./g, '')
  return /^-?\d+(\.\d{1,2})?$/.test(t) ? t : null
}

export function negativ(d: Dezimal | number): boolean {
  return num(d) < -0.005
}

const zeitpunkt = new Intl.DateTimeFormat('de-DE', { dateStyle: 'medium', timeStyle: 'short' })

/** ISO timestamp → "15.12.2026, 14:03" */
export function datumZeit(iso: string | null | undefined): string {
  if (!iso) return ''
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? iso : zeitpunkt.format(d)
}

/** Copy text to the clipboard (falls back to execCommand where the Clipboard API is missing). */
export async function kopieren(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    // fall through
  }
  const feld = document.createElement('textarea')
  feld.value = text
  feld.setAttribute('readonly', '')
  feld.style.position = 'fixed'
  feld.style.opacity = '0'
  document.body.appendChild(feld)
  feld.select()
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  document.body.removeChild(feld)
  return ok
}
