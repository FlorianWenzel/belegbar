<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import Button from 'primevue/button'
import ToggleSwitch from 'primevue/toggleswitch'
import { useToast } from 'primevue/usetoast'
import { useConfirm } from 'primevue/useconfirm'
import SchluesselAnzeige from '../components/Schluessel.vue'
import Rich from '../components/Rich.vue'
import SprachWahl from '../components/SprachWahl.vue'
import { appApi, fehlerText, token } from '../api'
import { t } from '../sprache/index.ts'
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
  return b === 'libgit2' ? t.value.einstellungen.eingebaut : b === 'cli' ? t.value.einstellungen.system : '–'
})

onMounted(() => {
  appLaden()
  gitLaden()
})

async function kopierenMitMeldung(text: string) {
  const ok = await kopieren(text)
  toast.add({ severity: ok ? 'success' : 'warn', summary: ok ? t.value.allgemein.kopiert : t.value.allgemein.nichtKopiert, life: 2500 })
}

async function ausfuehren(f: () => Promise<unknown>, erfolg?: string) {
  laeuft.value = true
  try {
    await f()
    if (erfolg) toast.add({ severity: 'success', summary: erfolg, life: 3000 })
  } catch (e) {
    toast.add({ severity: 'error', summary: t.value.allgemein.fehlgeschlagen, detail: fehlerText(e), life: 8000 })
  } finally {
    laeuft.value = false
  }
}

function gitSetzen(e: { signieren?: boolean; auto_push?: boolean }) {
  ausfuehren(async () => {
    appStore.app = await appApi.git(e)
    await gitLaden()
  }, t.value.allgemein.gespeichert)
}

function geraetSetzen(e: { sperre?: boolean; erinnerungen?: boolean; mlkit?: boolean }) {
  ausfuehren(async () => {
    appStore.app = await mitNativ(() => appApi.geraet(e))
  }, t.value.allgemein.gespeichert)
}

function wechseln() {
  confirm.require({
    header: t.value.einstellungen.wechselnFrage,
    message: t.value.einstellungen.wechselnText,
    acceptLabel: t.value.einstellungen.wechselnJa,
    rejectLabel: t.value.allgemein.abbrechen,
    accept: () =>
      ausfuehren(async () => {
        appStore.app = await appApi.zuruecksetzen(false)
        router.replace('/einrichtung')
      }),
  })
}

