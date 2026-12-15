<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import Button from 'primevue/button'
import ToggleSwitch from 'primevue/toggleswitch'
import { useToast } from 'primevue/usetoast'
import { useConfirm } from 'primevue/useconfirm'
import SchluesselAnzeige from '../components/Schluessel.vue'
import { appApi, fehlerText, token } from '../api'
import { appLaden, appStore, gitLaden, gitStore, mitNativ, statusStore } from '../store'
import { kopieren } from '../format'

const router = useRouter()
const toast = useToast()
const confirm = useConfirm()
const app = computed(() => appStore.app)
const git = computed(() => gitStore.status)
const laeuft = ref(false)

/** MCP endpoint: in the app the embedded server, in the browser the serving `belegbar serve` */
const mcpUrl = computed(() => app.value?.mcp_url ?? `${window.location.origin}/mcp`)
const mcpBefehl = computed(
  () =>
    `claude mcp add --transport http belegbar ${mcpUrl.value}` +
    (token ? ` --header "Authorization: Bearer ${token}"` : ''),
)
const backendText = computed(() => {
  const b = git.value?.backend ?? app.value?.backend
  return b === 'libgit2' ? 'eingebaut (libgit2)' : b === 'cli' ? 'git-Programm des Systems' : '–'
})

onMounted(() => {
  appLaden()
  gitLaden()
})

async function kopierenMitMeldung(text: string) {
  const ok = await kopieren(text)
  toast.add({ severity: ok ? 'success' : 'warn', summary: ok ? 'Kopiert' : 'Nicht kopiert', life: 2500 })
}

async function ausfuehren(f: () => Promise<unknown>, erfolg?: string) {
  laeuft.value = true
  try {
    await f()
    if (erfolg) toast.add({ severity: 'success', summary: erfolg, life: 3000 })
  } catch (e) {
    toast.add({ severity: 'error', summary: 'Fehlgeschlagen', detail: fehlerText(e), life: 8000 })
  } finally {
    laeuft.value = false
  }
}

function gitSetzen(e: { signieren?: boolean; auto_push?: boolean }) {
  ausfuehren(async () => {
    appStore.app = await appApi.git(e)
    await gitLaden()
  }, 'Gespeichert')
}

function geraetSetzen(e: { sperre?: boolean; erinnerungen?: boolean; mlkit?: boolean }) {
  ausfuehren(async () => {
    appStore.app = await mitNativ(() => appApi.geraet(e))
  }, 'Gespeichert')
}

function wechseln() {
  confirm.require({
    header: 'Datenverzeichnis wechseln?',
    message: 'Die App vergisst das aktuelle Datenverzeichnis (die Dateien bleiben erhalten) und zeigt die Einrichtung.',
    acceptLabel: 'Wechseln',
    rejectLabel: 'Abbrechen',
    accept: () =>
      ausfuehren(async () => {
        appStore.app = await appApi.zuruecksetzen(false)
        router.replace('/einrichtung')
      }),
  })
}

function loeschen() {
  const ungepusht = git.value?.ahead ? ` Achtung: ${git.value.ahead} Commit(s) sind noch nicht gepusht und gehen verloren!` : ''
  confirm.require({
    header: 'Lokale Kopie löschen?',
    message: `Die von der App geklonte Kopie wird von diesem Gerät gelöscht; das Repository auf dem Server bleibt unverändert.${ungepusht}`,
    acceptLabel: 'Löschen',
    rejectLabel: 'Abbrechen',
    acceptClass: 'p-button-danger',
    accept: () =>
      ausfuehren(async () => {
        appStore.app = await appApi.zuruecksetzen(true)
        router.replace('/einrichtung')
      }),
  })
}

