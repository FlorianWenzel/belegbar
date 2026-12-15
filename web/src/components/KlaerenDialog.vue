<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Button from 'primevue/button'
import Checkbox from 'primevue/checkbox'
import Dialog from 'primevue/dialog'
import InputText from 'primevue/inputtext'
import Message from 'primevue/message'
import Select from 'primevue/select'
import SelectButton from 'primevue/selectbutton'
import Skeleton from 'primevue/skeleton'
import { useToast } from 'primevue/usetoast'
import Geld from './Geld.vue'
import { api, commitText, fehlerText, type KlaerenAngaben, type KlaerenAuskunft, type KlaerenVorschau, type KontoWahl, type UstSatz } from '../api'
import { datum, num } from '../format'
import { allesLaden } from '../store'

/**
 * "Wofür war das?": choose the account of a bank booking, optionally together with assigning a receipt
 * from the inbox (one commit). `buchung` = key of the booking, null = closed.
 */
const props = defineProps<{ buchung: string | null; beleg?: { datei: string; titel: string } | null }>()
const emit = defineEmits<{ schliessen: []; fertig: [] }>()
const toast = useToast()

const info = ref<KlaerenAuskunft | null>(null)
const vorschau = ref<KlaerenVorschau | null>(null)
const fehler = ref<string | null>(null)
const laeuft = ref(false)
const neuAnlegen = ref(false)
const form = reactive({ konto: null as string | null, name: '', skr04: '', ust: '0' as UstSatz, text: '', immer: false, auch: [] as string[] })

const saetze: { wert: UstSatz; label: string }[] = [
  { wert: '19', label: '19 %' },
  { wert: '7', label: '7 %' },
  { wert: '0', label: 'keine' },
]

watch(
  () => props.buchung,
  async (b) => {
    info.value = vorschau.value = fehler.value = null
    neuAnlegen.value = false
    if (!b) return
    try {
      const i = await api.klaerenAuskunft(b, props.beleg?.datei)
      if (props.buchung !== b) return
      Object.assign(form, { konto: i.konto, name: '', skr04: '', ust: i.ust_satz, text: i.text, immer: false, auch: [] })
      info.value = i
    } catch (e) {
      fehler.value = fehlerText(e)
    }
  },
  { immediate: true },
)

const einnahme = computed(() => num(info.value?.betrag) > 0)
const gruppen = computed(() => {
  const k = info.value?.konten ?? []
  return [
    { label: einnahme.value ? 'Einnahmen' : 'Ausgaben', items: k.filter((x) => x.passend) },
    { label: 'Weitere', items: k.filter((x) => !x.passend) },
  ].filter((g) => g.items.length)
})
const konto = computed<KontoWahl | null>(() => (neuAnlegen.value ? null : (info.value?.konten.find((k) => k.konto === form.konto) ?? null)))
const vorschlaege = computed(() =>
  (info.value?.vorschlaege ?? []).map((v) => ({ ...v, name: info.value!.konten.find((k) => k.konto === v.konto)?.name ?? v.konto })),
)

/** The account decides: fixed rate of an income account, no VAT on equity and liabilities. */
const ustFest = computed<UstSatz | null>(() => {
  const k = konto.value
  if (!k) return null
  return k.ust_fest ?? (/^(Equity|Liabilities):/.test(k.konto) ? '0' : null)
})
const ust = computed<UstSatz>({ get: () => ustFest.value ?? form.ust, set: (v) => (form.ust = v) })
const ustHinweis = computed(() => {
  const i = info.value
  if (!i) return ''
  if (ustFest.value) return ustFest.value === '0' ? 'Auf diesem Konto fällt keine Umsatzsteuer an.' : `Dieses Konto ist für Einnahmen mit ${ustFest.value} %.`
  if (form.ust !== i.ust_satz) return ''
  if (i.ust_quelle === 'beleg') return 'Steht so auf dem Beleg.'
  if (i.ust_quelle === 'buchung') return 'So ist es bisher gebucht.'
  return i.beleg
    ? 'Auf dem Beleg ist kein Steuersatz erfasst, deshalb steht hier „keine“. Bitte auf der Rechnung nachsehen.'
    : 'Noch nicht bekannt, deshalb steht hier „keine“. Bitte auf der Rechnung nachsehen.'
})

