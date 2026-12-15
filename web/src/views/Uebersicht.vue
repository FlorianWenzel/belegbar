<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { RouterLink } from 'vue-router'
import DataTable from 'primevue/datatable'
import Column from 'primevue/column'
import Tag from 'primevue/tag'
import Button from 'primevue/button'
import Skeleton from 'primevue/skeleton'
import KlaerenDialog from '../components/KlaerenDialog.vue'
import Geld from '../components/Geld.vue'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { api, fehlerText, istOffline, type KontoSaldo, type Salden, type UStVA } from '../api'
import { gitStore, statusStore, statusLaden } from '../store'
import { aktuellesJahr, aktuellesQuartal, datum, num } from '../format'

const jahr = aktuellesJahr()
const quartal = aktuellesQuartal()

const salden = ref<Salden | null>(null)
const saldenVorjahr = ref<Salden | null>(null) // balances at Jan 1 of the current year
const ustva = ref<UStVA | null>(null)
const laedt = ref(false)
const fehler = ref<string | null>(null)
const offline = ref(false)

async function laden() {
  laedt.value = true
  fehler.value = null
  offline.value = false
  const [s, sv, u] = await Promise.allSettled([
    api.salden(),
    api.salden(`${jahr}-01-01`),
    api.ustva(jahr, quartal),
    statusLaden(),
  ])
  if (s.status === 'fulfilled') salden.value = s.value
  if (sv.status === 'fulfilled') saldenVorjahr.value = sv.value
  if (u.status === 'fulfilled') ustva.value = u.value
  const erster = [s, sv, u].find((r) => r.status === 'rejected') as PromiseRejectedResult | undefined
  if (erster) {
    fehler.value = fehlerText(erster.reason)
    offline.value = istOffline(erster.reason)
  }
  laedt.value = false
}

onMounted(laden)

/** booking open in the dialog "Wofür war das?" */
const klaeren = ref<string | null>(null)
function geklaert() {
  klaeren.value = null
  laden()
}

function summe(konten: KontoSaldo[] | undefined, praefix: string): number {
  return (konten ?? []).filter((k) => k.konto.startsWith(praefix)).reduce((a, k) => a + num(k.saldo), 0)
}
function saldo(konten: KontoSaldo[] | undefined, konto: string): number {
  return num(konten?.find((k) => k.konto === konto)?.saldo)
}

const konten = computed(() => statusStore.status?.konten)
const firmenname = computed(() => statusStore.status?.firma.name)

const kennzahlen = computed(() => {
  const k = salden.value?.konten
  if (!k) return null
  const v = saldenVorjahr.value?.konten ?? []
  const aufwand = summe(k, 'Expenses:') - summe(v, 'Expenses:')
  const ertrag = summe(k, 'Income:') - summe(v, 'Income:')
  // Beancount: income negative, expenses positive → result = -(income + expenses)
  const ergebnis = -(aufwand + ertrag)
  return {
    bank: saldo(k, konten.value?.bank ?? ''),
    bankName: k.find((x) => x.konto === konten.value?.bank)?.name || konten.value?.bank || '',
    ust: saldo(k, konten.value?.ust_forderung ?? '') + saldo(k, konten.value?.vorsteuer_19 ?? ''),
    eigenkapital: -summe(k, 'Equity:') + ergebnis,
    ergebnis,
    aufwand,
  }
})

