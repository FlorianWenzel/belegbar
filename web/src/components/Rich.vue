<script setup lang="ts">
import { computed } from 'vue'
import { RouterLink } from 'vue-router'

/** Übersetzter Satz mit `code`, **fett**, *kursiv* und [Verweis](/pfad) – kein HTML. */
const props = defineProps<{ text: string }>()

interface Teil {
  art: 'text' | 'code' | 'fett' | 'kursiv' | 'verweis'
  text: string
  ziel?: string
}

const teile = computed<Teil[]>(() => {
  const aus: Teil[] = []
  let ende = 0
  for (const m of props.text.matchAll(/`([^`]+)`|\*\*([^*]+)\*\*|\*([^*]+)\*|\[([^\]]+)\]\((\/[^)]*)\)/g)) {
    if (m.index > ende) aus.push({ art: 'text', text: props.text.slice(ende, m.index) })
    if (m[1] !== undefined) aus.push({ art: 'code', text: m[1] })
    else if (m[2] !== undefined) aus.push({ art: 'fett', text: m[2] })
    else if (m[3] !== undefined) aus.push({ art: 'kursiv', text: m[3] })
    else aus.push({ art: 'verweis', text: m[4], ziel: m[5] })
    ende = m.index + m[0].length
  }
  if (ende < props.text.length) aus.push({ art: 'text', text: props.text.slice(ende) })
  return aus
})
</script>

<template>
  <template v-for="(p, i) in teile" :key="i">
    <code v-if="p.art === 'code'">{{ p.text }}</code>
    <strong v-else-if="p.art === 'fett'">{{ p.text }}</strong>
    <em v-else-if="p.art === 'kursiv'">{{ p.text }}</em>
    <RouterLink v-else-if="p.art === 'verweis'" :to="p.ziel!">{{ p.text }}</RouterLink>
    <template v-else>{{ p.text }}</template>
  </template>
</template>