const angaben = computed<KlaerenAngaben | null>(() => {
  const i = info.value
  if (!i) return null
  const wahl = neuAnlegen.value
    ? form.name.trim() && { neues_konto: { name: form.name.trim(), ...(form.skr04.trim() ? { skr04: form.skr04.trim() } : {}) } }
    : form.konto && { konto: form.konto }
  if (!wahl) return null
  return {
    ...wahl,
    ust_satz: ust.value,
    ...(i.text_aenderbar && form.text.trim() && form.text.trim() !== i.text ? { text: form.text.trim() } : {}),
    ...(form.immer ? { immer: true } : {}),
    ...(form.auch.length ? { auch: form.auch } : {}),
  }
})

// Split, warnings and conflicts come from the server, so they match what will be saved.
let lauf = 0
let warten: ReturnType<typeof setTimeout> | undefined
const prueft = ref(false)
watch(
  () => JSON.stringify(angaben.value),
  () => {
    clearTimeout(warten)
    const nr = ++lauf
    fehler.value = null
    const a = angaben.value
    if (!a || !props.buchung) {
      vorschau.value = null
      prueft.value = false
      return
    }
    prueft.value = true
    const b = props.buchung
    warten = setTimeout(async () => {
      try {
        const v = await api.klaerenVorschau(b, a, props.beleg?.datei)
        if (nr === lauf) vorschau.value = v
      } catch (e) {
        if (nr === lauf) {
          vorschau.value = null
          fehler.value = fehlerText(e)
        }
      } finally {
        if (nr === lauf) prueft.value = false
      }
    }, 200)
  },
)

const haupt = computed(() => vorschau.value?.buchungen[0] ?? null)
const steuer = computed(() => haupt.value?.posten.filter((p) => p.steuer) ?? [])
const speicherbar = computed(() => !!vorschau.value && !prueft.value && !vorschau.value.immer_fehler)
const alleGleichen = computed({
  get: () => !!info.value && form.auch.length === info.value.gleiche.length,
  set: (an: boolean) => (form.auch = an ? (info.value?.gleiche.map((g) => g.buchung) ?? []) : []),
})

async function senden(a: KlaerenAngaben, summary: string) {
  if (!props.buchung) return
  laeuft.value = true
  fehler.value = null
  try {
    const r = await api.klaeren(props.buchung, a, props.beleg?.datei)
    const v = r.klaerung ?? r
    toast.add({ severity: 'success', summary, detail: commitText(r.commit), life: 5000 })
    if (r.hinweis) toast.add({ severity: 'warn', summary: 'Bitte prüfen', detail: r.hinweis, life: 10000 })
    if (v.nachtrag?.length) toast.add({ severity: 'warn', summary: `UStVA ${v.nachtrag.join(', ')}`, detail: 'Die Steuer hat sich geändert. Verbuche auf der Seite UStVA die Korrektur.', life: 12000 })
    if (r.push_fehler) toast.add({ severity: 'warn', summary: 'Push fehlgeschlagen', detail: `Der Commit ist lokal gespeichert. ${r.push_fehler}`, life: 10000 })
    allesLaden()
    emit('fertig')
  } catch (e) {
    fehler.value = fehlerText(e)
  } finally {
    laeuft.value = false
  }
}

function speichern() {
  if (!angaben.value || !speicherbar.value) return
  const n = vorschau.value!.buchungen.length
  // the warning about the closed quarter is on screen at this point
  senden({ ...angaben.value, nachtrag_ok: vorschau.value!.nachtrag.length > 0 }, props.beleg ? 'Beleg zugeordnet, Buchung geklärt' : n > 1 ? `${n} Buchungen geklärt` : 'Gespeichert')
}

