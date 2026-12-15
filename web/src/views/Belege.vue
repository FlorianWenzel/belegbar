<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import Button from 'primevue/button'
import Column from 'primevue/column'
import DataTable from 'primevue/datatable'
import Tag from 'primevue/tag'
import { useConfirm } from 'primevue/useconfirm'
import { useToast } from 'primevue/usetoast'
import AuslageDialog from '../components/AuslageDialog.vue'
import BelegDialog from '../components/BelegDialog.vue'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import KlaerenDialog from '../components/KlaerenDialog.vue'
import Geld from '../components/Geld.vue'
import {
  api, appApi, commitText, fehlerText, istOffline,
  type Beleg, type BelegAngaben, type BelegeHinzugefuegt, type BelegeUebersicht, type BelegQuelle, type Versioniert,
} from '../api'
import { allesLaden, appStore, mitNativ } from '../store'
import { datum } from '../format'

const toast = useToast()
const confirm = useConfirm()
const daten = ref<BelegeUebersicht | null>(null)
const laedt = ref(false)
const laeuft = ref(false)
const fehler = ref<string | null>(null)
const offline = ref(false)
const offen = ref<string | null>(null)
const zieht = ref(false)
const eingabe = ref<HTMLInputElement | null>(null)
const auslage = ref(false)
const auslageBeleg = ref<Beleg | null>(null)

const android = computed(() => appStore.app?.plattform === 'android')
const auswahl = computed(() => daten.value?.eingang.find((b) => b.datei === offen.value) ?? null)

const quellen: Record<BelegQuelle, string> = {
  scan: 'Scan', upload: 'Upload', zugferd: 'ZUGFeRD', xrechnung: 'XRechnung', 'email-share': 'Geteilt',
}

async function laden() {
  laedt.value = true
  fehler.value = null
  try {
    daten.value = await api.belege()
  } catch (e) {
    fehler.value = fehlerText(e)
    offline.value = istOffline(e)
  } finally {
    laedt.value = false
  }
}

/** Runs a write, shows the result and reloads; false on failure. */
async function ausfuehren<T extends Versioniert>(f: () => Promise<T>, fertig: (r: T) => { summary: string; detail?: string } | null): Promise<T | null> {
  laeuft.value = true
  try {
    const r = await f()
    const m = fertig(r)
    if (m) toast.add({ severity: 'success', summary: m.summary, detail: [m.detail, commitText(r.commit)].filter(Boolean).join(' · '), life: 5000 })
    if (r.push_fehler) toast.add({ severity: 'warn', summary: 'Push fehlgeschlagen', detail: `Der Commit ist lokal gespeichert. ${r.push_fehler}`, life: 10000 })
    allesLaden()
    await laden()
    return r
  } catch (e) {
    toast.add({ severity: 'error', summary: 'Fehlgeschlagen', detail: fehlerText(e), life: 9000 })
    return null
  } finally {
    laeuft.value = false
  }
}

async function aufnehmen(f: () => Promise<BelegeHinzugefuegt>) {
  const r = await ausfuehren(f, (r) =>
    r.belege.length ? { summary: r.belege.length === 1 ? 'Beleg abgelegt' : `${r.belege.length} Belege abgelegt` } : null,
  )
  if (!r) return
  for (const d of r.doppelt) toast.add({ severity: 'info', summary: 'Schon vorhanden', detail: `${d.name} = ${d.datei}`, life: 7000 })
  for (const h of r.hinweise) toast.add({ severity: 'warn', summary: 'Bitte prüfen', detail: h, life: 10000 })
  // a single new receipt: open it right away to check the data
  if (r.belege.length === 1) offen.value = r.belege[0].datei
}

function hochladen(dateien: FileList | File[] | null | undefined) {
  const liste = Array.from(dateien ?? [])
  if (liste.length && !laeuft.value) aufnehmen(() => api.belegeHinzufuegen(liste))
}
function gewaehlt(e: Event) {
  const i = e.target as HTMLInputElement
  hochladen(i.files)
  i.value = ''
}
function abgelegt(e: DragEvent) {
  zieht.value = false
  hochladen(e.dataTransfer?.files)
}

