<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import Button from 'primevue/button'
import Dialog from 'primevue/dialog'
import InputText from 'primevue/inputtext'
import Message from 'primevue/message'
import Select from 'primevue/select'
import BelegVorschau from './BelegVorschau.vue'
import BetragHinweis from './BetragHinweis.vue'
import Geld from './Geld.vue'
import type { BelegAngaben, BelegImEingang, BuchungOhneBeleg } from '../api'
import { betragLesen, betragOhneWaehrung, datum, geld } from '../format'
import { t } from '../sprache/index.ts'

/** One receipt of the inbox: preview, data, suggestions and manual assignment. */
const props = defineProps<{ beleg: BelegImEingang | null; ohneBeleg: BuchungOhneBeleg[]; laeuft: boolean }>()
const emit = defineEmits<{
  schliessen: []
  speichern: [angaben: BelegAngaben, ignorieren: boolean]
  zuordnen: [buchung: string]
  auslage: []
}>()

const felder = ['datum', 'betrag', 'lieferant', 'rechnungsnummer', 'ust_satz', 'ust_betrag', 'waehrung', 'notiz'] as const
const form = reactive<Record<(typeof felder)[number], string>>({
  datum: '', betrag: '', lieferant: '', rechnungsnummer: '', ust_satz: '', ust_betrag: '', waehrung: 'EUR', notiz: '',
})
const gewaehlt = ref<string | null>(null)

function fuellen(b: BelegImEingang) {
  for (const f of felder) form[f] = b[f] ?? ''
  if (b.betrag) form.betrag = betragOhneWaehrung(b.betrag)
  if (b.ust_betrag) form.ust_betrag = betragOhneWaehrung(b.ust_betrag)
}
watch(
  () => props.beleg,
  (b) => {
    gewaehlt.value = null
    if (b) fuellen(b)
  },
  { immediate: true },
)

const ungueltig = computed(() => ({
  betrag: !!form.betrag && !betragLesen(form.betrag),
  ust_betrag: !!form.ust_betrag && !betragLesen(form.ust_betrag),
  ust_satz: !!form.ust_satz && !betragLesen(form.ust_satz),
}))
const angaben = computed<BelegAngaben>(() => {
  const a: BelegAngaben = {}
  for (const f of felder) {
    const roh = form[f].trim()
    const w = f === 'betrag' || f === 'ust_betrag' || f === 'ust_satz' ? betragLesen(roh) : roh
    if (w) a[f] = w
  }
  return a
})
const geaendert = computed(() => {
  const b = props.beleg
  if (!b) return false
  return felder.some((f) => {
    const alt = b[f] ?? ''
    const neu = angaben.value[f] ?? ''
    return f === 'betrag' || f === 'ust_betrag' || f === 'ust_satz' ? (alt === '') !== (neu === '') || Number(alt) !== Number(neu) : alt !== neu
  })
})
const fehlerhaft = computed(() => Object.values(ungueltig.value).some(Boolean))

const auswahl = computed(() =>
  props.ohneBeleg.map((o) => ({ wert: o.buchung, label: `${datum(o.datum)} · ${o.payee} · ${geld(o.betrag)}` })),
)
</script>

