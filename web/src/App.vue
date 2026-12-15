<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watchEffect } from 'vue'
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router'
import Toast from 'primevue/toast'
import ConfirmDialog from 'primevue/confirmdialog'
import Button from 'primevue/button'
import { useToast } from 'primevue/usetoast'
import { appApi, fehlerText } from './api'
import { allesLaden, statusStore, statusLaden, gitStore, gitLaden, appLaden, appStore, einrichtungNoetig, gesperrt, mitNativ, nativ } from './store'
import { useSync } from './git'
import { datumZeit } from './format'

const nav = [
  { to: '/', label: 'Übersicht', icon: 'pi pi-home' },
  { to: '/journal', label: 'Journal', icon: 'pi pi-list' },
  { to: '/belege', label: 'Belege', icon: 'pi pi-receipt' },
  { to: '/import', label: 'Import', icon: 'pi pi-upload' },
  { to: '/ustva', label: 'UStVA', icon: 'pi pi-percentage' },
  { to: '/verlauf', label: 'Verlauf', icon: 'pi pi-history' },
  { to: '/einstellungen', label: 'Einstellungen', icon: 'pi pi-cog' },
]

const route = useRoute()
const router = useRouter()

// Setup screen of the app: no navigation
const ohneNavigation = computed(() => !!route.meta.ohneNavigation || einrichtungNoetig())

// Phones: navigation as bottom bar, toasts at the top so they do not cover it
const schmal = window.matchMedia('(max-width: 760px)')
const istSchmal = ref(schmal.matches)
const schmalGeaendert = (e: MediaQueryListEvent) => (istSchmal.value = e.matches)
const toastPosition = computed(() => (istSchmal.value ? 'top-center' : 'bottom-right'))

const anzahlFehler = computed(() => statusStore.status?.fehler.length ?? 0)
const anzahlOffen = computed(() => statusStore.status?.offen.length ?? 0)
const belegeOffen = computed(() => statusStore.status?.belege_offen ?? 0)
const firma = computed(() => statusStore.status?.firma ?? null)

// Browser title: "<page> · <company> · Belegbar" (company from belegbar.toml once loaded)
watchEffect(() => {
  const seite = route.meta.titel as string | undefined
  document.title = [seite, firma.value?.kurzname, 'Belegbar'].filter(Boolean).join(' · ')
})

// git indicator: branch, ↑ahead ↓behind (as of the last fetch), uncommitted files, signature of HEAD
const git = computed(() => (gitStore.status?.aktiv ? gitStore.status : null))
const geaendert = computed(() => git.value?.geaendert?.length ?? 0)
const signiert = computed(() => git.value?.letzter_commit?.signatur_gueltig ?? false)
const gitTooltip = computed(() => {
  const g = git.value
  if (!g) return ''
  const teile = [`Branch ${g.branch ?? '(detached HEAD)'}`]
  if (g.warnung) teile.push(`⚠ ${g.warnung}`)
  if (g.remote_url) teile.push(`${g.remote}: ${g.remote_url}`)
  if (g.ahead !== undefined) {
    teile.push(
      `↑${g.ahead} lokal neuer, ↓${g.behind} auf dem Remote neuer – ` +
        (g.letzter_fetch ? `Stand ${datumZeit(g.letzter_fetch)}` : 'noch nie gefetcht'),
    )
  }
  if (geaendert.value) teile.push(`${geaendert.value} nicht committete Datei(en)`)
  const c = g.letzter_commit
  if (c) teile.push(`Letzter Commit ${c.kurz}: ${c.signiert ? (c.signatur_gueltig ? 'signiert ✓' : 'Signatur nicht prüfbar') : 'unsigniert'}`)
  return teile.join('\n')
})
const { laeuft: syncLaeuft, synchronisieren } = useSync()

function gitWennEingerichtet() {
  if (!einrichtungNoetig() && !gesperrt()) gitLaden()
}

// ---------- Android: app lock and files shared to the app ----------
const toast = useToast()
const android = computed(() => appStore.app?.plattform === 'android')
/** remounts the page after unlocking, so that it loads its data again */
const seite = ref(0)
const entsperrt = ref(false) // unlock prompt open
const sperrFehler = ref<string | null>(null)

async function entsperren() {
  if (entsperrt.value) return
  entsperrt.value = true
  sperrFehler.value = null
  try {
    appStore.app = await mitNativ(() => appApi.entsperren())
    seite.value++
    allesLaden()
    geteiltesHolen()
  } catch (e) {
    sperrFehler.value = fehlerText(e)
  } finally {
    entsperrt.value = false
  }
}

let holt = false
/** Receipts shared to the app ("Teilen") → inbox */
async function geteiltesHolen() {
  if (!android.value || holt || gesperrt() || einrichtungNoetig()) return
  holt = true
  try {
    const r = await appApi.geteilt()
    if (r.belege.length) {
      toast.add({ severity: 'success', summary: r.belege.length === 1 ? 'Geteilter Beleg abgelegt' : `${r.belege.length} geteilte Belege abgelegt`, life: 5000 })
      if (route.name !== 'belege') await router.push('/belege')
    }
    for (const d of r.doppelt) toast.add({ severity: 'info', summary: 'Schon vorhanden', detail: `${d.name} = ${d.datei}`, life: 7000 })
    for (const h of r.hinweise) toast.add({ severity: 'warn', summary: 'Bitte prüfen', detail: h, life: 10000 })
    if (r.push_fehler) toast.add({ severity: 'warn', summary: 'Push fehlgeschlagen', detail: `Der Commit ist lokal gespeichert. ${r.push_fehler}`, life: 10000 })
    if (r.belege.length) {
      window.dispatchEvent(new Event('belegbar-geteilt'))
      allesLaden()
    }
  } catch (e) {
    toast.add({ severity: 'error', summary: 'Geteilter Beleg nicht abgelegt', detail: fehlerText(e), life: 9000 })
  } finally {
    holt = false
  }
}