function neuerSchluessel() {
  confirm.require({
    header: 'Neuen Schlüssel erzeugen?',
    message: 'Der bisherige Schlüssel wird ersetzt. Den neuen musst du danach beim Git-Host als Deploy-Key (und ggf. Signing Key) eintragen, sonst schlagen Abgleich und Push fehl.',
    acceptLabel: 'Neu erzeugen',
    rejectLabel: 'Abbrechen',
    accept: () =>
      ausfuehren(async () => {
        await appApi.schluessel(true)
        await appLaden()
      }, 'Neuer Schlüssel erzeugt'),
  })
}
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>Einstellungen</h1>
      <p>{{ statusStore.status?.firma.name ?? 'Belegbar' }}</p>
    </div>
  </header>

  <div class="raster">
    <section class="panel">
      <h2>Datenverzeichnis</h2>
      <dl class="eintraege">
        <template v-if="app?.daten">
          <dt>Ort</dt>
          <dd class="mono umbruch">{{ app.daten }}</dd>
        </template>
        <dt>Remote</dt>
        <dd class="mono umbruch">{{ git?.remote_url ?? (git?.aktiv === false ? 'git nicht aktiv' : '–') }}</dd>
        <dt>Branch</dt>
        <dd class="mono">{{ git?.branch ?? '–' }}</dd>
        <dt>git</dt>
        <dd>{{ backendText }}</dd>
      </dl>
      <div v-if="app" class="knoepfe">
        <Button label="Datenverzeichnis wechseln" icon="pi pi-folder-open" outlined size="small" :disabled="laeuft" @click="wechseln" />
        <Button v-if="app.app_klon" label="Lokale Kopie löschen" icon="pi pi-trash" severity="danger" outlined size="small" :disabled="laeuft" @click="loeschen" />
      </div>
    </section>

    <section v-if="app" class="panel">
      <h2>Zugangsschlüssel der App</h2>
      <p class="leise klein">Deploy-Key (ed25519) für Abgleich und Push; liegt nur in diesem App-Verzeichnis.</p>
      <SchluesselAnzeige v-if="app.schluessel" :schluessel="app.schluessel" />
      <p v-else class="leise">Noch kein Schlüssel erzeugt.</p>
      <div v-if="app.app_klon" class="schalter">
        <label for="signieren">Commits mit diesem Schlüssel signieren</label>
        <ToggleSwitch input-id="signieren" :model-value="app.signieren" :disabled="laeuft" @update:model-value="(v: boolean) => gitSetzen({ signieren: v })" />
      </div>
      <div v-if="app.app_klon" class="schalter">
        <label for="auto_push">Nach jeder Änderung sofort pushen</label>
        <ToggleSwitch input-id="auto_push" :model-value="app.auto_push" :disabled="laeuft" @update:model-value="(v: boolean) => gitSetzen({ auto_push: v })" />
      </div>
      <div class="knoepfe">
        <Button label="Neuen Schlüssel erzeugen" icon="pi pi-refresh" text size="small" :disabled="laeuft" @click="neuerSchluessel" />
      </div>
    </section>

    <section v-if="app?.plattform === 'android'" class="panel">
      <h2>Dieses Gerät</h2>
      <div class="schalter">
        <label for="sperre">
          App-Sperre
          <span class="leise klein block">Öffnen nur mit Fingerabdruck, Gesicht oder Gerätesperre; sperrt nach einer Minute im Hintergrund</span>
        </label>
        <ToggleSwitch input-id="sperre" :model-value="app.sperre" :disabled="laeuft" @update:model-value="(v: boolean) => geraetSetzen({ sperre: v })" />
      </div>
      <div class="schalter">
        <label for="erinnerungen">
          Erinnerungen an Fristen
          <span class="leise klein block">UStVA und eigene Termine aus <code>[fristen]</code> in belegbar.toml, um 9 Uhr am Erinnerungstag und am Tag der Frist</span>
        </label>
        <ToggleSwitch input-id="erinnerungen" :model-value="app.erinnerungen" :disabled="laeuft" @update:model-value="(v: boolean) => geraetSetzen({ erinnerungen: v })" />
      </div>
      <div class="schalter">
        <label for="mlkit">
          Scanner und Texterkennung von Google
          <span class="leise klein block">Google ML Kit, arbeitet auf dem Gerät. Bilder und Text werden nicht übertragen, laut Google aber Nutzungs- und Leistungsdaten. Aus: einfaches Foto, Angaben selbst eintragen</span>
        </label>
        <ToggleSwitch input-id="mlkit" :model-value="app.mlkit === true" :disabled="laeuft" @update:model-value="(v: boolean) => geraetSetzen({ mlkit: v })" />
      </div>
    </section>

    <section v-if="!app || app.desktop" class="panel">
      <h2>MCP für KI-Assistenten</h2>
      <p class="leise klein">
        {{ app ? 'Solange die App läuft, steht' : 'Solange der Server läuft, steht' }} der MCP-Endpunkt (Streamable HTTP, nur lokal) bereit:
      </p>
      <div class="kopierzeile">
        <code class="umbruch">{{ mcpUrl }}</code>
        <Button icon="pi pi-copy" text size="small" aria-label="Adresse kopieren" @click="kopierenMitMeldung(mcpUrl)" />
      </div>
      <p v-if="token" class="leise klein">
        Der Server verlangt ein Zugriffstoken (<code>Authorization: Bearer …</code>); es steht im Befehl unten.
        Wie ein Passwort behandeln.
      </p>
      <p class="leise klein">Für Claude Code:</p>
      <div class="kopierzeile">
        <code class="umbruch">{{ mcpBefehl }}</code>
        <Button icon="pi pi-copy" text size="small" aria-label="Befehl kopieren" @click="kopierenMitMeldung(mcpBefehl)" />
      </div>
    </section>
  </div>
</template>

<style scoped>
.raster { max-width: 48rem; }
.eintraege { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 0.4rem 1rem; margin: 0.75rem 0; }
.eintraege dt { color: var(--text-leise); }
.eintraege dd { margin: 0; }
.umbruch { word-break: break-all; }
.knoepfe { display: flex; gap: 0.5rem; flex-wrap: wrap; margin-top: 0.75rem; }
.schalter { display: flex; align-items: center; justify-content: space-between; gap: 1rem; margin-top: 0.9rem; }
.block { display: block; }
.schalter .p-toggleswitch { flex: none; }
.kopierzeile { display: flex; align-items: center; gap: 0.25rem; margin: 0.35rem 0 0.75rem; }
.kopierzeile code { flex: 1; padding: 0.4rem 0.6rem; }
</style>
