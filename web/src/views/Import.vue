<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink } from 'vue-router'
import FileUpload, { type FileUploadUploaderEvent } from 'primevue/fileupload'
import Checkbox from 'primevue/checkbox'
import Tag from 'primevue/tag'
import { useToast } from 'primevue/usetoast'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import Umsatzdatei from '../components/Umsatzdatei.vue'
import { api, commitText, fehlerText, istOffline, type Commit, type ImportAntwort, type ImportErgebnis, type ImportVorschau } from '../api'
import { t } from '../sprache/index.ts'
import { allesLaden } from '../store'

const toast = useToast()
// FileUpload exposes clear() at runtime, but its typings do not declare it.
const upload = ref<{ clear: () => void } | null>(null)
const force = ref(false)
const laeuft = ref(false)
const fehler = ref<string | null>(null)
const offline = ref(false)

interface Lauf {
  zeit: Date
  ergebnisse: ImportErgebnis[]
  commit: Commit | null
}
const laeufe = ref<Lauf[]>([])

/** by extension and by type: Android only knows types, and MT940 files have none of their own */
const FORMATE =
  '.pdf,.xml,.zip,.sta,.mt940,.940,.txt,.csv,application/pdf,application/xml,text/xml,application/zip,application/x-zip-compressed,text/csv,text/comma-separated-values,text/plain,application/vnd.ms-excel,application/octet-stream'

/** files shown one after the other before they are imported */
const warteschlange = ref<{ datei: File; vorschau: ImportVorschau }[]>([])

async function hochladen(e: FileUploadUploaderEvent) {
  const dateien = (Array.isArray(e.files) ? e.files : [e.files]).filter(Boolean) as File[]
  if (!dateien.length) return
  laeuft.value = true
  fehler.value = null
  offline.value = false
  try {
    const andere = dateien.filter((d) => !/\.pdf$/i.test(d.name) && d.type !== 'application/pdf')
    const gesehen: { datei: File; vorschau: ImportVorschau }[] = []
    for (const datei of andere) gesehen.push({ datei, vorschau: await api.importVorschau(datei, { force: force.value }) })
    // a single file is always shown first; several at once only if something is missing
    const zeigen = gesehen.filter((g) => g.vorschau.format !== 'pdf' && (andere.length === 1 || g.vorschau.saldo_fehlt || (g.vorschau.csv && (!g.vorschau.csv.bekannt || g.vorschau.fehler))))
    const sofort = dateien.filter((d) => !zeigen.some((z) => z.datei === d))
    if (sofort.length) ergebnisZeigen(await api.import(sofort, { force: force.value }))
    warteschlange.value = zeigen
    upload.value?.clear()
  } catch (err) {
    fehler.value = fehlerText(err)
    offline.value = istOffline(err)
    toast.add({ severity: 'error', summary: t.value.import.fehlgeschlagen, detail: fehler.value, life: 8000 })
  } finally {
    laeuft.value = false
    allesLaden()
  }
}

function dateiFertig(antwort: ImportAntwort) {
  warteschlange.value.shift()
  ergebnisZeigen(antwort)
  allesLaden()
}

function ergebnisZeigen(antwort: ImportAntwort) {
  const ergebnisse = antwort.importiert
  laeufe.value.unshift({ zeit: new Date(), ergebnisse, commit: antwort.commit })
  const importiert = ergebnisse.filter((r) => !r.uebersprungen)
  const neu = importiert.reduce((a, r) => a + r.buchungen, 0)
  const offen = importiert.reduce((a, r) => a + r.offen, 0)
  const uebersprungen = ergebnisse.length - importiert.length
  toast.add({
    severity: neu > 0 ? 'success' : 'info',
    summary: neu > 0 ? t.value.import.importiert(neu) : t.value.import.nichtsNeues,
    detail: [
      t.value.import.dateien(ergebnisse.length),
      uebersprungen ? t.value.import.uebersprungen(uebersprungen) : '',
      offen ? t.value.import.ungeklaert(offen) : '',
      commitText(antwort.commit),
    ]
      .filter(Boolean)
      .join(' · '),
    life: 5000,
  })
  if (antwort.push_fehler) {
    toast.add({ severity: 'warn', summary: t.value.allgemein.pushFehlgeschlagen, detail: t.value.allgemein.pushDetail(antwort.push_fehler), life: 10000 })
  }
  if (offen > 0) {
    toast.add({ severity: 'warn', summary: t.value.import.ungeklaert(offen), detail: t.value.import.angeben, life: 7000 })
  }
}