<template>
  <Dialog
    :visible="!!beleg"
    modal
    :header="beleg?.lieferant || beleg?.original || t.allgemein.beleg"
    :style="{ width: 'min(64rem, 96vw)' }"
    @update:visible="emit('schliessen')"
  >
    <div v-if="beleg" class="zweiteilig">
      <BelegVorschau v-if="beleg.url" :url="beleg.url" :datei="beleg.datei" />
      <div>
        <Message v-if="beleg.fehler" severity="error" :closable="false">{{ t.beleg.begleitdatei(beleg.fehler) }}</Message>
        <form class="beleg-formular" @submit.prevent="emit('speichern', angaben, false)">
          <label>{{ t.beleg.datum }} <InputText v-model="form.datum" type="date" /></label>
          <label>
            {{ t.beleg.brutto(form.waehrung || 'EUR') }}
            <InputText v-model="form.betrag" inputmode="decimal" :invalid="ungueltig.betrag" />
            <BetragHinweis :eingabe="form.betrag" :waehrung="form.waehrung || 'EUR'" />
          </label>
          <label class="breit">{{ t.beleg.lieferant }} <InputText v-model="form.lieferant" /></label>
          <label class="breit">{{ t.beleg.rechnungsnummer }} <InputText v-model="form.rechnungsnummer" /></label>
          <label>{{ t.beleg.ustSatz }} <InputText v-model="form.ust_satz" inputmode="decimal" :invalid="ungueltig.ust_satz" /></label>
          <label>
            {{ t.beleg.ustBetrag }}
            <InputText v-model="form.ust_betrag" inputmode="decimal" :invalid="ungueltig.ust_betrag" />
            <BetragHinweis :eingabe="form.ust_betrag" :waehrung="form.waehrung || 'EUR'" />
          </label>
          <label class="breit">{{ t.beleg.notiz }} <InputText v-model="form.notiz" /></label>
          <div class="breit knoepfe">
            <Button type="submit" :label="t.allgemein.speichern" icon="pi pi-save" size="small" :disabled="!geaendert || fehlerhaft || !!beleg.fehler" :loading="laeuft" />
            <Button type="button" :label="t.beleg.ignorieren" icon="pi pi-eye-slash" size="small" severity="secondary" text :disabled="laeuft || fehlerhaft || !!beleg.fehler" @click="emit('speichern', angaben, true)" />
            <Button type="button" :label="t.beleg.privatBezahlt" icon="pi pi-wallet" size="small" severity="secondary" text :disabled="laeuft || geaendert || !!beleg.fehler" @click="emit('auslage')" />
          </div>
        </form>

        <h3>{{ t.beleg.vorschlaege }}</h3>
        <p v-if="geaendert" class="leise klein">{{ t.beleg.erstSpeichern }}</p>
        <p v-else-if="!beleg.vorschlaege.length" class="leise klein">
          {{ beleg.betrag ? t.beleg.keineBuchung : t.beleg.betragEintragen }}
        </p>
        <ul v-else class="liste">
          <li v-for="v in beleg.vorschlaege" :key="v.buchung" class="vorschlag">
            <div>
              <div><strong>{{ v.payee }}</strong> <span class="leise">{{ datum(v.datum) }}</span> <Geld :wert="v.betrag" /></div>
              <div class="leise klein">{{ v.gruende.join(' · ') }}</div>
            </div>
            <Button :label="t.allgemein.zuordnen" size="small" outlined :disabled="laeuft" @click="emit('zuordnen', v.buchung)" />
          </li>
        </ul>

        <h3>{{ t.beleg.andere }}</h3>
        <div class="knoepfe">
          <Select v-model="gewaehlt" :options="auswahl" option-label="label" option-value="wert" filter :placeholder="t.beleg.buchungOhneBeleg" style="flex: 1; min-width: 0" />
          <Button :label="t.allgemein.zuordnen" size="small" outlined :disabled="!gewaehlt || laeuft || geaendert" @click="emit('zuordnen', gewaehlt!)" />
        </div>
      </div>
    </div>
  </Dialog>
</template>

<style scoped>
.zweiteilig { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 1.25rem; }
@media (max-width: 760px) { .zweiteilig { grid-template-columns: minmax(0, 1fr); } }
h3 { font-size: 0.9rem; margin: 1.25rem 0 0.35rem; }
.knoepfe { display: flex; gap: 0.5rem; flex-wrap: wrap; align-items: center; }
.vorschlag { justify-content: space-between; flex-wrap: nowrap !important; align-items: center !important; }
.vorschlag .p-button { flex: none; }
</style>
