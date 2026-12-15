<script setup lang="ts">
import Button from 'primevue/button'
import { useToast } from 'primevue/usetoast'
import type { Schluessel } from '../api'
import { kopieren } from '../format'
import { t } from '../sprache/index.ts'

const props = defineProps<{ schluessel: Schluessel }>()
const toast = useToast()

async function kopierenKlick() {
  const ok = await kopieren(props.schluessel.schluessel)
  toast.add(
    ok
      ? { severity: 'success', summary: t.value.allgemein.kopiert, detail: t.value.schluessel.kopiert, life: 2500 }
      : { severity: 'warn', summary: t.value.allgemein.nichtKopiert, detail: t.value.schluessel.vonHand, life: 5000 },
  )
}
</script>

<template>
  <div class="schluessel">
    <pre class="schluessel-text mono" :aria-label="t.schluessel.aria">{{ schluessel.schluessel }}</pre>
    <div class="schluessel-zeile">
      <span class="leise klein mono fingerabdruck">{{ schluessel.fingerabdruck }}</span>
      <Button :label="t.allgemein.kopieren" icon="pi pi-copy" size="small" @click="kopierenKlick" />
    </div>
  </div>
</template>

<style scoped>
.schluessel { display: flex; flex-direction: column; gap: 0.5rem; }
.schluessel-text {
  margin: 0; padding: 0.75rem; border-radius: 8px; border: 1px solid var(--rand);
  background: color-mix(in srgb, var(--text) 5%, transparent);
  white-space: pre-wrap; word-break: break-all; font-size: 0.8rem; user-select: all;
}
.schluessel-zeile { display: flex; align-items: center; justify-content: space-between; gap: 0.75rem; flex-wrap: wrap; }
.fingerabdruck { word-break: break-all; }
</style>