/** Back to "ungeklärt"; changes the VAT as well, so a closed quarter needs a second click. */
const zurueckFragen = ref<string[] | null>(null)
watch(() => props.buchung, () => (zurueckFragen.value = null))
async function zuruecksetzen() {
  if (!props.buchung) return
  if (!zurueckFragen.value) {
    try {
      const v = await api.klaerenVorschau(props.buchung, { zuruecksetzen: true })
      if (v.nachtrag.length) {
        zurueckFragen.value = v.nachtrag
        return
      }
    } catch (e) {
      fehler.value = fehlerText(e)
      return
    }
  }
  senden({ zuruecksetzen: true, nachtrag_ok: !!zurueckFragen.value }, 'Wieder ungeklärt')
}
</script>

<template>
  <Dialog
    :visible="!!buchung"
    modal
    header="Wofür war das?"
    :style="{ width: 'min(34rem, 96vw)' }"
    class="kl-dialog"
    @update:visible="emit('schliessen')"
  >
    <div v-if="!info && !fehler" class="kl-form"><Skeleton height="3rem" /><Skeleton height="2.5rem" /><Skeleton height="2.5rem" /></div>
    <Message v-if="fehler && !info" severity="error" :closable="false">{{ fehler }}</Message>
    <form v-if="info" class="kl-form" @submit.prevent="speichern">
      <div class="kl-buchung">
        <div class="kl-zeile">
          <strong>{{ info.payee || 'Ohne Empfänger' }}</strong>
          <Geld :wert="info.betrag" stark />
        </div>
        <div class="leise klein kl-umbruch">{{ datum(info.datum) }} · {{ info.text }}</div>
        <div v-if="beleg" class="klein kl-umbruch"><i class="pi pi-receipt" aria-hidden="true" /> Beleg: {{ beleg.titel }}</div>
      </div>

      <div v-if="info.bestaetigbar" class="kl-passt">
        <span>Steht schon auf {{ info.posten.filter((p) => !p.steuer).map((p) => `„${p.name}“`).join(' und ') }}.</span>
        <Button type="button" label="Passt so" icon="pi pi-check" :loading="laeuft" @click="senden({ bestaetigen: true }, 'Buchung geklärt')" />
      </div>
      <Message v-if="info.aufgeteilt" severity="info" :closable="false">
        Diese Buchung ist auf mehrere Konten aufgeteilt. Wenn du hier ein Konto wählst, ersetzt es die Aufteilung.
      </Message>

      <div v-if="!neuAnlegen" class="kl-feld">
        <div v-if="vorschlaege.length" class="kl-chips" role="group" aria-label="Vorschläge">
          <Button
            v-for="v in vorschlaege"
            :key="v.konto"
            type="button"
            :label="v.name"
            :icon="form.konto === v.konto ? 'pi pi-check' : 'pi pi-history'"
            :outlined="form.konto !== v.konto"
            size="small"
            class="kl-chip tippbar"
            :title="v.grund"
            @click="form.konto = v.konto"
          />
        </div>
        <Select
          v-model="form.konto"
          :options="gruppen"
          option-group-label="label"
          option-group-children="items"
          option-label="name"
          option-value="konto"
          filter
          auto-filter-focus
          :filter-fields="['name', 'skr04']"
          filter-placeholder="Suchen, z. B. Software"
          placeholder="Bitte wählen"
          aria-label="Wofür war das?"
          scroll-height="18rem"
          class="kl-wahl"
          :overlay-style="{ maxWidth: 'min(32rem, 92vw)' }"
        >
          <template #option="{ option }">
            <span class="kl-option"><span>{{ option.name }}</span><span v-if="option.skr04" class="leise klein">{{ option.skr04 }}</span></span>
          </template>
        </Select>
        <Button type="button" label="Nichts Passendes dabei? Neu anlegen" icon="pi pi-plus" text size="small" class="kl-link tippbar" @click="neuAnlegen = true" />
      </div>
      <div v-else class="kl-feld">
        <div class="beleg-formular">
          <label class="breit">Neue Ausgabenart <InputText v-model="form.name" placeholder="z. B. Bürobedarf" maxlength="120" autofocus /></label>
          <label class="breit">SKR04-Nummer (optional, falls du sie kennst) <InputText v-model="form.skr04" inputmode="numeric" maxlength="8" /></label>
        </div>
        <Button type="button" label="Zurück zur Liste" icon="pi pi-arrow-left" text size="small" class="kl-link tippbar" @click="neuAnlegen = false" />
      </div>

      <div class="kl-feld">
        <span id="kl-ust" class="kl-beschriftung">Umsatzsteuer auf der Rechnung</span>
        <SelectButton v-model="ust" :options="saetze" option-label="label" option-value="wert" :allow-empty="false" :disabled="!!ustFest" aria-labelledby="kl-ust" class="kl-ust" />
        <span v-if="ustHinweis" class="leise klein">{{ ustHinweis }}</span>
      </div>

      <Message v-if="vorschau?.nachtrag.length || zurueckFragen" severity="warn" :closable="false">
        Die UStVA {{ (zurueckFragen ?? vorschau!.nachtrag).join(', ') }} ist schon verbucht und ändert sich dadurch. Nach dem Speichern musst du auf der Seite
        <RouterLink to="/ustva">UStVA</RouterLink> die Korrektur verbuchen und beim Finanzamt berichtigen.
      </Message>

      <label v-if="info.text_aenderbar" class="kl-feld">
        <span class="kl-beschriftung">Beschreibung</span>
        <InputText v-model="form.text" maxlength="200" />
      </label>

      <dl v-if="haupt" class="kl-aufteilung" :class="{ 'kl-alt': prueft }" aria-live="polite">
        <template v-for="p in haupt.posten" :key="p.konto">
          <dt>{{ p.steuer ? (p.konto.startsWith('Assets:') ? 'Vorsteuer' : 'Umsatzsteuer') : p.name }}<span v-if="!p.steuer && steuer.length" class="leise"> (netto)</span></dt>
          <dd><Geld :wert="Math.abs(num(p.betrag))" /></dd>
        </template>
        <template v-if="steuer.length">
          <dt class="kl-summe">Gesamt</dt>
          <dd class="kl-summe"><Geld :wert="Math.abs(num(haupt.betrag))" stark /></dd>
        </template>
      </dl>

      <div v-if="info.gleiche.length" class="kl-feld">
        <label class="kl-haken">
          <Checkbox v-model="alleGleichen" binary :indeterminate="form.auch.length > 0 && !alleGleichen" />
          <span>Auch für {{ info.gleiche.length === 1 ? 'eine weitere ungeklärte Buchung' : `${info.gleiche.length} weitere ungeklärte Buchungen` }} von {{ info.empfaenger }}</span>
        </label>
        <ul class="kl-gleiche">
          <li v-for="g in info.gleiche" :key="g.buchung">
            <label class="kl-haken">
              <Checkbox v-model="form.auch" :value="g.buchung" />
              <span class="klein kl-umbruch">{{ datum(g.datum) }} · <Geld :wert="g.betrag" /> <span class="leise">{{ g.text }}</span></span>
            </label>
          </li>
        </ul>
      </div>

      <div class="kl-feld">
        <label class="kl-haken" :class="{ 'kl-aus': !info.empfaenger }">
          <Checkbox v-model="form.immer" binary :disabled="!info.empfaenger" />
          <span>Bei {{ info.empfaenger ?? (info.payee || 'diesem Empfänger') }} immer so</span>
        </label>
        <span v-if="!info.empfaenger" class="leise klein">{{ info.empfaenger_grund }}</span>
        <span v-else-if="form.immer" class="leise klein">
          Gilt künftig für jede {{ einnahme ? 'Einnahme von' : 'Zahlung an' }} Empfänger, deren Name bei der Bank mit „{{ info.empfaenger }}“ beginnt.
        </span>
        <Message v-if="vorschau?.immer_fehler" severity="error" :closable="false">{{ vorschau.immer_fehler }}</Message>
      </div>

      <Message v-for="h in vorschau?.hinweise ?? []" :key="h" severity="warn" :closable="false">{{ h }}</Message>
      <Message v-if="fehler" severity="error" :closable="false">{{ fehler }}</Message>
      <!-- Enter in a text field submits -->
      <button type="submit" hidden />
    </form>
    <template #footer>
      <div class="kl-fuss">
        <Button
          v-if="info && !info.ungeklaert && !beleg"
          :label="zurueckFragen ? 'Trotzdem zurücksetzen' : 'Wieder auf „Ungeklärt“'"
          icon="pi pi-undo"
          text
          severity="secondary"
          :disabled="laeuft"
          class="kl-zurueck"
          @click="zuruecksetzen"
        />
        <Button label="Abbrechen" text severity="secondary" @click="emit('schliessen')" />
        <Button :label="vorschau?.nachtrag.length ? 'Trotzdem speichern' : beleg ? 'Zuordnen' : 'Speichern'" icon="pi pi-check" :disabled="!speicherbar" :loading="laeuft" @click="speichern" />
      </div>
    </template>
  </Dialog>
