<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import DataTable from 'primevue/datatable'
import Column from 'primevue/column'
import Tag from 'primevue/tag'
import Select from 'primevue/select'
import InputText from 'primevue/inputtext'
import IconField from 'primevue/iconfield'
import InputIcon from 'primevue/inputicon'
import Button from 'primevue/button'
import ToggleButton from 'primevue/togglebutton'
import KlaerenDialog from '../components/KlaerenDialog.vue'
import Geld from '../components/Geld.vue'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { useToast } from 'primevue/usetoast'
import { api, commitText, fehlerText, istOffline, type Buchung, type Posting } from '../api'
import { aktuellesJahr, betragOhneWaehrung, datum, num } from '../format'
import { t } from '../sprache/index.ts'
import { allesLaden, statusLaden, statusStore } from '../store'

interface Zeile extends Buchung {
  key: string
  betrag: number
  suchtext: string
}

const route = useRoute()
const router = useRouter()

const jetzt = aktuellesJahr()
const jahre = Array.from({ length: 6 }, (_, i) => jetzt - i)
const jahr = ref<number>(Number(route.query.jahr) || jetzt)
const suche = ref('')
const nurUngeklaert = ref(route.query.ungeklaert === '1')
/** booking open in the dialog "Wofür war das?" */
const klaeren = ref<string | null>(null)

const buchungen = ref<Buchung[]>([])
const kontoNamen = ref<Record<string, { name: string; skr04: string }>>({})
const laedt = ref(false)
const fehler = ref<string | null>(null)
const offline = ref(false)
const expanded = ref<Record<string, boolean>>({})

/** Bank-side posting if present, otherwise the posting with the largest absolute amount. */
function hauptBetrag(p: Posting[]): number {
  const bankKonto = statusStore.status?.konten.bank
  const bank = p.find((x) => (bankKonto ? x.konto === bankKonto : x.konto.startsWith('Assets:Bank')))
  if (bank) return num(bank.betrag)
  let best = 0
  for (const x of p) if (Math.abs(num(x.betrag)) > Math.abs(best)) best = num(x.betrag)
  return best
}

const zeilen = computed<Zeile[]>(() =>
  buchungen.value.map((b) => {
    const betrag = hauptBetrag(b.postings)
    return {
      ...b,
      key: `${b.datei}:${b.zeile}`,
      betrag,
      suchtext: [
        datum(b.datum),
        b.payee,
        b.text,
        b.ungeklaert ? t.value.journal.suchwortUngeklaert : t.value.journal.suchwortGeklaert,
        betragOhneWaehrung(betrag),
        ...b.postings.map((p) => `${p.konto} ${kontoName(p.konto) ?? ''}`),
        ...Object.entries(b.meta).map(([k, v]) => `${k} ${v}`),
      ]
        .join(' ')
        .toLowerCase(),
    }
  }),
)

const gefiltert = computed(() => {
  const teile = suche.value.toLowerCase().split(/\s+/).filter(Boolean)
  return zeilen.value.filter(
    (z) => (!nurUngeklaert.value || z.ungeklaert) && teile.every((teil) => z.suchtext.includes(teil)),
  )
})

const anzahlUngeklaert = computed(() => buchungen.value.filter((b) => b.ungeklaert).length)
const summeGefiltert = computed(() => gefiltert.value.reduce((a, z) => a + z.betrag, 0))

async function laden() {
  laedt.value = true
  fehler.value = null
  offline.value = false
  try {
    buchungen.value = await api.buchungen(jahr.value)
    expanded.value = {}
  } catch (e) {
    buchungen.value = []
    fehler.value = fehlerText(e)
    offline.value = istOffline(e)
  } finally {
    laedt.value = false
  }
}

async function kontenLaden() {
  try {
    const [s] = await Promise.all([api.salden(), statusStore.status ? null : statusLaden()])
    kontoNamen.value = Object.fromEntries(s.konten.map((k) => [k.konto, { name: k.name, skr04: k.skr04 }]))
  } catch {
    /* optional – names are only decoration */
  }
}
function kontoName(konto: string): string | undefined {
  const k = kontoNamen.value[konto]
  return k && konto === statusStore.status?.konten.ungeklaert ? t.value.allgemein.ungeklaert : k?.name
}

watch(jahr, (j) => {
  router.replace({ query: { ...route.query, jahr: String(j) } })
  laden()
})

onMounted(() => {
  laden()
  kontenLaden()
})

function zeilenKlasse(z: Zeile) {
  return z.ungeklaert ? 'zeile-pruefen' : undefined
}

async function geklaert() {
  klaeren.value = null
  await laden()
  kontenLaden()
}

const toast = useToast()
const loest = ref<string | null>(null)
/** Undo the link between receipt and booking; the receipt goes back to the inbox. */
async function loesen(datei: string) {
  loest.value = datei
  try {
    const r = await api.belegLoesen(datei)
    toast.add({ severity: 'success', summary: t.value.journal.zuordnungGeloest, detail: [t.value.journal.wiederImEingang, commitText(r.commit)].filter(Boolean).join(' · '), life: 5000 })
    allesLaden()
    await laden()
  } catch (e) {
    toast.add({ severity: 'error', summary: t.value.journal.nichtGeloest, detail: fehlerText(e), life: 8000 })
  } finally {
    loest.value = null
  }
}