const status = computed(() => statusStore.status)
/** next deadlines, soonest first */
const fristen = computed(() => (status.value?.fristen ?? []).slice(0, 5))
function inTagen(tage: number): string {
  if (tage < 0) return tage === -1 ? 'seit gestern überfällig' : `seit ${-tage} Tagen überfällig`
  return tage === 0 ? 'heute' : tage === 1 ? 'morgen' : `in ${tage} Tagen`
}
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>Übersicht</h1>
      <p><template v-if="firmenname">{{ firmenname }} · </template>Geschäftsjahr {{ jahr }}</p>
    </div>
    <div class="werkzeuge">
      <Button icon="pi pi-refresh" label="Aktualisieren" severity="secondary" text :loading="laedt" @click="laden" />
    </div>
  </header>

  <Fehlermeldung v-if="fehler" :text="fehler" :offline="offline" @retry="laden" />

  <!-- Key figures -->
  <section class="kennzahlen" aria-label="Kennzahlen">
    <div class="panel kennzahl">
      <span class="label">Bankguthaben</span>
      <Skeleton v-if="!kennzahlen" height="2rem" width="8rem" />
      <span v-else class="wert"><Geld :wert="kennzahlen.bank" /></span>
      <span v-if="kennzahlen" class="hinweis">{{ kennzahlen.bankName }}</span>
    </div>
    <div class="panel kennzahl">
      <span class="label">USt-Forderung</span>
      <Skeleton v-if="!kennzahlen" height="2rem" width="8rem" />
      <span v-else class="wert"><Geld :wert="kennzahlen.ust" /></span>
      <span class="hinweis">Erstattungsanspruch + Vorsteuer 19 %</span>
    </div>
    <div class="panel kennzahl">
      <span class="label">Eigenkapital</span>
      <Skeleton v-if="!kennzahlen" height="2rem" width="8rem" />
      <span v-else class="wert"><Geld :wert="kennzahlen.eigenkapital" /></span>
      <span v-if="kennzahlen" class="hinweis">inkl. Ergebnis {{ jahr }}: <Geld :wert="kennzahlen.ergebnis" /></span>
    </div>
    <div class="panel kennzahl">
      <span class="label">Aufwand {{ jahr }}</span>
      <Skeleton v-if="!kennzahlen" height="2rem" width="8rem" />
      <span v-else class="wert"><Geld :wert="kennzahlen.aufwand" /></span>
      <span class="hinweis">Summe Aufwandskonten seit 01.01.</span>
    </div>
  </section>

  <div class="zwei-spalten">
    <!-- Balances -->
    <section class="panel flach">
      <div class="panel-kopf">
        <h2>Salden</h2>
        <span v-if="salden" class="leise klein">Stand {{ datum(salden.datum) }}</span>
      </div>
      <DataTable :value="salden?.konten ?? []" :loading="laedt && !salden" size="small" data-key="konto" class="mt-2">
        <template #empty><span class="leise">Keine Salden vorhanden.</span></template>
        <Column field="skr04" header="SKR04" style="width: 5.5rem">
          <template #body="{ data }"><span class="mono">{{ data.skr04 }}</span></template>
        </Column>
        <Column field="name" header="Konto">
          <template #body="{ data }">
            <div>{{ data.konto === konten?.ungeklaert ? 'Ungeklärt' : data.name || data.konto }}</div>
            <div class="leise klein mono">{{ data.konto }}</div>
          </template>
        </Column>
        <Column field="saldo" header-class="zahl" body-class="zahl">
          <template #header><span class="zahl-kopf">Saldo</span></template>
          <template #body="{ data }"><Geld :wert="data.saldo" /></template>
        </Column>
        <template v-if="salden" #footer>
          <div class="zahl">Summe: <Geld :wert="salden.summe" stark /></div>
        </template>
      </DataTable>
    </section>

    <div class="raster">
      <!-- Status -->
      <section class="panel">
        <div class="panel-kopf">
          <h2>Status</h2>
          <span v-if="status" class="leise klein">{{ status.buchungen }} Buchungen · {{ status.saldenpruefungen }} Saldenprüfungen</span>
        </div>
        <Skeleton v-if="!status && statusStore.laedt" height="1.5rem" />
        <template v-else-if="status">
          <div v-if="status.fehler.length === 0" class="ok-zeile">
            <i class="pi pi-check-circle" /> 0 Fehler – Journal ist konsistent
          </div>
          <template v-else>
            <div class="ok-zeile" style="color: var(--negativ)">
              <i class="pi pi-times-circle" /> {{ status.fehler.length }} Fehler
            </div>
            <ul class="liste">
              <li v-for="(f, i) in status.fehler" :key="i">
                <span class="mono leise">{{ f.datei }}:{{ f.zeile }}</span>
                <span>{{ f.meldung }}</span>
              </li>
            </ul>
          </template>

          <ul v-if="status.warnungen?.length || gitStore.status?.warnung" class="liste warnungen">
            <li v-for="(w, i) in status.warnungen" :key="'w' + i"><i class="pi pi-exclamation-triangle" /> <span>{{ w }}</span></li>
            <li v-if="gitStore.status?.warnung"><i class="pi pi-exclamation-triangle" /> <span>git: {{ gitStore.status.warnung }}</span></li>
          </ul>
          <h3 class="klein" style="margin: 1.25rem 0 0.25rem; font-weight: 600">
            Ungeklärt
            <Tag v-if="status.offen.length" :value="String(status.offen.length)" severity="warn" rounded class="ml-1" />
          </h3>
          <p v-if="status.offen.length === 0" class="leise klein" style="margin: 0">Bei allen Buchungen steht fest, wofür sie waren.</p>
          <ul v-else class="liste">
            <li v-for="o in status.offen" :key="o.buchung" class="ungeklaert">
              <div>
                <div><strong>{{ o.payee }}</strong> <Geld :wert="o.betrag" /></div>
                <div class="leise klein">{{ datum(o.datum) }} · {{ o.text }}</div>
              </div>
              <Button v-if="o.klaerbar" label="Klären" size="small" outlined class="tippbar" :aria-label="`Klären: ${o.payee}`" @click="klaeren = o.buchung" />
            </li>
          </ul>
          <RouterLink v-if="status.offen.length" :to="{ path: '/journal', query: { ungeklaert: '1' } }" class="klein">Im Journal ansehen →</RouterLink>
          <h3 class="klein" style="margin: 1.25rem 0 0.25rem; font-weight: 600">Belege</h3>
          <p class="leise klein" style="margin: 0">
            <template v-if="status.ohne_beleg || status.belege_offen">
              {{ status.ohne_beleg }} Buchung(en) ohne Beleg · {{ status.belege_offen }} Beleg(e) ohne Buchung
            </template>
            <template v-else>Alle Aufwandsbuchungen haben einen Beleg.</template>
          </p>
          <RouterLink to="/belege" class="klein">Zu den Belegen →</RouterLink>
        </template>
      </section>

      <!-- Deadlines -->
      <section v-if="fristen.length" class="panel">
        <div class="panel-kopf"><h2>Fristen</h2></div>
        <ul class="liste">
          <li v-for="f in fristen" :key="f.titel + f.datum">
            <span class="leise" style="font-variant-numeric: tabular-nums">{{ datum(f.datum) }}</span>
            <RouterLink v-if="f.art === 'ustva'" to="/ustva">{{ f.titel }}</RouterLink>
            <span v-else>{{ f.titel }}</span>
            <span class="klein" :class="f.tage < 0 ? 'ueberfaellig' : f.tage <= 14 ? 'bald' : 'leise'">{{ inTagen(f.tage) }}</span>
          </li>
        </ul>
      </section>

      <!-- Current quarter UStVA -->
      <section class="panel">
        <div class="panel-kopf">
          <h2>UStVA Q{{ quartal }}/{{ jahr }}</h2>
          <Tag v-if="ustva" :value="ustva.gebucht ? 'verbucht' : 'offen'" :severity="ustva.gebucht ? 'success' : 'warn'" />
        </div>
        <Skeleton v-if="!ustva && laedt" height="4rem" />
        <template v-else-if="ustva">
          <p class="leise klein" style="margin: 0 0 0.75rem">{{ datum(ustva.von) }} – {{ datum(ustva.bis) }} · Abgabe bis {{ datum(ustva.frist) }}</p>
          <dl class="ustva-mini">
            <dt>Kz. 66 Vorsteuer</dt>
            <dd><Geld :wert="ustva.kz66" /></dd>
            <dt>Kz. 83 {{ num(ustva.kz83) < 0 ? 'Erstattung' : 'Vorauszahlung' }}</dt>
            <dd><Geld :wert="ustva.kz83" stark /></dd>
          </dl>
        </template>
        <RouterLink :to="{ path: '/ustva', query: { jahr, quartal } }" class="klein">Zur UStVA →</RouterLink>
      </section>
    </div>
  </div>

  <KlaerenDialog :buchung="klaeren" @schliessen="klaeren = null" @fertig="geklaert" />
</template>

<style scoped>
.liste .ungeklaert { flex-wrap: nowrap; align-items: center; justify-content: space-between; }
.ungeklaert > div { min-width: 0; overflow-wrap: anywhere; }
.ungeklaert .p-button { flex: none; }
.warnungen { color: var(--p-amber-600, #b45309); }
.ueberfaellig { color: var(--negativ); font-weight: 600; }
.bald { color: var(--p-amber-600, #b45309); font-weight: 600; }
.ustva-mini { display: grid; grid-template-columns: 1fr auto; gap: 0.4rem 1rem; margin: 0 0 1rem; }
.ustva-mini dt { color: var(--text-leise); }
.ustva-mini dd { margin: 0; text-align: right; }
.ml-1 { margin-left: 0.35rem; }
.mt-2 { margin-top: 0.5rem; }
</style>