const zeitFormat = new Intl.DateTimeFormat('de-DE', { hour: '2-digit', minute: '2-digit', second: '2-digit' })
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>{{ t.import.titel }}</h1>
      <p>{{ t.import.untertitel }}</p>
    </div>
  </header>

  <Fehlermeldung v-if="fehler && offline" :text="fehler" offline @retry="fehler = null" />

  <section class="panel">
    <FileUpload
      ref="upload"
      name="datei"
      :accept="FORMATE"
      :multiple="true"
      :max-file-size="50_000_000"
      custom-upload
      :disabled="laeuft"
      :choose-label="t.import.waehlen"
      :upload-label="t.import.importieren"
      :cancel-label="t.import.leeren"
      :invalid-file-type-message="t.import.nurPdf"
      :invalid-file-size-message="t.import.zuGross"
      @uploader="hochladen"
    >
      <template #empty>
        <div class="dropzone">
          <i class="pi pi-cloud-upload" aria-hidden="true" />
          <p class="nur-maus">{{ t.import.ziehen }}</p>
          <p class="leise klein nur-maus">{{ t.import.oderWaehlen }}</p>
          <p class="nur-touch">{{ t.import.touch }}</p>
          <p class="leise klein formate"><Tag :value="t.import.experimentell" severity="warn" /> {{ t.import.experimentellHinweis }}</p>
        </div>
      </template>
    </FileUpload>

    <div class="optionen">
      <Checkbox v-model="force" input-id="force" binary />
      <label for="force">
        {{ t.import.ueberschreiben }}
        <span class="leise klein">{{ t.import.ueberschreibenHinweis }}</span>
      </label>
    </div>
  </section>

  <Umsatzdatei
    v-if="warteschlange[0]"
    :key="warteschlange[0].datei.name + warteschlange.length"
    :datei="warteschlange[0].datei"
    :erste="warteschlange[0].vorschau"
    :force="force"
    @fertig="dateiFertig"
    @abbrechen="warteschlange.shift()"
  />

  <section v-if="laeufe.length" class="panel" style="margin-top: 1rem">
    <div class="panel-kopf">
      <h2>{{ t.import.ergebnisse }}</h2>
      <RouterLink to="/journal" class="klein">{{ t.import.zumJournal }}</RouterLink>
    </div>
    <div v-for="(lauf, i) in laeufe" :key="i" class="lauf">
      <div class="leise klein">
        {{ t.import.uhr(zeitFormat.format(lauf.zeit)) }}
        <template v-if="lauf.commit"> · <RouterLink to="/verlauf" class="mono" :title="lauf.commit.nachricht">{{ commitText(lauf.commit) }}</RouterLink></template>
      </div>
      <ul class="liste">
        <li v-for="r in lauf.ergebnisse" :key="r.datei" class="ergebnis">
          <i class="pi leise" :class="r.format === 'pdf' ? 'pi-file-pdf' : 'pi-file'" aria-hidden="true" />
          <span class="datei">{{ r.datei }}</span>
          <span class="tags">
            <Tag v-if="r.uebersprungen" :value="t.import.uebersprungenTag" severity="secondary" />
            <Tag v-else :value="t.import.importiertTag(r.buchungen)" :severity="r.buchungen ? 'success' : 'secondary'" />
            <Tag v-if="r.offen && !r.uebersprungen" :value="t.import.ungeklaert(r.offen)" severity="warn" />
            <Tag v-if="r.doppelt && !r.uebersprungen" :value="t.import.doppeltTag(r.doppelt)" severity="secondary" />
            <Tag v-if="r.ohne_saldo && !r.uebersprungen" :value="t.import.ohneSaldoTag" severity="warn" />
          </span>
          <ul v-if="r.hinweise.length" class="hinweise leise klein">
            <li v-for="(h, k) in r.hinweise" :key="k">{{ h }}</li>
          </ul>
        </li>
        <li v-if="!lauf.ergebnisse.length" class="leise">{{ t.import.keineDateien }}</li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.dropzone { display: flex; flex-direction: column; align-items: center; padding: 2rem 1rem; text-align: center; }
.dropzone i { font-size: 2.5rem; color: var(--text-leise); margin-bottom: 0.5rem; }
.dropzone p { margin: 0.15rem 0; }
.optionen { display: flex; align-items: flex-start; gap: 0.6rem; margin-top: 1rem; }
.optionen label { cursor: pointer; }
.lauf + .lauf { margin-top: 1rem; }
.ergebnis { align-items: center !important; }
.datei { flex: 1; min-width: 10rem; word-break: break-all; }
.tags { display: flex; gap: 0.35rem; flex-wrap: wrap; }
:deep(.p-fileupload-header) { flex-wrap: wrap; }
.formate { max-width: 34rem; margin-top: 0.9rem !important; }
.hinweise { flex-basis: 100%; margin: 0; padding-left: 1.75rem; }
.hinweise li { display: list-item; padding: 0.1rem 0; border: 0; }
/* Kontoauszüge: keine (kaputte) Bildvorschau */
:deep(.p-fileupload-file-thumbnail) { display: none; }
.nur-touch { display: none; }
@media (pointer: coarse) {
  .nur-maus { display: none; }
  .nur-touch { display: block; }
}
</style>
