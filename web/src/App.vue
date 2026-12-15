<script setup lang="ts">
import { computed, onMounted, watchEffect } from 'vue'
import { RouterLink, RouterView, useRoute } from 'vue-router'
import Toast from 'primevue/toast'
import ConfirmDialog from 'primevue/confirmdialog'
import { statusStore, statusLaden } from './store'

const nav = [
  { to: '/', label: 'Übersicht', icon: 'pi pi-home' },
  { to: '/journal', label: 'Journal', icon: 'pi pi-list' },
  { to: '/import', label: 'Import', icon: 'pi pi-upload' },
  { to: '/ustva', label: 'UStVA', icon: 'pi pi-percentage' },
]

const anzahlFehler = computed(() => statusStore.status?.fehler.length ?? 0)
const anzahlOffen = computed(() => statusStore.status?.offen.length ?? 0)
const firma = computed(() => statusStore.status?.firma ?? null)

// Browser title: "<page> · <company> · Belegbar" (company from belegbar.toml once loaded)
const route = useRoute()
watchEffect(() => {
  const seite = route.meta.titel as string | undefined
  document.title = [seite, firma.value?.kurzname, 'Belegbar'].filter(Boolean).join(' · ')
})

onMounted(statusLaden)
</script>

<template>
  <div class="layout">
    <aside class="seitenleiste">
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
      <div class="server-status" :class="{ offline: statusStore.offline }">
        <i class="pi pi-circle-fill" aria-hidden="true" />
        <span>{{ statusStore.offline ? 'Server offline' : statusStore.status ? 'Verbunden' : '…' }}</span>
      </div>
    </aside>

    <main class="inhalt">
      <RouterView />
    </main>

    <Toast position="bottom-right" />
    <ConfirmDialog :style="{ width: 'min(32rem, 94vw)' }" />
  </div>
</template>