function loeschen() {

  confirm.require({
    header: t.value.einstellungen.loeschenFrage,
    message: t.value.einstellungen.loeschenText(git.value?.ahead ?? 0),
    acceptLabel: t.value.einstellungen.loeschenJa,
    rejectLabel: t.value.allgemein.abbrechen,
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
    header: t.value.einstellungen.neuerSchluesselFrage,
    message: t.value.einstellungen.neuerSchluesselText,
    acceptLabel: t.value.einstellungen.neuerSchluesselJa,
    rejectLabel: t.value.allgemein.abbrechen,
    accept: () =>
      ausfuehren(async () => {
        await appApi.schluessel(true)
        await appLaden()
      }, t.value.einstellungen.neuerSchluesselFertig),
  })
}
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>{{ t.einstellungen.titel }}</h1>
      <p>{{ statusStore.status?.firma.name ?? 'Belegbar' }}</p>
    </div>
  </header>

  <div class="raster">
    <section class="panel">
      <h2>{{ t.sprache.titel }}</h2>
      <SprachWahl />
      <p class="leise klein sprach-hinweis">{{ t.sprache.hinweis }}</p>
    </section>

    <section class="panel">
      <h2>{{ t.einstellungen.daten }}</h2>
      <dl class="eintraege">
        <template v-if="app?.daten">
          <dt>{{ t.einstellungen.ort }}</dt>
          <dd class="mono umbruch">{{ app.daten }}</dd>
        </template>
        <dt>Remote</dt>
        <dd class="mono umbruch">{{ git?.remote_url ?? (git?.aktiv === false ? t.einstellungen.gitInaktiv : '–') }}</dd>
        <dt>Branch</dt>
        <dd class="mono">{{ git?.branch ?? '–' }}</dd>
        <dt>git</dt>
        <dd>{{ backendText }}</dd>
      </dl>
      <div v-if="app" class="knoepfe">
        <Button :label="t.einstellungen.wechseln" icon="pi pi-folder-open" outlined size="small" :disabled="laeuft" @click="wechseln" />
        <Button v-if="app.app_klon" :label="t.einstellungen.loeschen" icon="pi pi-trash" severity="danger" outlined size="small" :disabled="laeuft" @click="loeschen" />
      </div>
    </section>

    <section v-if="app" class="panel">
      <h2>{{ t.einstellungen.schluessel }}</h2>
      <p class="leise klein">{{ t.einstellungen.schluesselText }}</p>
      <SchluesselAnzeige v-if="app.schluessel" :schluessel="app.schluessel" />
      <p v-else class="leise">{{ t.einstellungen.keinSchluessel }}</p>
      <div v-if="app.app_klon" class="schalter">
        <label for="signieren">{{ t.einstellungen.signieren }}</label>
        <ToggleSwitch input-id="signieren" :model-value="app.signieren" :disabled="laeuft" @update:model-value="(v: boolean) => gitSetzen({ signieren: v })" />
      </div>
      <div v-if="app.app_klon" class="schalter">
        <label for="auto_push">{{ t.einstellungen.autoPush }}</label>
        <ToggleSwitch input-id="auto_push" :model-value="app.auto_push" :disabled="laeuft" @update:model-value="(v: boolean) => gitSetzen({ auto_push: v })" />
      </div>
      <div class="knoepfe">
        <Button :label="t.einstellungen.neuerSchluessel" icon="pi pi-refresh" text size="small" :disabled="laeuft" @click="neuerSchluessel" />
      </div>
    </section>

    <section v-if="app?.plattform === 'android'" class="panel">
      <h2>{{ t.einstellungen.geraet }}</h2>
      <div class="schalter">
        <label for="sperre">
          {{ t.einstellungen.sperre }}
          <span class="leise klein block">{{ t.einstellungen.sperreText }}</span>
        </label>
        <ToggleSwitch input-id="sperre" :model-value="app.sperre" :disabled="laeuft" @update:model-value="(v: boolean) => geraetSetzen({ sperre: v })" />
      </div>
      <div class="schalter">
        <label for="erinnerungen">
          {{ t.einstellungen.erinnerungen }}
          <span class="leise klein block"><Rich :text="t.einstellungen.erinnerungenText" /></span>
        </label>
        <ToggleSwitch input-id="erinnerungen" :model-value="app.erinnerungen" :disabled="laeuft" @update:model-value="(v: boolean) => geraetSetzen({ erinnerungen: v })" />
      </div>
      <div class="schalter">
        <label for="mlkit">
          {{ t.einstellungen.mlkit }}
          <span class="leise klein block">{{ t.einstellungen.mlkitText }}</span>
        </label>
        <ToggleSwitch input-id="mlkit" :model-value="app.mlkit === true" :disabled="laeuft" @update:model-value="(v: boolean) => geraetSetzen({ mlkit: v })" />
      </div>
    </section>

    <section v-if="!app || app.desktop" class="panel">
      <h2>{{ t.einstellungen.mcp }}</h2>
      <p class="leise klein">
        {{ t.einstellungen.mcpText(!!app) }}
      </p>
      <div class="kopierzeile">
        <code class="umbruch">{{ mcpUrl }}</code>
        <Button icon="pi pi-copy" text size="small" :aria-label="t.einstellungen.adresseKopieren" @click="kopierenMitMeldung(mcpUrl)" />
      </div>
      <p v-if="token" class="leise klein">
        <Rich :text="t.einstellungen.tokenText" />
      </p>
      <p class="leise klein">{{ t.einstellungen.fuerClaude }}</p>
      <div class="kopierzeile">
        <code class="umbruch">{{ mcpBefehl }}</code>
        <Button icon="pi pi-copy" text size="small" :aria-label="t.einstellungen.befehlKopieren" @click="kopierenMitMeldung(mcpBefehl)" />
      </div>
    </section>
  </div>
</template>

<style scoped>
.raster { max-width: 48rem; }
.sprach-hinweis { margin: 0.6rem 0 0; }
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
