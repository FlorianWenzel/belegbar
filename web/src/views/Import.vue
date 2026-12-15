<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink } from 'vue-router'
import FileUpload, { type FileUploadUploaderEvent } from 'primevue/fileupload'
import Checkbox from 'primevue/checkbox'
import Tag from 'primevue/tag'
import { useToast } from 'primevue/usetoast'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { api, commitText, fehlerText, istOffline, type Commit, type ImportErgebnis } from '../api'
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

async function hochladen(e: FileUploadUploaderEvent) {
  const dateien = (Array.isArray(e.files) ? e.files : [e.files]).filter(Boolean) as File[]
  if (!dateien.length) return
  laeuft.value = true
  fehler.value = null
  offline.value = false
  try {
    const antwort = await api.import(dateien, force.value)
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
      name="pdf"
      accept="application/pdf,.pdf"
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
          <i class="pi pi-file-pdf leise" aria-hidden="true" />
          <span class="datei">{{ r.datei }}</span>
          <span class="tags">
            <Tag v-if="r.uebersprungen" :value="t.import.uebersprungenTag" severity="secondary" />
            <Tag v-else :value="t.import.importiertTag(r.buchungen)" :severity="r.buchungen ? 'success' : 'secondary'" />
            <Tag v-if="r.offen && !r.uebersprungen" :value="t.import.ungeklaert(r.offen)" severity="warn" />
          </span>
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
/* nur PDFs: keine (kaputte) Bildvorschau */
:deep(.p-fileupload-file-thumbnail) { display: none; }
.nur-touch { display: none; }
@media (pointer: coarse) {
  .nur-maus { display: none; }
  .nur-touch { display: block; }
}
</style>
