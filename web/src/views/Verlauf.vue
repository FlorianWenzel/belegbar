<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import Button from 'primevue/button'
import Tag from 'primevue/tag'
import Message from 'primevue/message'
import Skeleton from 'primevue/skeleton'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { api, fehlerText, istOffline, type CommitInfo } from '../api'
import { gitStore, gitLaden } from '../store'
import { useSync } from '../git'
import { datumZeit } from '../format'
import Rich from '../components/Rich.vue'
import { t } from '../sprache/index.ts'

const commits = ref<CommitInfo[]>([])
const laedt = ref(false)
const fehler = ref<string | null>(null)
const offline = ref(false)
const anzahl = ref(20)
const offen = reactive(new Set<string>())

const git = computed(() => gitStore.status)
const { laeuft: syncLaeuft, synchronisieren } = useSync()

async function laden() {
  laedt.value = true
  fehler.value = null
  offline.value = false
  await gitLaden()
  if (gitStore.status && !gitStore.status.aktiv) {
    commits.value = []
    laedt.value = false
    return
  }
  try {
    commits.value = await api.verlauf(anzahl.value)
  } catch (e) {
    fehler.value = fehlerText(e)
    offline.value = istOffline(e)
  } finally {
    laedt.value = false
  }
}

async function sync() {
  await synchronisieren()
  laden()
}

function mehr() {
  anzahl.value += 20
  laden()
}

onMounted(laden)

const SICHTBAR = 4

function signatur(c: CommitInfo): { text: string; severity: string; icon: string } {
  const v = t.value.verlauf
  if (!c.signiert) return { text: v.unsigniert, severity: 'secondary', icon: 'pi pi-minus-circle' }
  if (c.signatur_gueltig) return { text: v.signiert, severity: 'success', icon: 'pi pi-verified' }
  if (c.signatur === 'B') return { text: v.ungueltig, severity: 'danger', icon: 'pi pi-times-circle' }
  if (c.signatur === 'E') return { text: v.nichtPruefbar, severity: 'warn', icon: 'pi pi-question-circle' }
  return { text: v.abgelaufen, severity: 'warn', icon: 'pi pi-exclamation-circle' }
}
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>{{ t.verlauf.titel }}</h1>
      <p v-if="git?.aktiv">
        <Rich :text="t.verlauf.untertitel(git.branch ?? 'detached')" />
        <template v-if="git.remote_url"> · {{ git.remote }} <span class="mono">{{ git.remote_url }}</span></template>
      </p>
      <p v-else>{{ t.verlauf.untertitelOhne }}</p>
    </div>
    <div class="werkzeuge">
      <Button icon="pi pi-refresh" text rounded severity="secondary" :aria-label="t.allgemein.neuLaden" v-tooltip.left="t.allgemein.neuLaden" :loading="laedt" @click="laden" />
      <Button
        v-if="git?.aktiv"
        :label="t.git.sync"
        icon="pi pi-sync"
        :loading="syncLaeuft"
        :disabled="!git.remote"
        @click="sync"
      />
    </div>
  </header>

  <Fehlermeldung v-if="fehler" :text="fehler" :offline="offline" @retry="laden" />

  <Message v-if="git && !git.aktiv" severity="secondary" :closable="false" class="hinweis-block">
    <Rich :text="t.verlauf.inaktiv(git.grund ?? '')" />
  </Message>

  <template v-else>
    <div v-if="git?.aktiv" class="kennzahlen">
      <div class="panel kennzahl">
        <span class="label">{{ t.verlauf.abstand }}</span>
        <span class="wert">↑{{ git.ahead ?? '–' }} ↓{{ git.behind ?? '–' }}</span>
        <span class="hinweis">{{ git.letzter_fetch ? t.allgemein.stand(datumZeit(git.letzter_fetch)) : t.git.nieGefetcht }}</span>
      </div>
      <div class="panel kennzahl">
        <span class="label">{{ t.verlauf.nichtCommittet }}</span>
        <span class="wert">{{ git.geaendert?.length ?? 0 }}</span>
        <span class="hinweis">{{ git.geaendert?.length ? t.verlauf.dateienMitAenderungen : t.verlauf.sauber }}</span>
      </div>
      <div class="panel kennzahl">
        <span class="label">{{ t.verlauf.autoPush }}</span>
        <span class="wert">{{ git.auto_push ? t.verlauf.an : t.verlauf.aus }}</span>
        <span class="hinweis">{{ t.verlauf.autoPushHinweis }}</span>
      </div>
    </div>

    <section v-if="git?.geaendert?.length" class="panel" style="margin-bottom: 1rem">
      <div class="panel-kopf"><h2>{{ t.verlauf.nichtCommitteteDateien }}</h2></div>
      <ul class="liste">
        <li v-for="d in git.geaendert" :key="d"><i class="pi pi-pencil leise" aria-hidden="true" /><span class="mono">{{ d }}</span></li>
      </ul>
    </section>

    <section class="panel">
      <div class="panel-kopf"><h2>{{ t.verlauf.commits }}</h2></div>
      <template v-if="laedt && !commits.length">
        <Skeleton height="3rem" class="mb" />
        <Skeleton height="3rem" class="mb" />
        <Skeleton height="3rem" />
      </template>
      <p v-else-if="!commits.length" class="leise">{{ t.verlauf.keineCommits }}</p>
      <ul v-else class="liste commits">
        <li v-for="c in commits" :key="c.hash" class="commit">
          <div class="commit-kopf">
            <strong class="betreff">{{ c.betreff }}</strong>
            <Tag :value="signatur(c).text" :severity="signatur(c).severity" :icon="signatur(c).icon" />
          </div>
          <div class="leise klein meta">
            <span class="mono" :title="c.hash">{{ c.kurz }}</span>
            <span>{{ datumZeit(c.datum) }}</span>
            <span :title="c.email">{{ c.autor }}</span>
          </div>
          <ul class="dateien klein">
            <li v-for="d in offen.has(c.hash) ? c.dateien : c.dateien.slice(0, SICHTBAR)" :key="d" class="mono">{{ d }}</li>
            <li v-if="c.dateien.length > SICHTBAR && !offen.has(c.hash)">
              <a href="#" @click.prevent="offen.add(c.hash)">{{ t.verlauf.weitere(c.dateien.length - SICHTBAR) }}</a>
            </li>
          </ul>
        </li>
      </ul>
      <div v-if="commits.length >= anzahl" class="mehr">
        <Button :label="t.verlauf.aeltere" text size="small" icon="pi pi-angle-down" :loading="laedt" @click="mehr" />
      </div>
    </section>
  </template>
</template>

<style scoped>
.commits > li.commit { display: block; padding: 0.75rem 0; }
.commit-kopf { display: flex; align-items: center; justify-content: space-between; gap: 0.75rem; flex-wrap: wrap; }
.betreff { font-weight: 600; }
.meta { display: flex; gap: 0.9rem; flex-wrap: wrap; margin-top: 0.15rem; }
.dateien { list-style: none; margin: 0.35rem 0 0; padding: 0 0 0 0.75rem; border-left: 2px solid var(--rand); color: var(--text-leise); }
.dateien li { padding: 0.05rem 0; word-break: break-all; }
.mehr { display: flex; justify-content: center; margin-top: 0.5rem; }
.mb { margin-bottom: 0.75rem; }
.hinweis-block { max-width: 860px; }
</style>
