// Beträge und Daten in der Sprache der Oberfläche: „1.234,56 €“, „24.11.2026“ bzw. „€1,234.56“, „24 Nov 2026“.
import type { Dezimal, Datum } from './api'
import { betragAus } from './betrag.ts'
import { sprache, type Sprache } from './sprache/index.ts'

const gebiet: Record<Sprache, string> = { de: 'de-DE', en: 'en-GB' }
const zwei = { minimumFractionDigits: 2, maximumFractionDigits: 2 }
const zahl: Record<Sprache, Intl.NumberFormat> = { de: new Intl.NumberFormat('de-DE', zwei), en: new Intl.NumberFormat('en-GB', zwei) }
const waehrungen = new Map<string, Intl.NumberFormat>()

function waehrungsformat(waehrung: string): Intl.NumberFormat {
  const schluessel = `${sprache.value} ${waehrung}`
  let f = waehrungen.get(schluessel)
  if (!f) {
    f = new Intl.NumberFormat(gebiet[sprache.value], { style: 'currency', currency: waehrung, ...zwei })
    waehrungen.set(schluessel, f)
  }
  return f
}

export function num(d: Dezimal | number | null | undefined): number {
  if (d === null || d === undefined || d === '') return 0
  const n = typeof d === 'number' ? d : Number(d)
  return Number.isFinite(n) ? n : 0
}

/** "617.64" → "617,64 €" / "€617.64" */
export function geld(d: Dezimal | number | null | undefined, waehrung = 'EUR'): string {
  // Avoid "-0,00 €"
  const n = num(d)
  const wert = Math.abs(n) < 0.005 ? 0 : n
  // currency as typed by the user: Intl throws unless it is three letters
  return /^[A-Za-z]{3}$/.test(waehrung) ? waehrungsformat(waehrung).format(wert) : `${zahl[sprache.value].format(wert)} ${waehrung}`
}

/** Amount inside a sentence about the VAT return: German as entered in ELSTER ("1234,56 €"), English "€1,234.56" */
export function geldImSatz(d: Dezimal | number): string {
  return sprache.value === 'de' ? `${elster(d)} €` : geld(d)
}

/** "19 %" / "19%" */
export function prozent(satz: number): string {
  return sprache.value === 'de' ? `${satz} %` : `${satz}%`
}

/** Quarter: "Q1/2026" / "Q1 2026" */
export function quartalText(quartal: number, jahr: number): string {
  return sprache.value === 'de' ? `Q${quartal}/${jahr}` : `Q${quartal} ${jahr}`
}

/** "8.32" → "8,32" (ELSTER input format in both languages, no currency, no thousands separator) */
export function elster(d: Dezimal | number): string {
  const n = num(d)
  return (Math.abs(n) < 0.005 ? 0 : n).toFixed(2).replace('.', ',')
}

/** "1008.32" → "1.008,32" / "1,008.32"; `betragLesen` reads it back */
export function betragOhneWaehrung(d: Dezimal | number): string {
  return zahl[sprache.value].format(num(d))
}

// own list: Intl writes "Sept" in some browsers, the server "Sep"
const MONATE = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

/** "2026-03-31" → "31.03.2026" / "31 Mar 2026" */
export function datum(d: Datum | null | undefined): string {
  if (!d) return ''
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(d)
  if (!m) return d
  return sprache.value === 'de' ? `${m[3]}.${m[2]}.${m[1]}` : `${Number(m[3])} ${MONATE[Number(m[2]) - 1] ?? m[2]} ${m[1]}`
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

/** Amount as typed in the language of the UI → "1190.00"; null if it is not clearly an amount (rules: betrag.ts) */
export function betragLesen(s: string): Dezimal | null {
  return betragAus(s, sprache.value)
}

export function negativ(d: Dezimal | number): boolean {
  return num(d) < -0.005
}

const zeitpunkt = new Intl.DateTimeFormat('de-DE', { dateStyle: 'medium', timeStyle: 'short' })
const uhrzeit = new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit' })

/** ISO timestamp → "15.12.2026, 14:03" / "15 Dec 2026, 14:03" */
export function datumZeit(iso: string | null | undefined): string {
  if (!iso) return ''
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  return sprache.value === 'de' ? zeitpunkt.format(d) : `${datum(isoDatum(d))}, ${uhrzeit.format(d)}`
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