</template>

<style scoped>
.kl-form { display: flex; flex-direction: column; gap: 1rem; }
.kl-buchung { padding: 0.75rem 0.9rem; border-radius: 8px; background: color-mix(in srgb, var(--text) 5%, transparent); }
.kl-zeile { display: flex; justify-content: space-between; gap: 1rem; }
.kl-umbruch { overflow-wrap: anywhere; }
.kl-passt { display: flex; align-items: center; justify-content: space-between; gap: 0.75rem; flex-wrap: wrap; }
.kl-feld { display: flex; flex-direction: column; gap: 0.4rem; min-width: 0; }
.kl-beschriftung { font-size: 0.85rem; color: var(--text-leise); }
.kl-chips { display: flex; flex-wrap: wrap; gap: 0.4rem; }
.kl-chip { max-width: 100%; }
.kl-wahl { width: 100%; }
.kl-option { display: flex; justify-content: space-between; gap: 1rem; width: 100%; white-space: normal; }
.kl-link { align-self: flex-start; margin-left: -0.5rem; }
.kl-ust { display: flex; }
.kl-ust :deep(.p-togglebutton) { flex: 1; min-height: 2.5rem; }
.kl-aufteilung { display: grid; grid-template-columns: 1fr auto; gap: 0.3rem 1rem; margin: 0; padding: 0.75rem 0.9rem; border: 1px solid var(--rand); border-radius: 8px; }
.kl-aufteilung dd { margin: 0; text-align: right; }
.kl-summe { border-top: 1px solid var(--rand); padding-top: 0.3rem; font-weight: 600; }
.kl-alt { opacity: 0.55; }
.kl-haken { display: flex; gap: 0.6rem; align-items: flex-start; cursor: pointer; padding: 0.2rem 0; }
.kl-haken > :first-child { flex: none; margin-top: 0.05rem; }
.kl-aus { color: var(--text-leise); cursor: default; }
.kl-gleiche { list-style: none; margin: 0; padding: 0 0 0 1.75rem; max-height: 11rem; overflow-y: auto; }
.kl-fuss { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 0.5rem; width: 100%; }
.kl-zurueck { margin-right: auto; }
@media (pointer: coarse) { .kl-haken { padding: 0.5rem 0; } }
</style>
