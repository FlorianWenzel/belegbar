<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import Button from 'primevue/button'
import InputText from 'primevue/inputtext'
import Checkbox from 'primevue/checkbox'
import Message from 'primevue/message'
import SchluesselAnzeige from '../components/Schluessel.vue'
import Rich from '../components/Rich.vue'
import SprachWahl from '../components/SprachWahl.vue'
import { appApi, fehlerText, type Schluessel } from '../api'
import { sprache, t } from '../sprache/index.ts'
import { allesLaden, appStore } from '../store'

const router = useRouter()
const app = computed(() => appStore.app)
const desktop = computed(() => app.value?.desktop ?? false)

/** "klonen" (any git host via SSH) or "ordner" (existing local folder, desktop only) */
const weg = ref<'klonen' | 'ordner'>('klonen')
const schluessel = ref<Schluessel | null>(app.value?.schluessel ?? null)
const url = ref('')
const name = ref('')
const email = ref('')
const signieren = ref(true)
const pfad = ref('')
const laeuft = ref(false)
const fehler = ref<string | null>(null)
// a message in the previous language
watch(sprache, () => (fehler.value = null))

onMounted(async () => {
  if (!schluessel.value) {
    try {
      schluessel.value = await appApi.schluessel()
    } catch (e) {
      fehler.value = fehlerText(e)
    }
  }
})

async function fertig(z: Awaited<ReturnType<typeof appApi.klonen>>) {
  appStore.app = z
  if (z.eingerichtet) {
    await allesLaden()
    router.replace('/')
  }
}

async function klonen() {
  laeuft.value = true
  fehler.value = null
  try {
    await fertig(
      await appApi.klonen({ url: url.value, autor_name: name.value, autor_email: email.value, signieren: signieren.value }),
    )
  } catch (e) {
    fehler.value = fehlerText(e)
  } finally {
    laeuft.value = false
  }
}

async function ordnerWaehlen(mitPfad: boolean) {
  laeuft.value = true
  fehler.value = null
  try {
    await fertig(await appApi.ordner(mitPfad ? pfad.value : undefined))
  } catch (e) {
    fehler.value = fehlerText(e)
  } finally {
    laeuft.value = false
  }
}
</script>

