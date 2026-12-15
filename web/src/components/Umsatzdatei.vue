<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import Button from 'primevue/button'
import Checkbox from 'primevue/checkbox'
import InputText from 'primevue/inputtext'
import Message from 'primevue/message'
import MultiSelect from 'primevue/multiselect'
import Select from 'primevue/select'
import Tag from 'primevue/tag'
import { api, fehlerText, type CsvFormat, type CsvLeseart, type ImportAngaben, type ImportAntwort, type ImportVorschau } from '../api'
import { betragLesen, datum } from '../format'
import { t } from '../sprache/index.ts'
import BetragHinweis from './BetragHinweis.vue'
import Geld from './Geld.vue'

/**
 * Shows a statement file that is not a PDF before it is imported. For CSV files the columns are matched here, and
 * files without a balance get one from the user (or explicitly none).
 */
const props = defineProps<{ datei: File; erste: ImportVorschau; force: boolean }>()
const emit = defineEmits<{ fertig: [antwort: ImportAntwort]; abbrechen: [] }>()

const v = ref<ImportVorschau>(props.erste)
/** day and month look the same: the user has to choose, nothing is assumed */
const datumOffen = ref(props.erste.csv?.datum_mehrdeutig ?? false)
const f = reactive<CsvFormat>({ ...(props.erste.csv?.format as CsvFormat) })
const geaendert = ref(false)
const schlusssaldo = ref('')
const ohneSaldo = ref(false)
const pdf = ref<File | null>(null)
const pdfFeld = ref<HTMLInputElement | null>(null)
const laedt = ref(false)
const laeuft = ref(false)
const fehler = ref<string | null>(null)
const ansicht = ref<HTMLElement | null>(null)
onMounted(() => ansicht.value?.scrollIntoView({ behavior: 'smooth', block: 'start' }))

type Feld = Exclude<{ [K in keyof CsvFormat]-?: CsvFormat[K] extends string | undefined ? K : never }[keyof CsvFormat], 'name' | 'trennzeichen' | 'zeichensatz' | 'datumsformat' | 'dezimal'>
const zweispaltig = ref(!!f.soll)
const weitere: Feld[] = ['zahler', 'empfaenger', 'valuta', 'vorgang', 'referenz', 'waehrung', 'status', 'konto']

const spalten = computed(() =>
  (v.value.csv?.spalten ?? []).map((s, i) => {
    const wert = v.value.csv?.beispiel.map((z) => z[i]).find(Boolean)
    return { wert: s, label: wert ? `${s} · ${wert.slice(0, 30)}` : s }
  }),
)
const spaltenOderKeine = computed(() => [{ wert: undefined as string | undefined, label: t.value.umsatzdatei.keine }, ...spalten.value])
const trenner = computed(() => [
  { wert: ';', label: ';' },
  { wert: ',', label: ',' },
  { wert: '|', label: '|' },
  { wert: '\t', label: t.value.umsatzdatei.tabulator },
])
const zeichensaetze = ['utf-8', 'windows-1252', 'utf-16']
const datumsformate = [
  { wert: 'TT.MM.JJJJ', label: '31.12.2026' },
  { wert: 'JJJJ-MM-TT', label: '2026-12-31' },
  { wert: 'TT/MM/JJJJ', label: '31/12/2026' },
  { wert: 'MM/TT/JJJJ', label: '12/31/2026' },
  { wert: 'JJJJMMTT', label: '20261231' },
]
const dezimale = [
  { wert: 'komma', label: '1.234,56' },
  { wert: 'punkt', label: '1,234.56' },
]

const saldo = computed(() => betragLesen(schlusssaldo.value))
const meldung = computed(() => fehler.value ?? (datumOffen.value ? t.value.umsatzdatei.datumWaehlen : v.value.fehler))
const bereit = computed(() => !meldung.value && !laedt.value && v.value.anzahl + (v.value.csv ? 0 : 1) > 0 && (!v.value.saldo_fehlt || ohneSaldo.value || !!saldo.value))

function angaben(lesen?: CsvLeseart): ImportAngaben {
  const csv = v.value.csv
  return {
    force: props.force,
    lesen,
    zuordnung: csv && !lesen && (geaendert.value || !csv.bekannt) ? { ...f } : undefined,
    schlusssaldo: v.value.saldo_fehlt && !ohneSaldo.value ? (saldo.value ?? undefined) : undefined,
    ohne_saldo: ohneSaldo.value,
  }
}

