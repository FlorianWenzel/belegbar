<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watchEffect } from 'vue'
import { RouterLink, RouterView, useRoute } from 'vue-router'
import Toast from 'primevue/toast'
import ConfirmDialog from 'primevue/confirmdialog'
import Button from 'primevue/button'
import { statusStore, statusLaden, gitStore, gitLaden, appLaden, appStore, einrichtungNoetig } from './store'
import { useSync } from './git'
import { datumZeit } from './format'

const nav = [
  { to: '/', label: 'Übersicht', icon: 'pi pi-home' },
  { to: '/journal', label: 'Journal', icon: 'pi pi-list' },
  { to: '/import', label: 'Import', icon: 'pi pi-upload' },
  { to: '/ustva', label: 'UStVA', icon: 'pi pi-percentage' },
  { to: '/verlauf', label: 'Verlauf', icon: 'pi pi-history' },
  { to: '/einstellungen', label: 'Einstellungen', icon: 'pi pi-cog' },
]

const route = useRoute()

// Setup screen of the app: no navigation
const ohneNavigation = computed(() => !!route.meta.ohneNavigation || einrichtungNoetig())

// Phones: navigation as bottom bar, toasts at the top so they do not cover it
const schmal = window.matchMedia('(max-width: 760px)')
const istSchmal = ref(schmal.matches)
const schmalGeaendert = (e: MediaQueryListEvent) => (istSchmal.value = e.matches)
const toastPosition = computed(() => (istSchmal.value ? 'top-center' : 'bottom-right'))

const anzahlFehler = computed(() => statusStore.status?.fehler.length ?? 0)
const anzahlOffen = computed(() => statusStore.status?.offen.length ?? 0)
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
  if (!einrichtungNoetig()) gitLaden()
}

onMounted(async () => {
  schmal.addEventListener('change', schmalGeaendert)
  if (!appStore.geladen) await appLaden()
  // Android: Klasse für plattformspezifische Abstände (Statusleiste)
  if (appStore.app) document.documentElement.classList.add(`plattform-${appStore.app.plattform}`)
  if (!einrichtungNoetig()) {
    statusLaden()
    gitLaden()
  }
  window.addEventListener('focus', gitWennEingerichtet)
})
onBeforeUnmount(() => {
  window.removeEventListener('focus', gitWennEingerichtet)
  schmal.removeEventListener('change', schmalGeaendert)
})
</script>

<template>
  <div class="layout" :class="{ 'ohne-nav': ohneNavigation }">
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
          <span v-else-if="n.to === '/journal' && anzahlOffen" class="nav-badge offen" v-tooltip.right="'Offene Posten'">{{ anzahlOffen }}</span>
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
      <RouterView />
    </main>

    <Toast :position="toastPosition" />
    <ConfirmDialog :style="{ width: 'min(32rem, 94vw)' }" />
  </div>
</template>
