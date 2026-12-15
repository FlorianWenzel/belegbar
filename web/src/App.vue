<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch, watchEffect } from 'vue'
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router'
import Toast from 'primevue/toast'
import ConfirmDialog from 'primevue/confirmdialog'
import Button from 'primevue/button'
import { usePrimeVue } from 'primevue/config'
import { useToast } from 'primevue/usetoast'
import SprachWahl from './components/SprachWahl.vue'
import { appApi, fehlerText } from './api'
import { allesLaden, statusStore, statusLaden, gitStore, gitLaden, appLaden, appStore, einrichtungNoetig, gesperrt, mitNativ, nativ } from './store'
import { useSync } from './git'
import { datumZeit } from './format'
import { sprache, t } from './sprache/index.ts'

const nav = computed(() => [
  { to: '/', label: t.value.nav.uebersicht, icon: 'pi pi-home' },
  { to: '/journal', label: t.value.nav.journal, icon: 'pi pi-list' },
  { to: '/belege', label: t.value.nav.belege, icon: 'pi pi-receipt' },
  { to: '/import', label: t.value.nav.import, icon: 'pi pi-upload' },
  { to: '/ustva', label: t.value.nav.ustva, icon: 'pi pi-percentage' },
  { to: '/verlauf', label: t.value.nav.verlauf, icon: 'pi pi-history' },
  { to: '/einstellungen', label: t.value.nav.einstellungen, icon: 'pi pi-cog' },
])

// PrimeVue keeps its own texts (empty lists, aria labels, …)
const primevue = usePrimeVue()
watch(sprache, () => {
  primevue.config.locale = structuredClone(t.value.primevue)
  sperrFehler.value = null
})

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
  const seite = route.meta.titel && t.value.nav[route.meta.titel]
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
      `${t.value.git.abstand(g.ahead, g.behind ?? 0)} – ` +
        (g.letzter_fetch ? t.value.allgemein.stand(datumZeit(g.letzter_fetch)) : t.value.git.nieGefetcht),
    )
  }
  if (geaendert.value) teile.push(t.value.git.nichtCommittet(geaendert.value))
  const c = g.letzter_commit
  const tg = t.value.git
  if (c) teile.push(tg.letzterCommit(c.kurz, c.signiert ? (c.signatur_gueltig ? tg.signiertOk : tg.nichtPruefbar) : tg.unsigniert))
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
      toast.add({ severity: 'success', summary: t.value.geteilt.abgelegt(r.belege.length), life: 5000 })
      if (route.name !== 'belege') await router.push('/belege')
    }
    for (const d of r.doppelt) toast.add({ severity: 'info', summary: t.value.allgemein.schonVorhanden, detail: `${d.name} = ${d.datei}`, life: 7000 })
    for (const h of r.hinweise) toast.add({ severity: 'warn', summary: t.value.allgemein.bittePruefen, detail: h, life: 10000 })
    if (r.push_fehler) toast.add({ severity: 'warn', summary: t.value.allgemein.pushFehlgeschlagen, detail: t.value.allgemein.pushDetail(r.push_fehler), life: 10000 })
    if (r.belege.length) {
      window.dispatchEvent(new Event('belegbar-geteilt'))
      allesLaden()
    }
  } catch (e) {
    toast.add({ severity: 'error', summary: t.value.geteilt.nicht, detail: fehlerText(e), life: 9000 })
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
    <h1>{{ t.sperre.titel }}</h1>
    <p v-if="sperrFehler" class="leise">{{ sperrFehler }}</p>
    <Button :label="t.sperre.entsperren" icon="pi pi-lock-open" :loading="entsperrt" @click="entsperren" />
    <SprachWahl class="sperre-sprache" />
  </div>
  <div v-else class="layout" :class="{ 'ohne-nav': ohneNavigation }">
    <aside v-if="!ohneNavigation" class="seitenleiste">
      <div class="marke">
        <span class="marke-logo" aria-hidden="true">B</span>
        <div class="marke-text">
          <strong>Belegbar</strong>
          <small v-if="firma" :title="firma.name">{{ firma.kurzname }}</small>
          <small v-else>{{ t.nav.buchhaltung }}</small>
        </div>
      </div>
      <nav class="hauptnav" :aria-label="t.nav.haupt">
        <RouterLink v-for="n in nav" :key="n.to" :to="n.to" class="nav-link" exact-active-class="aktiv">
          <i :class="n.icon" aria-hidden="true" />
          <span class="nav-label">{{ n.label }}</span>
          <span v-if="n.to === '/' && anzahlFehler" class="nav-badge fehler" v-tooltip.right="t.nav.fehlerImJournal">{{ anzahlFehler }}</span>
          <span v-else-if="n.to === '/journal' && anzahlOffen" class="nav-badge offen" v-tooltip.right="t.nav.ungeklaerteBuchungen">{{ anzahlOffen }}</span>
          <span v-else-if="n.to === '/belege' && belegeOffen" class="nav-badge offen" v-tooltip.right="t.nav.belegeOhneBuchung">{{ belegeOffen }}</span>
        </RouterLink>
      </nav>
      <div v-if="git" class="git-status">
        <RouterLink to="/verlauf" class="git-zeile" v-tooltip.right="gitTooltip" :aria-label="t.git.zumVerlauf">
          <i class="pi pi-code-branch" aria-hidden="true" />
          <i v-if="git.warnung" class="pi pi-exclamation-triangle git-warnung" :aria-label="t.allgemein.warnung" />
          <span class="git-branch">{{ git.branch ?? 'detached' }}</span>
          <span v-if="git.ahead" class="git-zahl">↑{{ git.ahead }}</span>
          <span v-if="git.behind" class="git-zahl">↓{{ git.behind }}</span>
          <span v-if="geaendert" class="git-geaendert">●{{ geaendert }}</span>
          <i v-if="signiert" class="pi pi-verified git-signiert" :aria-label="t.git.letzterSigniert" />
        </RouterLink>
        <Button
          :label="t.git.sync"
          icon="pi pi-sync"
          size="small"
          text
          :loading="syncLaeuft"
          :disabled="!git.remote"
          v-tooltip.right="git.remote ? t.git.syncTooltip(git.remote) : t.git.keinRemote"
          @click="synchronisieren"
        />
      </div>
      <div class="server-status" :class="{ offline: statusStore.offline }">
        <i class="pi pi-circle-fill" aria-hidden="true" />
        <span>{{ statusStore.offline ? (appStore.app ? t.nav.unterbrochen : t.nav.serverOffline) : statusStore.status ? t.nav.verbunden : '…' }}</span>
      </div>
    </aside>

    <main class="inhalt">
      <RouterView :key="seite" />
    </main>

    <ConfirmDialog :style="{ width: 'min(32rem, 94vw)' }" />
  </div>
  <Toast :position="toastPosition" />
</template>