const metaAusblenden = new Set(['filename', 'lineno'])
function metaEintraege(m: Record<string, string>) {
  return Object.entries(m).filter(([k]) => !metaAusblenden.has(k))
}
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>{{ t.journal.titel }}</h1>
      <p>
        {{ t.journal.anzahl(buchungen.length, jahr) }}
        <template v-if="anzahlUngeklaert"> · <span style="color: var(--p-amber-600)">{{ t.journal.ungeklaert(anzahlUngeklaert) }}</span></template>
      </p>
    </div>
    <div class="werkzeuge">
      <Select v-model="jahr" :options="jahre" :aria-label="t.allgemein.jahr" style="width: 7rem" />
      <ToggleButton
        v-model="nurUngeklaert"
        :on-label="t.journal.nurUngeklaerte"
        :off-label="t.journal.nurUngeklaerte"
        on-icon="pi pi-filter-fill"
        off-icon="pi pi-filter"
        :disabled="!anzahlUngeklaert && !nurUngeklaert"
      />
      <IconField>
        <InputIcon class="pi pi-search" />
        <InputText v-model="suche" :placeholder="t.journal.suchenPlatzhalter" :aria-label="t.journal.suchen" class="suchfeld" />
      </IconField>
      <Button icon="pi pi-refresh" severity="secondary" text :loading="laedt" :aria-label="t.allgemein.neuLaden" v-tooltip.bottom="t.allgemein.neuLaden" @click="laden" />
    </div>
  </header>

  <Fehlermeldung v-if="fehler" :text="fehler" :offline="offline" @retry="laden" />

  <section class="panel flach">
    <DataTable
      v-model:expanded-rows="expanded"
      :value="gefiltert"
      data-key="key"
      :loading="laedt"
      :row-class="zeilenKlasse"
      sort-field="datum"
      :sort-order="-1"
      size="small"
      paginator
      :rows="50"
      :rows-per-page-options="[25, 50, 100, 500]"
      paginator-template="FirstPageLink PrevPageLink PageLinks NextPageLink LastPageLink RowsPerPageDropdown"
      scrollable
      class="journal"
    >
      <template #empty>
        <div class="leise" style="padding: 1rem 0">
          {{ suche || nurUngeklaert ? t.journal.keineTreffer : t.journal.keineBuchungen(jahr) }}
        </div>
      </template>

      <Column expander style="width: 2.5rem" />
      <Column field="ungeklaert" :header="t.journal.status" sortable style="width: 7rem" header-class="nur-breit" body-class="nur-breit">
        <template #body="{ data }">
          <Tag v-if="!data.ungeklaert" :value="t.allgemein.geklaert" severity="success" />
          <Tag v-else :value="t.allgemein.ungeklaert" severity="warn" />
        </template>
      </Column>
      <Column field="datum" :header="t.allgemein.datum" sortable style="width: 7rem">
        <template #body="{ data }"><span style="white-space: nowrap">{{ datum(data.datum) }}</span></template>
      </Column>
      <Column field="payee" :header="t.journal.empfaengerZahler" sortable>
        <template #body="{ data }">
          <div class="payee">{{ data.payee }}</div>
          <div class="leise klein nur-schmal">{{ data.text }}</div>
          <div v-if="data.ungeklaert" class="klaeren-zeile">
            <Tag :value="t.allgemein.ungeklaert" severity="warn" class="nur-schmal" />
            <Button v-if="data.klaerbar" :label="t.allgemein.klaeren" size="small" outlined class="tippbar" :aria-label="t.allgemein.klaerenVon(data.payee)" @click="klaeren = data.schluessel" />
          </div>
        </template>
      </Column>
      <Column field="text" :header="t.journal.buchungstext" header-class="nur-breit" body-class="nur-breit">
        <template #body="{ data }"><span class="leise">{{ data.text }}</span></template>
      </Column>
      <Column field="betrag" sortable header-class="zahl" body-class="zahl" style="width: 8.5rem">
        <template #header><span class="zahl-kopf">{{ t.allgemein.betrag }}</span></template>
        <template #body="{ data }"><Geld :wert="data.betrag" /></template>
      </Column>
      <Column style="width: 4.5rem" header-class="nur-breit" body-class="zahl symbole nur-breit">
        <template #body="{ data }">
          <a
            v-for="b in data.belege"
            :key="b.datei"
            :href="b.url ?? undefined"
            target="_blank"
            rel="noopener"
            class="beleg-link"
            :aria-label="t.journal.belegOeffnenVon(data.payee)"
            v-tooltip.left="t.journal.belegOeffnen"
          >
            <i class="pi pi-receipt" />
          </a>
          <a
            v-if="data.beleg_url"
            :href="data.beleg_url"
            target="_blank"
            rel="noopener"
            class="beleg-link"
            :aria-label="t.journal.auszugOeffnenVon(data.payee)"
            v-tooltip.left="t.journal.auszugOeffnen"
          >
            <i class="pi pi-file-pdf" />
          </a>
        </template>
      </Column>

      <template #expansion="{ data }">
        <div class="details">
          <table class="postings">
            <thead>
              <tr><th>{{ t.allgemein.konto }}</th><th class="zahl">{{ t.allgemein.betrag }}</th></tr>
            </thead>
            <tbody>
              <tr v-for="(p, i) in data.postings" :key="i">
                <td>
                  <span v-if="kontoNamen[p.konto]?.skr04" class="mono leise">{{ kontoNamen[p.konto].skr04 }} </span>
                  {{ kontoName(p.konto) || p.konto }}
                  <div v-if="kontoName(p.konto)" class="mono leise klein">{{ p.konto }}</div>
                </td>
                <td class="zahl"><Geld :wert="p.betrag" /></td>
              </tr>
            </tbody>
          </table>
          <div v-if="data.klaerbar" class="quelle">
            <Button
              :label="data.ungeklaert ? t.allgemein.wofuer : t.journal.zuordnungAendern"
              :icon="data.ungeklaert ? 'pi pi-question-circle' : 'pi pi-pencil'"
              size="small"
              outlined
              @click="klaeren = data.schluessel"
            />
          </div>
          <dl v-if="metaEintraege(data.meta).length" class="meta">
            <template v-for="[k, v] in metaEintraege(data.meta)" :key="k">
              <dt>{{ k }}</dt>
              <dd>{{ v }}</dd>
            </template>
          </dl>
          <ul v-if="data.belege.length" class="liste quelle">
            <li v-for="b in data.belege" :key="b.datei">
              <a :href="b.url ?? undefined" target="_blank" rel="noopener" class="mono umbruch">{{ b.datei }}</a>
              <Button
                v-if="!data.meta.auslage"
                :label="t.journal.zuordnungLoesen"
                icon="pi pi-link"
                severity="secondary"
                text
                size="small"
                :loading="loest === b.datei"
                @click="loesen(b.datei)"
              />
            </li>
          </ul>
          <!-- auf Handys fehlt die Spalte mit den Symbolen -->
          <a v-if="data.beleg_url" :href="data.beleg_url" target="_blank" rel="noopener" class="nur-schmal quelle">{{ t.journal.auszugOeffnen }}</a>
          <p class="leise klein mono quelle">{{ data.datei }}:{{ data.zeile }}</p>
        </div>
      </template>

      <template #footer>
        <div class="fuss leise klein">
          <span>{{ t.journal.gefiltert(gefiltert.length, buchungen.length) }}</span>
          <span>{{ t.journal.saldoAuswahl }} <Geld :wert="summeGefiltert" stark /></span>
        </div>
      </template>
    </DataTable>
  </section>

  <KlaerenDialog :buchung="klaeren" @schliessen="klaeren = null" @fertig="geklaert" />
