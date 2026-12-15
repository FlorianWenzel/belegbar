import assert from 'node:assert/strict'
import { test } from 'node:test'
import { betragAus } from '../src/betrag.ts'
import { betragLesen, betragOhneWaehrung, datum, datumZeit, elster, geld, geldImSatz } from '../src/format.ts'
import { sprache } from '../src/sprache/index.ts'

const gleich = { '1234': '1234', '0': '0', '0,5': '0.5', '0.50': '0.50', '11,9': '11.9', '11.9': '11.9', '11,90': '11.90', '11.90': '11.90', '1234,56': '1234.56', '1234.56': '1234.56', '007,50': '007.50' }
const nurDe = { '1.234': '1234', '1.234,56': '1234.56', '1.234,5': '1234.5', '12.345.678,90': '12345678.90' }
const nurEn = { '1,234': '1234', '1,234.56': '1234.56', '1,234.5': '1234.5', '12,345,678.90': '12345678.90' }
const nie = [
  '', ' ', '-', '€', 'abc', '1,2,3', '1.2.3', '1.23,45', '1,23.45', '12.34,56', '1234.567,89', '1234,567.89', '0.123', '0,123', '00.123', '12345.678', '12345,678',
  '1.234.56', '1,234,56', '1.2345', '1,2345', '12,', '12.', ',5', '.5', '1e3', '0x10', '1_000', "1'234.56", '12 34', '1 23,45', '--5', '-5-', '+5', '1.234,567', '1,234.567', '5 $', '1.234 5', '١٢',
]

test('in beiden Sprachen gleich, wenn es nur eine Deutung gibt', () => {
  for (const [ein, aus] of Object.entries(gleich)) for (const s of ['de', 'en'] as const) assert.equal(betragAus(ein, s), aus, `${s}: ${ein}`)
})

test('Tausendertrennung nur in der eigenen Sprache, sonst abgelehnt', () => {
  for (const [ein, aus] of Object.entries(nurDe)) assert.deepEqual([betragAus(ein, 'de'), betragAus(ein, 'en')], [aus, null], ein)
  for (const [ein, aus] of Object.entries(nurEn)) assert.deepEqual([betragAus(ein, 'de'), betragAus(ein, 'en')], [null, aus], ein)
})

test('Unklares wird abgelehnt', () => {
  for (const ein of nie) for (const s of ['de', 'en'] as const) assert.equal(betragAus(ein, s), null, `${s}: ${JSON.stringify(ein)}`)
})

test('Währung, Vorzeichen und Leerzeichen', () => {
  for (const ein of ['1.234,56 €', '€ 1.234,56', ' 1.234,56 EUR ', '1\u00a0234,56', '1 234,56\u00a0€']) assert.equal(betragAus(ein, 'de'), '1234.56', ein)
  for (const ein of ['€1,234.56', '1,234.56 €', 'EUR 1,234.56', '1\u202f234.56']) assert.equal(betragAus(ein, 'en'), '1234.56', ein)
  for (const ein of ['-€1,234.56', '€-1,234.56', '−1,234.56', '- 1,234.56']) assert.equal(betragAus(ein, 'en'), '-1234.56', ein)
  assert.equal(betragAus('-11,90', 'de'), '-11.90')
})

test('keine Eingabe ergibt in beiden Sprachen verschiedene Werte, außer sie wird in einer abgelehnt', () => {
  const zeichen = ['1', '0', '.', ',', '2']
  let n = 0
  const pruefen = (s: string) => {
    const [d, e] = [betragAus(s, 'de'), betragAus(s, 'en')]
    if (d !== null && e !== null) assert.equal(d, e, s)
    n++
    if (s.length < 7) for (const z of zeichen) pruefen(s + z)
  }
  pruefen('')
  assert.ok(n > 90_000)
})

test('angezeigte Beträge lassen sich in derselben Sprache wieder lesen', () => {
  for (const s of ['de', 'en'] as const) {
    sprache.value = s
    for (const b of ['0.00', '0.05', '7.00', '999.99', '1000.00', '1234.56', '1234567.89', '-1234.56']) {
      assert.equal(Number(betragLesen(betragOhneWaehrung(b))), Number(b), `${s} ${betragOhneWaehrung(b)}`)
      assert.equal(Number(betragLesen(geld(b))), Number(b), `${s} ${geld(b)}`)
    }
  }
})

test('Anzeige je Sprache, ELSTER immer deutsch', () => {
  const alles = () => [geld('1234.5'), geld('-8.32'), geld('-0.001'), geld('5', 'USD'), geld('5', '?'), geldImSatz('1234.5'), elster('-1234.5'), datum('2026-09-04'), datumZeit('2026-09-04T14:03:00'), datum('')]
  sprache.value = 'de'
  assert.deepEqual(alles(), ['1.234,50\u00a0€', '-8,32\u00a0€', '0,00\u00a0€', '5,00\u00a0$', '5,00 ?', '1234,50 €', '-1234,50', '04.09.2026', '04.09.2026, 14:03', ''])
  sprache.value = 'en'
  assert.deepEqual(alles(), ['€1,234.50', '-€8.32', '€0.00', 'US$5.00', '5.00 ?', '€1,234.50', '-1234,50', '4 Sep 2026', '4 Sep 2026, 14:03', ''])
  sprache.value = 'de'
})