let nr = 0
async function pruefen(lesen?: CsvLeseart) {
  const diese = ++nr
  laedt.value = true
  fehler.value = null
  try {
    const neu = await api.importVorschau(props.datei, angaben(lesen))
    if (diese !== nr) return
    v.value = neu
    if (lesen && neu.csv) {
      for (const k of Object.keys(f) as (keyof CsvFormat)[]) delete f[k]
      Object.assign(f, neu.csv.format)
      zweispaltig.value = !!f.soll
      datumOffen.value = neu.csv.datum_mehrdeutig
    }
  } catch (e) {
    if (diese === nr) fehler.value = fehlerText(e)
  } finally {
    if (diese === nr) laedt.value = false
  }
}

/** separator, encoding or header row changed: guess the columns again */
function neuLesen(a: CsvLeseart) {
  geaendert.value = true
  pruefen({ trennzeichen: f.trennzeichen, zeichensatz: f.zeichensatz, kopfzeile: v.value.csv?.kopfzeile, ...a })
}

function setzen<K extends keyof CsvFormat>(k: K, wert: CsvFormat[K]) {
  f[k] = wert
  geaendert.value = true
  if (k === 'datumsformat') datumOffen.value = false
  if (k === 'gegenpartei' && wert) f.zahler = f.empfaenger = undefined
  if ((k === 'zahler' || k === 'empfaenger') && wert) f.gegenpartei = undefined
  pruefen()
}

function betragArt(zwei: boolean) {
  zweispaltig.value = zwei
  if (zwei) f.betrag = f.soll_haben = undefined
  else f.soll = f.haben = undefined
  geaendert.value = true
  pruefen()
}

let warten: ReturnType<typeof setTimeout> | undefined
function saldoGetippt() {
  clearTimeout(warten)
  warten = setTimeout(() => pruefen(), 400)
}

async function importieren() {
  clearTimeout(warten)
  laeuft.value = true
  fehler.value = null
  try {
    emit('fertig', await api.import([props.datei], { ...angaben(), auszug_pdf: pdf.value ?? undefined }))
  } catch (e) {
    fehler.value = fehlerText(e)
  } finally {
    laeuft.value = false
  }
}
</script>