/** lock again after this time in the background */
const SPERRE_NACH_MS = 60_000
let verborgenSeit = 0
async function sichtbarkeit() {
  if (document.visibilityState === 'hidden') {
    verborgenSeit = nativ.aktiv ? 0 : Date.now()
  } else if (verborgenSeit && appStore.app?.sperre && !gesperrt() && Date.now() - verborgenSeit > SPERRE_NACH_MS) {
    appStore.app = await appApi.sperren()
    entsperren()
  }
}

onMounted(async () => {
  schmal.addEventListener('change', schmalGeaendert)
  if (!appStore.geladen) await appLaden()
  // Android: Klasse für plattformspezifische Abstände (Statusleiste)
  if (appStore.app) document.documentElement.classList.add(`plattform-${appStore.app.plattform}`)
  if (gesperrt()) {
    entsperren()
  } else if (!einrichtungNoetig()) {
    statusLaden()
    gitLaden()
    geteiltesHolen()
  }
  window.addEventListener('belegbar-teilen', geteiltesHolen)
  document.addEventListener('visibilitychange', sichtbarkeit)
  window.addEventListener('focus', gitWennEingerichtet)
})
onBeforeUnmount(() => {
  window.removeEventListener('belegbar-teilen', geteiltesHolen)
  document.removeEventListener('visibilitychange', sichtbarkeit)
  window.removeEventListener('focus', gitWennEingerichtet)
  schmal.removeEventListener('change', schmalGeaendert)
})
</script>

<template>
  <div v-if="gesperrt()" class="sperre">
    <span class="marke-logo" aria-hidden="true">B</span>
    <h1>Belegbar ist gesperrt</h1>
    <p v-if="sperrFehler" class="leise">{{ sperrFehler }}</p>
    <Button label="Entsperren" icon="pi pi-lock-open" :loading="entsperrt" @click="entsperren" />
  </div>
  <div v-else class="layout" :class="{ 'ohne-nav': ohneNavigation }">
    <aside v-if="!ohneNavigation" class="seitenleiste">
      <div class="marke">
        <span class="marke-logo" aria-hidden="true">B</span>
        <div class="marke-text">
          <strong>Belegbar</strong>
          <small v-if="firma" :title="firma.name">{{ firma.kurzname }}</small>
          <small v-else>Buchhaltung</small>
        </div>
      </div>
      <nav class="hauptnav" aria-label="Hauptnavigation">
        <RouterLink v-for="n in nav" :key="n.to" :to="n.to" class="nav-link" exact-active-class="aktiv">
          <i :class="n.icon" aria-hidden="true" />
          <span class="nav-label">{{ n.label }}</span>
          <span v-if="n.to === '/' && anzahlFehler" class="nav-badge fehler" v-tooltip.right="'Fehler im Journal'">{{ anzahlFehler }}</span>
          <span v-else-if="n.to === '/journal' && anzahlOffen" class="nav-badge offen" v-tooltip.right="'Ungeklärte Buchungen'">{{ anzahlOffen }}</span>
          <span v-else-if="n.to === '/belege' && belegeOffen" class="nav-badge offen" v-tooltip.right="'Belege ohne Buchung'">{{ belegeOffen }}</span>
        </RouterLink>
      </nav>
      <div v-if="git" class="git-status">
        <RouterLink to="/verlauf" class="git-zeile" v-tooltip.right="gitTooltip" aria-label="git-Status, zum Verlauf">
          <i class="pi pi-code-branch" aria-hidden="true" />
          <i v-if="git.warnung" class="pi pi-exclamation-triangle git-warnung" aria-label="Warnung" />
          <span class="git-branch">{{ git.branch ?? 'detached' }}</span>
          <span v-if="git.ahead" class="git-zahl">↑{{ git.ahead }}</span>
          <span v-if="git.behind" class="git-zahl">↓{{ git.behind }}</span>
          <span v-if="geaendert" class="git-geaendert">●{{ geaendert }}</span>
          <i v-if="signiert" class="pi pi-verified git-signiert" aria-label="letzter Commit signiert" />
        </RouterLink>
        <Button
          label="Synchronisieren"
          icon="pi pi-sync"
          size="small"
          text
          :loading="syncLaeuft"
          :disabled="!git.remote"
          v-tooltip.right="git.remote ? 'Mit ' + git.remote + ' abgleichen (fetch, dann pull/push)' : 'Kein Remote eingerichtet'"
          @click="synchronisieren"
        />
      </div>
      <div class="server-status" :class="{ offline: statusStore.offline }">
        <i class="pi pi-circle-fill" aria-hidden="true" />
        <span>{{ statusStore.offline ? (appStore.app ? 'Verbindung unterbrochen' : 'Server offline') : statusStore.status ? 'Verbunden' : '…' }}</span>
      </div>
    </aside>

    <main class="inhalt">
      <RouterView :key="seite" />
    </main>

    <ConfirmDialog :style="{ width: 'min(32rem, 94vw)' }" />
  </div>
  <Toast :position="toastPosition" />
</template>
