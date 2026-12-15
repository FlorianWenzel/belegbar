<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { appApi, fehlerText } from '../api'
import { t } from '../sprache/index.ts'
import { appStore } from '../store'

/** Preview of a receipt: image, PDF (Android's WebView has no PDF viewer: pages as images), XML as text. */
const props = defineProps<{ url: string; datei: string }>()

const endung = computed(() => props.datei.split('.').pop()?.toLowerCase() ?? '')
const seitenweise = computed(() => endung.value === 'pdf' && appStore.app?.plattform === 'android')
const seiten = ref<string[] | null>(null)
const xml = ref<string | null>(null)
const fehler = ref<string | null>(null)

watch(
  () => props.datei,
  async (datei) => {
    seiten.value = xml.value = fehler.value = null
    try {
      if (seitenweise.value) {
        const s = await appApi.pdfSeiten(datei)
        if (props.datei === datei) seiten.value = s.seiten
      } else if (endung.value === 'xml') {
        const inhalt = await (await fetch(props.url)).text()
        if (props.datei === datei) xml.value = inhalt
      }
    } catch (e) {
      fehler.value = fehlerText(e)
    }
  },
  { immediate: true },
)
</script>

<template>
  <div class="vorschau">
    <p v-if="fehler" class="leise">{{ t.beleg.keineVorschau(fehler) }}</p>
    <template v-else-if="seitenweise">
      <p v-if="!seiten" class="leise">{{ t.beleg.vorschauLaedt }}</p>
      <img v-for="(s, i) in seiten ?? []" :key="i" :src="s" :alt="t.beleg.seite(i + 1)" />
    </template>
    <iframe v-else-if="endung === 'pdf'" :src="url" :title="t.beleg.vorschau" />
    <pre v-else-if="endung === 'xml'">{{ xml ?? t.beleg.vorschauLaedt }}</pre>
    <img v-else :src="url" :alt="t.allgemein.beleg" />
  </div>
</template>

<style scoped>
.vorschau { border: 1px solid var(--rand); border-radius: var(--radius); overflow: auto; background: var(--bg); height: 100%; min-height: 16rem; max-height: 70vh; }
.vorschau iframe { width: 100%; height: 68vh; border: 0; display: block; }
.vorschau img { width: 100%; display: block; }
.vorschau img + img { border-top: 1px solid var(--rand); }
.vorschau pre { margin: 0; padding: 0.75rem; font-size: 0.75rem; white-space: pre-wrap; word-break: break-all; }
.vorschau p { padding: 1rem; margin: 0; }
@media (max-width: 760px) { .vorschau { max-height: 45vh; } .vorschau iframe { height: 43vh; } }
</style>