<template>
  <section ref="ansicht" class="panel umsatzdatei">
    <div class="panel-kopf">
      <h2 class="dateiname">{{ datei.name }}</h2>
      <span class="tags">
        <Tag :value="v.format === 'camt' ? 'CAMT.053' : v.format.toUpperCase()" severity="secondary" />
        <Tag v-if="v.experimentell" :value="t.import.experimentell" severity="warn" />
      </span>
    </div>
    <template v-if="v.csv">
      <p v-if="!v.csv.bekannt">{{ t.umsatzdatei.unbekannt }}</p>
      <p v-else>{{ t.umsatzdatei.bekannt(v.csv.format.name) }}</p>
    </template>

    <div :class="{ blass: laedt }">
      <template v-if="v.anzahl">
        <h3>{{ t.umsatzdatei.vorschau }}</h3>
        <dl class="summen">
          <div><dt>{{ t.umsatzdatei.zeitraum }}</dt><dd>{{ datum(v.von) }} – {{ datum(v.bis) }}</dd></div>
          <div><dt>{{ t.umsatzdatei.umsaetze }}</dt><dd>{{ v.anzahl }}</dd></div>
          <div><dt>{{ t.umsatzdatei.eingaenge }}</dt><dd><Geld :wert="v.eingaenge" /></dd></div>
          <div><dt>{{ t.umsatzdatei.ausgaenge }}</dt><dd><Geld :wert="v.ausgaenge" /></dd></div>
          <div v-if="v.alter_saldo"><dt>{{ t.umsatzdatei.alterSaldo }}</dt><dd><Geld :wert="v.alter_saldo" /></dd></div>
          <div v-if="v.neuer_saldo"><dt>{{ t.umsatzdatei.neuerSaldo }}</dt><dd><Geld :wert="v.neuer_saldo" /></dd></div>
        </dl>
        <ul class="liste">
          <li v-for="(u, i) in v.umsaetze" :key="i" class="umsatz">
            <span class="leise tag">{{ datum(u.datum) }}</span>
            <span class="text"><strong>{{ u.gegenpartei }}</strong> <span class="leise klein">{{ u.text }}</span></span>
            <Geld :wert="u.betrag" />
          </li>
        </ul>
        <p v-if="v.anzahl > v.umsaetze.length" class="leise klein">{{ t.umsatzdatei.weitereUmsaetze(v.anzahl - v.umsaetze.length) }}</p>
        <p v-if="v.doppelt">{{ t.umsatzdatei.schonGebucht(v.doppelt) }}</p>
      </template>
      <Message v-for="(h, i) in v.hinweise" :key="i" severity="warn" size="small" :closable="false">{{ h }}</Message>
    </div>

    <!-- nach dem Ergebnis: meist stimmt der Vorschlag, und niemand muss hier hinein -->
    <details v-if="v.csv" class="zuordnung" :open="!!erste.fehler || !!erste.csv?.datum_mehrdeutig || !erste.anzahl">
      <summary>{{ t.umsatzdatei.zuordnung }}</summary>
      <h3>{{ t.umsatzdatei.inDerDatei }}</h3>
      <div class="roh" tabindex="0">
        <div v-for="(z, i) in v.csv.vorspann" :key="i" class="leise klein vorspann">{{ z }}</div>
        <table>
          <thead><tr><th v-for="s in v.csv.spalten" :key="s">{{ s }}</th></tr></thead>
          <tbody><tr v-for="(z, i) in v.csv.beispiel" :key="i"><td v-for="(w, j) in z" :key="j">{{ w }}</td></tr></tbody>
        </table>
      </div>

      <div class="beleg-formular felder">
        <label>{{ t.umsatzdatei.trennzeichen }} <Select :model-value="f.trennzeichen" :options="trenner" option-label="label" option-value="wert" @update:model-value="(w) => neuLesen({ trennzeichen: w, kopfzeile: undefined })" /></label>
        <label>{{ t.umsatzdatei.zeichensatz }} <Select :model-value="f.zeichensatz" :options="zeichensaetze" @update:model-value="(w) => neuLesen({ zeichensatz: w })" /></label>
        <label>{{ t.umsatzdatei.kopfzeile }} <InputText :model-value="String(v.csv.kopfzeile)" type="number" min="1" inputmode="numeric" @change="(e: Event) => neuLesen({ kopfzeile: Number((e.target as HTMLInputElement).value) || undefined })" /></label>
        <label>{{ t.umsatzdatei.name }} <InputText v-model="f.name" @change="geaendert = true" /></label>
        <label>
          {{ t.umsatzdatei.datum }}
          <Select :model-value="f.datum" :options="spalten" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.waehlen" :invalid="!f.datum" @update:model-value="(w) => setzen('datum', w)" />
        </label>
        <label>
          {{ t.umsatzdatei.datumsformat }}
          <Select :model-value="datumOffen ? null : f.datumsformat" :options="datumsformate" option-label="label" option-value="wert" :invalid="datumOffen" @update:model-value="(w) => setzen('datumsformat', w)" />
        </label>
        <label>
          {{ t.umsatzdatei.betragArt }}
          <Select :model-value="zweispaltig" :options="[{ wert: false, label: t.umsatzdatei.eineSpalte }, { wert: true, label: t.umsatzdatei.zweiSpalten }]" option-label="label" option-value="wert" @update:model-value="betragArt" />
        </label>
        <label>{{ t.umsatzdatei.dezimal }} <Select :model-value="f.dezimal" :options="dezimale" option-label="label" option-value="wert" @update:model-value="(w) => setzen('dezimal', w)" /></label>
        <template v-if="zweispaltig">
          <label v-for="k in ['soll', 'haben'] as const" :key="k">
            {{ t.umsatzdatei[k] }}
            <Select :model-value="f[k]" :options="spalten" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.waehlen" :invalid="!f[k]" @update:model-value="(w) => setzen(k, w)" />
          </label>
        </template>
        <template v-else>
          <label>
            {{ t.umsatzdatei.betrag }}
            <Select :model-value="f.betrag" :options="spalten" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.waehlen" :invalid="!f.betrag" @update:model-value="(w) => setzen('betrag', w)" />
          </label>
          <label>{{ t.umsatzdatei.soll_haben }} <Select :model-value="f.soll_haben" :options="spaltenOderKeine" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.keine" @update:model-value="(w) => setzen('soll_haben', w)" /></label>
        </template>
        <label>{{ t.umsatzdatei.saldo }} <Select :model-value="f.saldo" :options="spaltenOderKeine" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.keine" @update:model-value="(w) => setzen('saldo', w)" /></label>
        <label>{{ t.umsatzdatei.gegenpartei }} <Select :model-value="f.gegenpartei" :options="spaltenOderKeine" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.keine" @update:model-value="(w) => setzen('gegenpartei', w)" /></label>
        <label class="breit">{{ t.umsatzdatei.zweck }} <MultiSelect :model-value="f.zweck ?? []" :options="spalten" option-label="label" option-value="wert" :show-toggle-all="false" :placeholder="t.umsatzdatei.keine" @update:model-value="(w) => setzen('zweck', w)" /></label>
      </div>
      <details>
        <summary>{{ t.umsatzdatei.weitere }}</summary>
        <div class="beleg-formular felder">
          <label v-for="k in weitere" :key="k">
            {{ t.umsatzdatei[k as 'valuta'] }}
            <Select :model-value="f[k]" :options="spaltenOderKeine" option-label="label" option-value="wert" :placeholder="t.umsatzdatei.keine" @update:model-value="(w) => setzen(k, w)" />
          </label>
        </div>
      </details>
    </details>

    <div v-if="v.saldo_fehlt" class="saldo">
      <p>{{ t.umsatzdatei.keinSaldo }}</p>
      <label class="feld">
        {{ t.umsatzdatei.schlusssaldo(datum(v.bis)) }}
        <InputText v-model="schlusssaldo" inputmode="decimal" :disabled="ohneSaldo" :invalid="!!schlusssaldo && !saldo" @input="saldoGetippt" />
        <BetragHinweis v-if="!ohneSaldo" :eingabe="schlusssaldo" />
      </label>
      <div class="wahl">
        <Checkbox v-model="ohneSaldo" input-id="ohne-saldo" binary @update:model-value="pruefen()" />
        <label for="ohne-saldo">{{ t.umsatzdatei.ohneSaldo }} <span class="leise klein block">{{ t.umsatzdatei.ohneSaldoHinweis.replace(/`/g, '') }}</span></label>
      </div>
    </div>

    <div class="pdf">
      <input ref="pdfFeld" type="file" accept="application/pdf,.pdf" hidden @change="(e) => (pdf = (e.target as HTMLInputElement).files?.[0] ?? null)" />
      <Button :label="t.umsatzdatei.pdf" icon="pi pi-paperclip" size="small" text @click="pdfFeld?.click()" />
      <span v-if="pdf" class="klein dateiname">{{ pdf.name }}</span>
    </div>

    <Message v-if="meldung" severity="error" :closable="false" role="alert">{{ meldung }}</Message>
    <div class="knoepfe">
      <Button :label="t.allgemein.abbrechen" text severity="secondary" :disabled="laeuft" @click="emit('abbrechen')" />
      <Button :label="t.import.importieren" icon="pi pi-check" :disabled="!bereit" :loading="laeuft" @click="importieren" />
    </div>
  </section>
</template>

<style scoped>
.umsatzdatei { margin-top: 1rem; scroll-margin-top: 1rem; }
.dateiname { overflow-wrap: anywhere; min-width: 0; }
.tags { display: flex; gap: 0.35rem; flex-wrap: wrap; }
h3 { font-size: 0.95rem; font-weight: 600; margin: 1.1rem 0 0.5rem; }
summary { cursor: pointer; font-weight: 600; padding: 0.4rem 0; }
details details summary { font-weight: 400; color: var(--text-leise); }
.roh { overflow-x: auto; border: 1px solid var(--rand); border-radius: 10px; padding: 0.5rem; margin-bottom: 1rem; }
.roh table { border-collapse: collapse; font-size: 0.82rem; }
.roh th, .roh td { text-align: left; padding: 0.2rem 0.6rem; white-space: nowrap; max-width: 16rem; overflow: hidden; text-overflow: ellipsis; border-top: 1px solid var(--rand); }
.roh th { border-top: 0; font-weight: 600; }
.vorspann { white-space: nowrap; }
.felder { margin: 0.5rem 0 0.75rem; }
.felder :deep(.p-select), .felder :deep(.p-multiselect), .felder :deep(.p-inputtext) { width: 100%; min-width: 0; }
@media (max-width: 480px) { .felder { grid-template-columns: minmax(0, 1fr); } }
.summen { display: flex; flex-wrap: wrap; gap: 0.5rem 1.5rem; margin: 0 0 0.5rem; }
.summen dt { color: var(--text-leise); font-size: 0.8rem; }
.summen dd { margin: 0; font-variant-numeric: tabular-nums; }
.umsatz { flex-wrap: nowrap !important; }
.umsatz .text { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.umsatz .tag { flex: none; font-variant-numeric: tabular-nums; }
.blass { opacity: 0.55; }
.zuordnung { margin-top: 0.75rem; }
.zuordnung > summary { color: var(--p-primary-color); }
.pdf { display: flex; flex-wrap: wrap; align-items: center; gap: 0.5rem; }
.saldo { margin: 1rem 0; }
.feld { display: flex; flex-direction: column; gap: 0.25rem; max-width: 24rem; margin: 0.75rem 0; }
.wahl { display: flex; align-items: flex-start; gap: 0.6rem; }
.block { display: block; }
.knoepfe { display: flex; justify-content: flex-end; gap: 0.5rem; margin-top: 1rem; }
.umsatzdatei :deep(.p-message) { margin-top: 0.5rem; }
</style>
