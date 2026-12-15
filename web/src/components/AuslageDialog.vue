<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import Button from 'primevue/button'
import Dialog from 'primevue/dialog'
import InputText from 'primevue/inputtext'
import Message from 'primevue/message'
import Select from 'primevue/select'
import { useToast } from 'primevue/usetoast'
import { api, commitText, fehlerText, type Beleg } from '../api'
import { allesLaden, statusStore } from '../store'
import { betragLesen, betragOhneWaehrung, isoHeute, prozent } from '../format'
import { t } from '../sprache/index.ts'
import BetragHinweis from './BetragHinweis.vue'

/** "Private Auslage": expense paid privately by the shareholder, with a new receipt or one from the inbox. */
const sichtbar = defineModel<boolean>({ required: true })
const props = defineProps<{ beleg: Beleg | null }>()
const emit = defineEmits<{ gebucht: [] }>()
const toast = useToast()

const form = reactive({ datum: '', betrag: '', lieferant: '', text: '', konto: null as string | null, ust_satz: '19', rechnungsnummer: '' })
const datei = ref<File | null>(null)
const konten = ref<{ konto: string; label: string }[]>([])
const laeuft = ref(false)
const fehler = ref<string | null>(null)
const saetze = computed(() => [
  { wert: '19', label: prozent(19) },
  { wert: '7', label: prozent(7) },
  { wert: '0', label: t.value.auslage.keineVorsteuer },
])

watch(sichtbar, async (offen) => {
  if (!offen) return
  const b = props.beleg
  datei.value = null
  fehler.value = null
  Object.assign(form, {
    datum: b?.datum ?? isoHeute(),
    betrag: b?.betrag ? betragOhneWaehrung(b.betrag) : '',
    lieferant: b?.lieferant ?? '',
    text: '',
    konto: null,
    // never claim input VAT the receipt does not show
    ust_satz: b ? (['19', '7'].includes(b.ust_satz ?? '') ? b.ust_satz : '0') : '19',
    rechnungsnummer: b?.rechnungsnummer ?? '',
  })
  try {
    konten.value = (await api.aufwandskonten()).map((k) => ({ konto: k.konto, label: [k.skr04, k.name ?? k.konto].filter(Boolean).join(' ') }))
  } catch (e) {
    fehler.value = fehlerText(e)
  }
})

const betrag = computed(() => betragLesen(form.betrag))
const vollstaendig = computed(
  () => !!form.datum && !!betrag.value && Number(betrag.value) > 0 && !!form.lieferant.trim() && !!form.text.trim() && !!form.konto && (!!props.beleg || !!datei.value),
)

function dateiGewaehlt(e: Event) {
  datei.value = (e.target as HTMLInputElement).files?.[0] ?? null
}

async function buchen() {
  if (!vollstaendig.value) return
  laeuft.value = true
  fehler.value = null
  try {
    const r = await api.auslageBuchen({ ...form, betrag: betrag.value!, konto: form.konto! }, props.beleg?.datei ?? datei.value!)
    toast.add({ severity: 'success', summary: t.value.auslage.gebucht, detail: commitText(r.commit), life: 5000 })
    for (const h of r.hinweise) toast.add({ severity: 'warn', summary: t.value.allgemein.bittePruefen, detail: h, life: 10000 })
    if (r.push_fehler) toast.add({ severity: 'warn', summary: t.value.allgemein.pushFehlgeschlagen, detail: t.value.allgemein.pushDetail(r.push_fehler), life: 10000 })
    sichtbar.value = false
    allesLaden()
    emit('gebucht')
  } catch (e) {
    fehler.value = fehlerText(e)
  } finally {
    laeuft.value = false
  }
}
</script>

<template>
  <Dialog v-model:visible="sichtbar" modal :header="t.auslage.titel" :style="{ width: 'min(34rem, 96vw)' }">
    <p class="leise klein" style="margin-top: 0">
      {{ t.auslage.erklaerung }}
      <span class="mono">{{ statusStore.status?.konten.gesellschafter_verrechnung }}</span>
    </p>
    <Message v-if="fehler" severity="error" :closable="false">{{ fehler }}</Message>
    <form class="beleg-formular" @submit.prevent="buchen">
      <label class="breit">
        {{ t.allgemein.beleg }}
        <span v-if="beleg" class="mono klein umbruch">{{ beleg.datei }}</span>
        <input v-else type="file" accept="application/pdf,image/jpeg,image/png,text/xml,application/xml,.xml" @change="dateiGewaehlt" />
      </label>
      <label>{{ t.allgemein.datum }} <InputText v-model="form.datum" type="date" /></label>
      <label>
        {{ t.beleg.brutto('€') }}
        <InputText v-model="form.betrag" inputmode="decimal" :placeholder="t.allgemein.betragBeispiel" :invalid="!!form.betrag && !betrag" />
        <BetragHinweis :eingabe="form.betrag" />
      </label>
      <label class="breit">{{ t.beleg.lieferant }} <InputText v-model="form.lieferant" /></label>
      <label class="breit">{{ t.auslage.text }} <InputText v-model="form.text" :placeholder="t.auslage.textPlatzhalter" /></label>
      <label class="breit">
        {{ t.auslage.aufwandskonto }}
        <Select v-model="form.konto" :options="konten" option-label="label" option-value="konto" filter :placeholder="t.auslage.kontoWaehlen" />
      </label>
      <label>{{ t.auslage.vorsteuer }} <Select v-model="form.ust_satz" :options="saetze" option-label="label" option-value="wert" /></label>
      <label>{{ t.beleg.rechnungsnummer }} <InputText v-model="form.rechnungsnummer" :placeholder="t.allgemein.optional" /></label>
    </form>
    <template #footer>
      <Button :label="t.allgemein.abbrechen" text severity="secondary" @click="sichtbar = false" />
      <Button :label="t.auslage.buchen" icon="pi pi-check" :disabled="!vollstaendig" :loading="laeuft" @click="buchen" />
    </template>
  </Dialog>
</template>

<style scoped>
.umbruch { word-break: break-all; }
</style>
