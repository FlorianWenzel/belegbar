<script setup lang="ts">
import { computed } from 'vue'
import { betragLesen, geld } from '../format'
import { t } from '../sprache/index.ts'

/** Unter einem Betragsfeld: der gelesene Wert, damit „1.234“ und „1,234“ nicht verwechselt werden. */
const props = defineProps<{ eingabe: string; waehrung?: string }>()
const wert = computed(() => betragLesen(props.eingabe))
const anzeige = computed(() => (wert.value === null ? '' : geld(wert.value, props.waehrung)))
</script>

<template>
  <small v-if="eingabe.trim()" class="betrag-hinweis" :class="{ falsch: wert === null }" aria-live="polite">
    {{ wert === null ? t.allgemein.betragUngueltig : `= ${anzeige}` }}
  </small>
</template>

<style scoped>
.betrag-hinweis { font-variant-numeric: tabular-nums; }
.falsch { color: var(--negativ); }
</style>