/** Google ML Kit reports usage data to Google, so ask once before it is ever loaded. */
function mlkitFragen(): Promise<boolean | null> {
  return new Promise((fertig) =>
    confirm.require({
      header: 'Scanner und Texterkennung von Google?',
      message:
        'Belegbar kann Belege mit Google ML Kit scannen und Datum, Betrag und Lieferant auslesen. Das passiert auf deinem Gerät: ' +
        'Bilder und Text werden nicht übertragen. Laut Google sendet ML Kit aber Nutzungs- und Leistungsdaten an Google. ' +
        'Ohne Google machst du ein einfaches Foto und trägst die Angaben selbst ein. Du kannst das in den Einstellungen ändern.',
      icon: 'pi pi-shield',
      acceptProps: { label: 'Google nutzen' },
      rejectProps: { label: 'Ohne Google', severity: 'secondary', outlined: true },
      accept: () => fertig(true),
      reject: () => fertig(false),
      onHide: () => fertig(null), // closed without an answer: ask again next time
    }),
  )
}

async function scannen(art: 'scannen' | 'bilder') {
  if (appStore.app && appStore.app.mlkit === undefined) {
    const ja = await mlkitFragen()
    if (ja === null) return
    try {
      appStore.app = await appApi.geraet({ mlkit: ja })
    } catch (e) {
      toast.add({ severity: 'error', summary: 'Fehlgeschlagen', detail: fehlerText(e), life: 9000 })
      return
    }
  }
  await aufnehmen(() => mitNativ(() => (art === 'scannen' ? appApi.scannen() : appApi.bilder())))
}

/** booking open in the dialog "Wofür war das?", with the receipt to assign in the same step */
const klaeren = ref<{ buchung: string; beleg: { datei: string; titel: string } | null } | null>(null)
async function geklaert() {
  if (klaeren.value?.beleg) offen.value = null
  klaeren.value = null
  await laden()
}

async function zuordnen(datei: string, buchung: string) {
  // unclear booking: ask what it was for and save both together
  const b = daten.value?.eingang.find((x) => x.datei === datei)
  const ziel = daten.value?.ohne_beleg.find((o) => o.buchung === buchung)
  if (b && (ziel?.ungeklaert || b.vorschlaege.some((v) => v.buchung === buchung && v.ungeklaert))) {
    klaeren.value = { buchung, beleg: { datei, titel: b.lieferant || b.original || datei } }
    return
  }
  const r = await ausfuehren(() => api.belegZuordnen(datei, buchung), () => ({ summary: 'Beleg zugeordnet' }))
  if (r) offen.value = null
  if (r?.hinweis) toast.add({ severity: 'warn', summary: 'Bitte prüfen', detail: r.hinweis, life: 10000 })
}

async function speichern(a: BelegAngaben, ignorieren: boolean) {
  const datei = offen.value
  if (!datei) return
  const r = await ausfuehren(() => api.belegAendern(datei, a, ignorieren), () => ({ summary: ignorieren ? 'Beleg ignoriert' : 'Gespeichert' }))
  if (r && ignorieren) offen.value = null
}

function wiederherstellen(b: Beleg) {
  const { datum, betrag, waehrung, lieferant, rechnungsnummer, ust_satz, ust_betrag, notiz } = b
  ausfuehren(() => api.belegAendern(b.datei, { datum, betrag, waehrung, lieferant, rechnungsnummer, ust_satz, ust_betrag, notiz }), () => ({ summary: 'Wieder im Eingang' }))
}

function auslageOeffnen(b: Beleg | null) {
  auslageBeleg.value = b
  offen.value = null
  auslage.value = true
}

// receipts shared to the app arrive in the background
const neuLaden = () => laden()
onMounted(() => {
  laden()
  window.addEventListener('belegbar-geteilt', neuLaden)
})
onBeforeUnmount(() => window.removeEventListener('belegbar-geteilt', neuLaden))
</script>

