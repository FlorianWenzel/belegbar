<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink } from 'vue-router'
import FileUpload, { type FileUploadUploaderEvent } from 'primevue/fileupload'
import Checkbox from 'primevue/checkbox'
import Tag from 'primevue/tag'
import { useToast } from 'primevue/usetoast'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { api, fehlerText, istOffline, type ImportErgebnis } from '../api'
import { statusLaden } from '../store'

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
}
const laeufe = ref<Lauf[]>([])

async function hochladen(e: FileUploadUploaderEvent) {
  const dateien = (Array.isArray(e.files) ? e.files : [e.files]).filter(Boolean) as File[]
  if (!dateien.length) return
  laeuft.value = true
  fehler.value = null
  offline.value = false
  try {
    const ergebnisse = await api.import(dateien, force.value)
    laeufe.value.unshift({ zeit: new Date(), ergebnisse })
    const neu = ergebnisse.reduce((a, r) => a + r.buchungen, 0)
    const offen = ergebnisse.reduce((a, r) => a + r.offen, 0)
    const uebersprungen = ergebnisse.reduce((a, r) => a + r.uebersprungen, 0)
    toast.add({
      severity: neu > 0 ? 'success' : 'info',
      summary: neu > 0 ? `${neu} Buchungen importiert` : 'Nichts Neues importiert',
      detail: [
        `${ergebnisse.length} Datei(en)`,
        uebersprungen ? `${uebersprungen} übersprungen` : '',
        offen ? `${offen} zu prüfen` : '',
      ]
        .filter(Boolean)
        .join(' · '),
      life: 5000,
    })
    if (offen > 0) {
      toast.add({ severity: 'warn', summary: 'Bitte prüfen', detail: `${offen} Buchung(en) brauchen eine Zuordnung.`, life: 7000 })
    }
    upload.value?.clear()
  } catch (err) {
    fehler.value = fehlerText(err)
    offline.value = istOffline(err)
    toast.add({ severity: 'error', summary: 'Import fehlgeschlagen', detail: fehler.value, life: 8000 })
  } finally {
    laeuft.value = false
    statusLaden()
  }
}

const zeitFormat = new Intl.DateTimeFormat('de-DE', { hour: '2-digit', minute: '2-digit', second: '2-digit' })
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>Import</h1>
      <p>Kontoauszüge (PDF, derzeit FYRST) einlesen und per Regeln aus belegbar.toml zuordnen. Bereits importierte Umsätze werden übersprungen.</p>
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
          <p>Kontoauszüge hierher ziehen</p>
          <p class="leise klein">oder über „PDFs auswählen“ hinzufügen</p>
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
      <div class="leise klein">{{ zeitFormat.format(lauf.zeit) }} Uhr</div>
      <ul class="liste">
        <li v-for="r in lauf.ergebnisse" :key="r.datei" class="ergebnis">
          <i class="pi pi-file-pdf leise" aria-hidden="true" />
          <span class="datei">{{ r.datei }}</span>
          <span class="tags">
            <Tag :value="`${r.buchungen} importiert`" :severity="r.buchungen ? 'success' : 'secondary'" />
            <Tag v-if="r.uebersprungen" :value="`${r.uebersprungen} übersprungen`" severity="secondary" />
            <Tag v-if="r.offen" :value="`${r.offen} zu prüfen`" severity="warn" />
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
</style>
