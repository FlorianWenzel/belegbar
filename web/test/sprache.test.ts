import assert from 'node:assert/strict'
import { beforeEach, test } from 'node:test'
import { betragAus } from '../src/betrag.ts'
import { de } from '../src/sprache/de.ts'
import { en } from '../src/sprache/en.ts'

/** alle Blätter als „pfad → Wert“ */
function blaetter(o: object, pfad = ''): Map<string, unknown> {
  const m = new Map<string, unknown>()
  for (const [k, v] of Object.entries(o)) {
    if (v && typeof v === 'object' && !Array.isArray(v)) for (const [p, w] of blaetter(v, `${pfad}${k}.`)) m.set(p, w)
    else m.set(pfad + k, v)
  }
  return m
}

const [d, e] = [blaetter(de), blaetter(en)]

// `npm run build` prüft das schon über die Typen; hier noch einmal für das, was wirklich ausgeliefert wird
test('de und en haben dieselben Schlüssel und Arten von Werten', () => {
  assert.deepEqual([...e.keys()].sort(), [...d.keys()].sort())
  for (const [k, v] of d) {
    const w = e.get(k)
    assert.equal(typeof w, typeof v, k)
    if (Array.isArray(v)) assert.equal((w as unknown[]).length, v.length, k)
    if (typeof v === 'string') {
      assert.ok(v.trim() && (w as string).trim(), `${k} ist leer`)
      assert.deepEqual((w as string).match(/\{\w+\}/g), v.match(/\{\w+\}/g), `${k}: Platzhalter`)
    }
  }
})

test('kein deutscher Text im Englischen', () => {
  // amtliche Begriffe, Eigennamen und was die Glossare in crates/core/src/sprache.rs ausdrücklich deutsch lassen
  const erlaubt = /Sprache \/ Language|Vorsteuer|Finanzamt|Umsatzsteuer-Voranmeldung|Kalendervierteljahr|Bürobedarf|Verbleibende Umsatzsteuer-Vorauszahlung \/ Überschuss|XRechnung|§ 15 Abs\. 1 Satz 1 Nr\. 1/g
  for (const [k, v] of e) {
    const text = (typeof v === 'function' ? v.toString() : String(v)).replace(erlaubt, '')
    assert.doesNotMatch(text, /[äöüßÄÖÜ„]|\b(der|die|das|und|nicht|ist|für|mit|Beleg|Buchung|Konto)\b/, k)
  }
})

test('das Beispiel für Beträge ist in der jeweiligen Sprache gültig', () => {
  assert.equal(betragAus(de.allgemein.betragBeispiel, 'de'), '11.90')
  assert.equal(betragAus(en.allgemein.betragBeispiel, 'en'), '11.90')
  assert.equal(betragAus(de.allgemein.betragUngueltig.split(': ')[1], 'de'), '1234.56')
  assert.equal(betragAus(en.allgemein.betragUngueltig.split(': ')[1], 'en'), '1234.56')
})

// ---------- Speichern im Browser
let speicher: Map<string, string>
beforeEach(() => {
  speicher = new Map()
  const stub = { getItem: (k: string) => speicher.get(k) ?? null, setItem: (k: string, v: string) => void speicher.set(k, v) }
  Object.defineProperty(globalThis, 'localStorage', { value: stub, configurable: true })
})

let nr = 0
/** frisch geladenes Modul, wie nach dem Neuladen der Seite */
const laden = () => import(`../src/sprache/index.ts?${nr++}`) as Promise<typeof import('../src/sprache/index.ts')>

test('ohne Wahl deutsch, unabhängig von der Systemsprache; die Wahl bleibt nach dem Neuladen', async () => {
  Object.defineProperty(globalThis, 'navigator', { value: { language: 'en-US', languages: ['en-US'] }, configurable: true })
  const erste = await laden()
  assert.equal(erste.sprache.value, 'de')
  assert.equal(erste.t.value.nav.verlauf, 'Verlauf')
  erste.spracheMerken('en')
  const zweite = await laden()
  assert.equal(zweite.sprache.value, 'en')
  assert.equal(zweite.t.value.nav.verlauf, 'History')
  // sofort umschaltbar
  zweite.sprache.value = 'de'
  assert.equal(zweite.t.value.nav.verlauf, 'Verlauf')
})

test('kaputter oder gesperrter Speicher: deutsch, ohne Fehler', async () => {
  speicher.set('belegbar-sprache', 'fr')
  assert.equal((await laden()).sprache.value, 'de')
  const gesperrt = () => {
    throw new Error('SecurityError')
  }
  Object.defineProperty(globalThis, 'localStorage', { get: gesperrt, configurable: true })
  const m = await laden()
  assert.equal(m.sprache.value, 'de')
  m.spracheMerken('en')
})
