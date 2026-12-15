<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink } from 'vue-router'
import FileUpload, { type FileUploadUploaderEvent } from 'primevue/fileupload'
import Checkbox from 'primevue/checkbox'
import Tag from 'primevue/tag'
import { useToast } from 'primevue/usetoast'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { api, commitText, fehlerText, istOffline, type Commit, type ImportErgebnis } from '../api'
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
      summary: neu > 0 ? `${neu} Buchungen importiert` : 'Nichts Neues importiert',
      detail: [
        `${ergebnisse.length} Datei(en)`,
        uebersprungen ? `${uebersprungen} übersprungen` : '',
        offen ? `${offen} ungeklärt` : '',
        commitText(antwort.commit),
      ]
        .filter(Boolean)
        .join(' · '),
      life: 5000,
    })
    if (antwort.push_fehler) {
      toast.add({ severity: 'warn', summary: 'Push fehlgeschlagen', detail: `Der Commit ist lokal gespeichert. ${antwort.push_fehler}`, life: 10000 })
    }
    if (offen > 0) {
      toast.add({ severity: 'warn', summary: `${offen} ungeklärt`, detail: 'Gib in der Übersicht an, wofür diese Buchungen waren.', life: 7000 })
    }
    upload.value?.clear()
  } catch (err) {
    fehler.value = fehlerText(err)
    offline.value = istOffline(err)
    toast.add({ severity: 'error', summary: 'Import fehlgeschlagen', detail: fehler.value, life: 8000 })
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
      <h1>Import</h1>
      <p>Kontoauszüge (PDF, derzeit FYRST) einlesen und zuordnen. Was Belegbar nicht erkennt, bleibt „Ungeklärt“, bis du angibst, wofür es war. Bereits importierte Umsätze werden übersprungen.</p>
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
      choose-label="PDFs auswählen"
      upload-label="Importieren"
      cancel-label="Leeren"
      invalid-file-type-message="{0}: Nur PDF-Dateien sind erlaubt."
      invalid-file-size-message="{0}: Datei ist zu groß (max. {1})."
      @uploader="hochladen"
    >
      <template #empty>
        <div class="dropzone">
          <i class="pi pi-cloud-upload" aria-hidden="true" />
          <p class="nur-maus">Kontoauszüge hierher ziehen</p>
          <p class="leise klein nur-maus">oder über „PDFs auswählen“ hinzufügen</p>
          <p class="nur-touch">Kontoauszüge über „PDFs auswählen“ hinzufügen</p>
        </div>
      </template>
    </FileUpload>

    <div class="optionen">
      <Checkbox v-model="force" input-id="force" binary />
      <label for="force">
        Überschreiben
        <span class="leise klein">– Auszug erneut importieren, auch wenn er schon eingelesen wurde</span>
      </label>
    </div>
  </section>

  <section v-if="laeufe.length" class="panel" style="margin-top: 1rem">
    <div class="panel-kopf">
      <h2>Ergebnisse</h2>
      <RouterLink to="/journal" class="klein">Zum Journal →</RouterLink>
    </div>
    <div v-for="(lauf, i) in laeufe" :key="i" class="lauf">
      <div class="leise klein">
        {{ zeitFormat.format(lauf.zeit) }} Uhr
        <template v-if="lauf.commit"> · <RouterLink to="/verlauf" class="mono" :title="lauf.commit.nachricht">{{ commitText(lauf.commit) }}</RouterLink></template>
      </div>
      <ul class="liste">
        <li v-for="r in lauf.ergebnisse" :key="r.datei" class="ergebnis">
          <i class="pi pi-file-pdf leise" aria-hidden="true" />
          <span class="datei">{{ r.datei }}</span>
          <span class="tags">
            <Tag v-if="r.uebersprungen" value="übersprungen (schon importiert)" severity="secondary" />
            <Tag v-else :value="`${r.buchungen} importiert`" :severity="r.buchungen ? 'success' : 'secondary'" />
            <Tag v-if="r.offen && !r.uebersprungen" :value="`${r.offen} ungeklärt`" severity="warn" />
          </span>
        </li>
        <li v-if="!lauf.ergebnisse.length" class="leise">Keine Dateien verarbeitet.</li>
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