<template>
  <div class="einrichtung">
    <SprachWahl class="sprachwahl" />
    <header class="kopf">
      <span class="marke-logo" aria-hidden="true">B</span>
      <div>
        <h1>{{ t.einrichtung.titel }}</h1>
        <p class="leise">{{ t.einrichtung.untertitel }}</p>
      </div>
    </header>

    <Message v-if="app?.fehler" severity="warn" class="abstand">
      {{ t.einrichtung.nichtGeoeffnet(app.fehler) }}
    </Message>

    <div v-if="desktop" class="wahl" role="tablist">
      <Button
        :label="t.einrichtung.klonen"
        icon="pi pi-cloud-download"
        :outlined="weg !== 'klonen'"
        role="tab"
        :aria-selected="weg === 'klonen'"
        @click="weg = 'klonen'"
      />
      <Button
        :label="t.einrichtung.ordner"
        icon="pi pi-folder-open"
        :outlined="weg !== 'ordner'"
        role="tab"
        :aria-selected="weg === 'ordner'"
        @click="weg = 'ordner'"
      />
    </div>

    <template v-if="weg === 'klonen'">
      <section class="panel schritt">
        <h2><span class="nummer">1</span> {{ t.einrichtung.schluesselEintragen }}</h2>
        <p><Rich :text="t.einrichtung.schluesselText" /></p>
        <SchluesselAnzeige v-if="schluessel" :schluessel="schluessel" />
        <p v-else class="leise">{{ t.einrichtung.schluesselWird }}</p>
        <details class="hilfe">
          <summary>{{ t.einrichtung.wo }}</summary>
          <ul>
            <li><Rich :text="t.einrichtung.github" /></li>
            <li><Rich :text="t.einrichtung.gitlab" /></li>
            <li><Rich :text="t.einrichtung.gitea" /></li>
            <li><Rich :text="t.einrichtung.signierte" /></li>
          </ul>
        </details>
      </section>

      <section class="panel schritt">
        <h2><span class="nummer">2</span> {{ t.einrichtung.klonen }}</h2>
        <form class="formular" @submit.prevent="klonen">
          <label for="url">{{ t.einrichtung.adresse }}</label>
          <InputText
            id="url"
            v-model="url"
            :placeholder="t.einrichtung.adressePlatzhalter"
            autocapitalize="off"
            autocomplete="off"
            spellcheck="false"
            required
          />
          <div class="zwei">
            <div class="feld">
              <label for="name">{{ t.einrichtung.name }} <span class="leise">{{ t.einrichtung.optional }}</span></label>
              <InputText id="name" v-model="name" autocomplete="name" />
            </div>
            <div class="feld">
              <label for="email">{{ t.einrichtung.email }} <span class="leise">{{ t.einrichtung.optional }}</span></label>
              <InputText id="email" v-model="email" type="email" autocomplete="email" autocapitalize="off" />
            </div>
          </div>
          <div class="option">
            <Checkbox v-model="signieren" input-id="signieren" binary />
            <label for="signieren">{{ t.einrichtung.signieren }}</label>
          </div>
          <Message v-if="fehler" severity="error">{{ fehler }}</Message>
          <Button type="submit" :label="t.einrichtung.los" icon="pi pi-cloud-download" :loading="laeuft" :disabled="!url.trim()" />
          <p class="leise klein">
            {{ t.einrichtung.hostHinweis }}
          </p>
        </form>
      </section>
    </template>

    <section v-else class="panel schritt">
      <h2>{{ t.einrichtung.vorhanden }}</h2>
      <p><Rich :text="t.einrichtung.vorhandenText" /></p>
      <div class="formular">
        <Button :label="t.einrichtung.ordnerAuswaehlen" icon="pi pi-folder-open" :loading="laeuft" @click="ordnerWaehlen(false)" />
        <label for="pfad">{{ t.einrichtung.pfad }}</label>
        <div class="pfad-zeile">
          <InputText id="pfad" v-model="pfad" :placeholder="t.einrichtung.pfadPlatzhalter" autocapitalize="off" spellcheck="false" />
          <Button :label="t.einrichtung.uebernehmen" :disabled="!pfad.trim() || laeuft" @click="ordnerWaehlen(true)" />
        </div>
        <Message v-if="fehler" severity="error">{{ fehler }}</Message>
      </div>
    </section>
  </div>
</template>

<style scoped>
.einrichtung { max-width: 44rem; margin: 0 auto; display: flex; flex-direction: column; gap: 1rem; }
.sprachwahl { align-self: flex-end; }
.kopf { display: flex; gap: 0.9rem; align-items: flex-start; }
.kopf h1 { margin: 0; font-size: 1.5rem; }
.kopf p { margin: 0.25rem 0 0; }
.marke-logo {
  flex: none; display: grid; place-items: center; width: 2.5rem; height: 2.5rem; border-radius: 10px;
  background: var(--p-primary-color); color: var(--p-primary-contrast-color); font-weight: 700; font-size: 1.2rem;
}
.wahl { display: flex; gap: 0.5rem; flex-wrap: wrap; }
.schritt h2 { display: flex; align-items: center; gap: 0.5rem; }
.schritt p { margin: 0.75rem 0; }
.nummer {
  display: inline-grid; place-items: center; width: 1.6rem; height: 1.6rem; border-radius: 999px;
  background: var(--p-highlight-background); color: var(--p-highlight-color); font-size: 0.85rem;
}
.hilfe { margin-top: 0.75rem; }
.hilfe summary { cursor: pointer; color: var(--p-primary-color); }
.hilfe ul { padding-left: 1.2rem; margin: 0.5rem 0 0; display: flex; flex-direction: column; gap: 0.35rem; }
.formular { display: flex; flex-direction: column; gap: 0.6rem; margin-top: 0.75rem; }
.formular label { font-weight: 500; font-size: 0.9rem; }
.zwei { display: grid; grid-template-columns: 1fr 1fr; gap: 0.75rem; }
@media (max-width: 560px) { .zwei { grid-template-columns: 1fr; } }
.feld { display: flex; flex-direction: column; gap: 0.35rem; }
.option { display: flex; gap: 0.6rem; align-items: center; }
.option label { font-weight: 400; }
.pfad-zeile { display: flex; gap: 0.5rem; }
.pfad-zeile .p-inputtext { flex: 1; min-width: 0; }
.abstand { margin: 0; }
</style>
