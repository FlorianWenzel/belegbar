// Beträge lesen, wie sie der Nutzer tippt. Regeln (geprüft in test/betrag.test.ts):
//
// - Deutsch:  1234 · 1234,5 · 1234,56 · 1.234 · 1.234,56
// - Englisch: 1234 · 1234.5 · 1234.56 · 1,234 · 1,234.56
// - In beiden Sprachen: Ein einzelnes Trennzeichen mit einer oder zwei Ziffern dahinter trennt immer die Cent ab
//   („11.90“ = „11,90“) – als Tausendertrennung ergäbe es keinen Sinn.
// - Alles andere wird abgelehnt, nicht gedeutet: „1,234.56“ auf Deutsch, „1.234,56“ und „1.234“ auf Englisch,
//   falsche Gruppen („1.23,45“), mehr als zwei Nachkommastellen.
//
// „1.234“ bzw. „1,234“ heißt also je nach Sprache Verschiedenes. Deshalb zeigen die Formulare den gelesenen Wert an.
import type { Sprache } from './sprache/index.ts'

const MUSTER: Record<Sprache, RegExp> = {
  de: /^(?:[1-9]\d{0,2}(?:\.\d{3})+|\d+)(?:,\d{1,2})?$/,
  en: /^(?:[1-9]\d{0,2}(?:,\d{3})+|\d+)(?:\.\d{1,2})?$/,
}
const NUR_CENT = /^\d+[.,]\d{1,2}$/

/** Eingabe → "1190.00" bzw. "11.9" (Punkt, ohne Tausendertrennung); null, wenn sie nicht eindeutig ein Betrag ist */
export function betragAus(eingabe: string, sprache: Sprache): string | null {
  const m = /^([-−]?)\s*(?:€|EUR)?\s*([-−]?)\s*(.*?)\s*(?:€|EUR)?$/i.exec(eingabe.trim())
  if (!m) return null
  const [, vor, nach, roh] = m
  if (vor && nach) return null
  let z = roh
  // Leerzeichen als Tausendertrennung („1 234,56“), auch geschützte und schmale
  if (/^[1-9]\d{0,2}(?:[    ]\d{3})+(?:[.,]\d{1,2})?$/.test(z)) z = z.replace(/\s/g, '')
  if (NUR_CENT.test(z)) z = z.replace(',', '.')
  else if (!MUSTER[sprache].test(z)) return null
  else z = sprache === 'de' ? z.replace(/\./g, '').replace(',', '.') : z.replace(/,/g, '')
  return (vor || nach ? '-' : '') + z
}
