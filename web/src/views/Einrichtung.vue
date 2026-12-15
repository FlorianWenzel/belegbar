<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import Button from 'primevue/button'
import InputText from 'primevue/inputtext'
import Checkbox from 'primevue/checkbox'
import Message from 'primevue/message'
import SchluesselAnzeige from '../components/Schluessel.vue'
import { appApi, fehlerText, type Schluessel } from '../api'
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
    <header class="kopf">
      <span class="marke-logo" aria-hidden="true">B</span>
      <div>
        <h1>Belegbar einrichten</h1>
        <p class="leise">Deine Buchhaltung liegt in einem git-Repository. Die App holt es per SSH und gleicht Änderungen damit ab.</p>
      </div>
    </header>

    <Message v-if="app?.fehler" severity="warn" class="abstand">
      Das bisherige Datenverzeichnis ließ sich nicht öffnen: {{ app.fehler }}
    </Message>

    <div v-if="desktop" class="wahl" role="tablist">
      <Button
        label="Repository klonen"
        icon="pi pi-cloud-download"
        :outlined="weg !== 'klonen'"
        role="tab"
        :aria-selected="weg === 'klonen'"
        @click="weg = 'klonen'"
      />
      <Button
        label="Vorhandenen Ordner wählen"
        icon="pi pi-folder-open"
        :outlined="weg !== 'ordner'"
        role="tab"
        :aria-selected="weg === 'ordner'"
        @click="weg = 'ordner'"
      />
    </div>

    <template v-if="weg === 'klonen'">
      <section class="panel schritt">
        <h2><span class="nummer">1</span> Zugangsschlüssel eintragen</h2>
        <p>
          Die App hat einen eigenen SSH-Schlüssel erzeugt. Trage den folgenden öffentlichen Schlüssel bei
          GitHub, GitLab oder Gitea als <strong>Deploy-Key mit Schreibzugriff</strong> für das Buchhaltungs-Repository ein.
        </p>
        <SchluesselAnzeige v-if="schluessel" :schluessel="schluessel" />
        <p v-else class="leise">Schlüssel wird erzeugt …</p>
        <details class="hilfe">
          <summary>Wo trage ich den Schlüssel ein?</summary>
          <ul>
            <li><strong>GitHub:</strong> Repository → Settings → Deploy keys → „Add deploy key", Haken bei „Allow write access".</li>
            <li><strong>GitLab:</strong> Repository → Settings → Repository → Deploy keys, „Grant write permissions to this key".</li>
            <li><strong>Gitea/Forgejo:</strong> Repository → Einstellungen → Deploy-Schlüssel, „Schreibzugriff aktivieren".</li>
            <li>
              Für <strong>signierte Commits</strong> denselben Schlüssel zusätzlich in deinem Konto als <em>Signing Key</em>
              hinterlegen (GitHub: Settings → SSH and GPG keys → New SSH key, Key type „Signing Key").
            </li>
          </ul>
        </details>
      </section>

      <section class="panel schritt">
        <h2><span class="nummer">2</span> Repository klonen</h2>
        <form class="formular" @submit.prevent="klonen">
          <label for="url">SSH-Adresse des Repositorys</label>
          <InputText
            id="url"
            v-model="url"
            placeholder="git@github.com:firma/buchhaltung.git"
            autocapitalize="off"
            autocomplete="off"
            spellcheck="false"
            required
          />
          <div class="zwei">
            <div class="feld">
              <label for="name">Name für Commits <span class="leise">(optional)</span></label>
              <InputText id="name" v-model="name" autocomplete="name" />
            </div>
            <div class="feld">
              <label for="email">E-Mail für Commits <span class="leise">(optional)</span></label>
              <InputText id="email" v-model="email" type="email" autocomplete="email" autocapitalize="off" />
            </div>
          </div>
          <div class="option">
            <Checkbox v-model="signieren" input-id="signieren" binary />
            <label for="signieren">Commits mit diesem Schlüssel signieren (SSH-Signatur)</label>
          </div>
          <Message v-if="fehler" severity="error">{{ fehler }}</Message>
          <Button type="submit" label="Klonen und loslegen" icon="pi pi-cloud-download" :loading="laeuft" :disabled="!url.trim()" />
          <p class="leise klein">
            Unbekannte Server werden beim ersten Verbinden vermerkt; ändert sich deren Schlüssel später, verweigert die App die Verbindung.
          </p>
        </form>
      </section>
    </template>

    <section v-else class="panel schritt">
      <h2>Vorhandenes Datenverzeichnis</h2>
      <p>Ein Ordner mit <code>main.beancount</code> (und meist <code>belegbar.toml</code>), z. B. eine vorhandene git-Arbeitskopie. Für git gelten dann deine eigenen Einstellungen (Schlüssel, Signatur).</p>
      <div class="formular">
        <Button label="Ordner auswählen …" icon="pi pi-folder-open" :loading="laeuft" @click="ordnerWaehlen(false)" />
        <label for="pfad">oder Pfad eingeben</label>
        <div class="pfad-zeile">
          <InputText id="pfad" v-model="pfad" placeholder="/Users/…/Buchhaltung" autocapitalize="off" spellcheck="false" />
          <Button label="Übernehmen" :disabled="!pfad.trim() || laeuft" @click="ordnerWaehlen(true)" />
        </div>
        <Message v-if="fehler" severity="error">{{ fehler }}</Message>
      </div>
    </section>
  </div>
</template>

<style scoped>
.einrichtung { max-width: 44rem; margin: 0 auto; display: flex; flex-direction: column; gap: 1rem; }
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