</template>

<style scoped>
.suchfeld { width: 14rem; }
.payee { font-weight: 500; }
.beleg-link { color: var(--text-leise); display: inline-flex; padding: 0.25rem; border-radius: 6px; }
.beleg-link:hover { color: var(--p-primary-color); background: color-mix(in srgb, var(--text) 6%, transparent); }
:deep(.symbole) { white-space: nowrap; }
.klaeren-zeile { display: flex; align-items: center; gap: 0.5rem; margin-top: 0.3rem; }
.umbruch { word-break: break-all; }
.details { display: grid; grid-template-columns: minmax(0, 3fr) minmax(0, 2fr); gap: 1rem 2rem; padding: 0.5rem 0.75rem 0.75rem 2.5rem; }
.postings { width: 100%; border-collapse: collapse; }
.postings th { text-align: left; font-weight: 500; color: var(--text-leise); font-size: 0.8rem; padding: 0.25rem 0; border-bottom: 1px solid var(--rand); }
.postings td { padding: 0.35rem 0; vertical-align: top; border-bottom: 1px solid var(--rand); }
.postings td.zahl { padding-left: 1rem; }
.meta { display: grid; grid-template-columns: auto 1fr; gap: 0.25rem 0.75rem; margin: 0; font-size: 0.85rem; align-content: start; }
.meta dt { color: var(--text-leise); }
.meta dd { margin: 0; word-break: break-word; }
.quelle { grid-column: 1 / -1; margin: 0; }
.fuss { display: flex; justify-content: space-between; flex-wrap: wrap; gap: 0.5rem; }
.nur-schmal { display: none; }

@media (max-width: 760px) {
  .suchfeld { width: 100%; }
  .details { grid-template-columns: 1fr; padding-left: 0.5rem; }
  :deep(.nur-breit) { display: none; }
  .nur-schmal { display: block; }
  .klaeren-zeile .nur-schmal { display: inline-flex; }
}
</style>
