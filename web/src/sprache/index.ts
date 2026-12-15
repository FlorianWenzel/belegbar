// Sprache der Oberfläche: Deutsch (Standard, unabhängig von der Systemsprache) oder Englisch.
//
// Im Template `{{ t.journal.titel }}`, im Skript `t.value.journal.titel`. Alles ist reaktiv, ein Wechsel wirkt
// sofort. Fehlt in einer Sprache ein Schlüssel oder ist einer zu viel, scheitert `npm run build`.
// Meldungen des Servers kommen fertig übersetzt: Jede Anfrage nennt die Sprache im Kopf `X-Belegbar-Sprache` (api.ts).
import { computed, ref, watchEffect } from 'vue'
import { de, type Texte } from './de.ts'
import { en } from './en.ts'

export type Sprache = 'de' | 'en'

export const SPRACHEN: { wert: Sprache; name: string }[] = [
  { wert: 'de', name: 'Deutsch' },
  { wert: 'en', name: 'English' },
]

const kataloge: Record<Sprache, Texte> = { de, en }

/** im Browser; die App merkt sich die Sprache in ihren Geräteeinstellungen */
const SPEICHER = 'belegbar-sprache'

export function istSprache(s: unknown): s is Sprache {
  return s === 'de' || s === 'en'
}

/** localStorage kann fehlen oder gesperrt sein (privates Fenster, Einstellungen des Browsers) */
export function gespeicherteSprache(): Sprache {
  try {
    const s = localStorage.getItem(SPEICHER)
    return istSprache(s) ? s : 'de'
  } catch {
    return 'de'
  }
}

export function spracheMerken(s: Sprache): void {
  try {
    localStorage.setItem(SPEICHER, s)
  } catch {
    // gilt dann nur bis zum Neuladen
  }
}

export const sprache = ref<Sprache>(gespeicherteSprache())

export const t = computed<Texte>(() => kataloge[sprache.value])

if (typeof document !== 'undefined') {
  watchEffect(() => {
    document.documentElement.lang = sprache.value
  })
}