<template>
  <div @dragover.prevent="zieht = true" @dragleave.self="zieht = false" @drop.prevent="abgelegt">
    <header class="seitenkopf">
      <div>
        <h1>Belege</h1>
        <p>Rechnungen und Quittungen ablegen und den Buchungen zuordnen.</p>
      </div>
      <div class="werkzeuge">
        <Button v-if="android" icon="pi pi-camera" label="Scannen" :loading="laeuft" @click="scannen('scannen')" />
        <Button v-if="android" icon="pi pi-images" label="Bilder" outlined :disabled="laeuft" @click="scannen('bilder')" />
        <Button icon="pi pi-upload" :label="android ? 'Datei' : 'Beleg hinzufügen'" :outlined="android" :loading="laeuft && !android" :disabled="laeuft" @click="eingabe?.click()" />
        <Button icon="pi pi-wallet" label="Private Auslage" outlined :disabled="laeuft" @click="auslageOeffnen(null)" />
        <input ref="eingabe" type="file" multiple hidden accept="application/pdf,image/jpeg,image/png,text/xml,application/xml,.xml" @change="gewaehlt" />
      </div>
    </header>

    <Fehlermeldung v-if="fehler" :text="fehler" :offline="offline" @retry="laden" />

    <section class="panel" :class="{ zieht }">
      <div class="panel-kopf">
        <h2>Belege ohne Buchung <Tag v-if="daten?.eingang.length" :value="String(daten.eingang.length)" severity="warn" rounded /></h2>
        <span class="leise klein nur-maus">Dateien hierher ziehen: PDF, JPG, PNG, XRechnung (XML)</span>
      </div>
      <p v-if="daten && !daten.eingang.length" class="leise" style="margin: 0">Keine offenen Belege.</p>
      <ul v-else class="liste">
        <li v-for="b in daten?.eingang ?? []" :key="b.datei" class="beleg">
          <button type="button" class="beleg-kopf" @click="offen = b.datei">
            <i class="pi" :class="/\.(jpg|png)$/.test(b.datei) ? 'pi-image' : b.datei.endsWith('.xml') ? 'pi-code' : 'pi-file-pdf'" aria-hidden="true" />
            <span class="beleg-text">
              <strong>{{ b.lieferant || b.original || b.datei }}</strong>
              <span class="leise klein">
                {{ b.datum ? datum(b.datum) : 'ohne Datum' }}<template v-if="b.rechnungsnummer"> · {{ b.rechnungsnummer }}</template> · {{ quellen[b.quelle] }}
              </span>
            </span>
            <Tag v-if="b.fehler" value="Begleitdatei defekt" severity="danger" />
            <Geld v-else-if="b.betrag && (b.waehrung ?? 'EUR') === 'EUR'" :wert="b.betrag" stark />
            <span v-else-if="b.betrag" class="geld stark">{{ b.betrag }} {{ b.waehrung }}</span>
            <Tag v-else value="Betrag fehlt" severity="secondary" />
          </button>
          <div v-if="b.vorschlaege.length" class="vorschlag">
            <span class="klein">
              <i class="pi pi-arrow-right" aria-hidden="true" /> {{ datum(b.vorschlaege[0].datum) }} {{ b.vorschlaege[0].payee }}, {{ b.vorschlaege[0].text }}
              <span class="leise">({{ b.vorschlaege[0].gruende.slice(1).join(', ') }})</span>
            </span>
            <Button label="Zuordnen" icon="pi pi-check" size="small" :disabled="laeuft" @click="zuordnen(b.datei, b.vorschlaege[0].buchung)" />
          </div>
        </li>
      </ul>
    </section>

    <section class="panel flach" style="margin-top: 1rem">
      <div class="panel-kopf">
        <h2>Buchungen ohne Beleg <Tag v-if="daten?.ohne_beleg.length" :value="String(daten.ohne_beleg.length)" severity="warn" rounded /></h2>
        
      </div>
      <DataTable :value="daten?.ohne_beleg ?? []" data-key="buchung" size="small" :loading="laedt && !daten" sort-field="datum" :sort-order="-1" paginator :rows="25" :always-show-paginator="false">
        <template #empty><span class="leise">Alle Aufwandsbuchungen haben einen Beleg.</span></template>
        <Column field="datum" header="Datum" sortable style="width: 7rem">
          <template #body="{ data }">{{ datum(data.datum) }}</template>
        </Column>
        <Column field="payee" header="Empfänger" sortable>
          <template #body="{ data }">
            <div>{{ data.payee }}</div>
            <div class="leise klein">{{ data.text }}</div>
            <div v-if="data.ungeklaert" class="ungeklaert">
              <Tag value="Ungeklärt" severity="warn" />
              <Button v-if="data.klaerbar" label="Klären" size="small" outlined class="tippbar" :aria-label="`Klären: ${data.payee}`" @click="klaeren = { buchung: data.buchung, beleg: null }" />
            </div>
          </template>
        </Column>
        <Column field="betrag" header-class="zahl" body-class="zahl" style="width: 8rem">
          <template #header><span class="zahl-kopf">Betrag</span></template>
          <template #body="{ data }"><Geld :wert="data.betrag" /></template>
        </Column>
      </DataTable>
    </section>

    <section v-if="daten?.verwaist.length" class="panel" style="margin-top: 1rem">
      <h2>Verknüpfungen ohne Buchung</h2>
      <p class="leise klein">Die Buchung zu diesen Belegen wurde nicht gefunden – bitte <code>journal/…/belege.beancount</code> prüfen.</p>
      <ul class="liste">
        <li v-for="v in daten.verwaist" :key="v.datei + v.buchung"><span class="mono">{{ v.datei }}</span> <span class="leise mono">{{ v.buchung }}</span></li>
      </ul>
    </section>

    <details v-if="daten?.ignoriert.length" class="panel" style="margin-top: 1rem">
      <summary>Ignorierte Belege ({{ daten.ignoriert.length }})</summary>
      <ul class="liste">
        <li v-for="b in daten.ignoriert" :key="b.datei" style="align-items: center">
          <a :href="b.url ?? undefined" target="_blank" rel="noopener" style="flex: 1">{{ b.lieferant || b.original || b.datei }}</a>
          <span class="leise">{{ datum(b.datum) }}</span>
          <Button label="In den Eingang" size="small" text :disabled="laeuft" @click="wiederherstellen(b)" />
        </li>
      </ul>
    </details>

    <BelegDialog
      :beleg="auswahl"
      :ohne-beleg="daten?.ohne_beleg ?? []"
      :laeuft="laeuft"
      @schliessen="offen = null"
      @speichern="speichern"
      @zuordnen="(s: string) => zuordnen(auswahl!.datei, s)"
      @auslage="auslageOeffnen(auswahl)"
    />
    <KlaerenDialog :buchung="klaeren?.buchung ?? null" :beleg="klaeren?.beleg" @schliessen="klaeren = null" @fertig="geklaert" />
    <AuslageDialog v-model="auslage" :beleg="auslageBeleg" @gebucht="laden" />
  </div>
</template>

<style scoped>
.zieht { outline: 2px dashed var(--p-primary-color); outline-offset: -2px; }
.beleg { flex-direction: column; align-items: stretch !important; gap: 0.4rem !important; }
.beleg-kopf {
  display: flex; align-items: center; gap: 0.75rem; width: 100%; padding: 0.35rem; margin: -0.35rem;
  border: 0; border-radius: 8px; background: none; color: inherit; font: inherit; text-align: left; cursor: pointer;
}
.beleg-kopf:hover { background: color-mix(in srgb, var(--text) 5%, transparent); }
.beleg-kopf:focus-visible { outline: 2px solid var(--p-primary-color); }
.beleg-text { display: flex; flex-direction: column; flex: 1; min-width: 0; overflow-wrap: anywhere; }
.vorschlag { display: flex; align-items: center; justify-content: space-between; gap: 0.75rem; padding-left: 1.75rem; }
.ungeklaert { display: flex; align-items: center; gap: 0.5rem; margin-top: 0.3rem; }
.geld.stark { font-weight: 600; }
summary { cursor: pointer; }
@media (pointer: coarse) { .nur-maus { display: none; } }
@media (max-width: 760px) { .vorschlag { padding-left: 0; } }
.vorschlag .p-button { flex: none; }
</style>
