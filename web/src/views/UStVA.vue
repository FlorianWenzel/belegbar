<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Select from 'primevue/select'
import SelectButton from 'primevue/selectbutton'
import Button from 'primevue/button'
import Tag from 'primevue/tag'
import Message from 'primevue/message'
import Skeleton from 'primevue/skeleton'
import { useConfirm } from 'primevue/useconfirm'
import { useToast } from 'primevue/usetoast'
import Geld from '../components/Geld.vue'
import Fehlermeldung from '../components/Fehlermeldung.vue'
import { api, ApiError, commitText, fehlerText, istOffline, type UStVA } from '../api'
import { allesLaden } from '../store'
import { aktuellesJahr, aktuellesQuartal, datum, datumDE, elster, num, ustvaFrist } from '../format'

const route = useRoute()
const router = useRouter()
const confirm = useConfirm()
const toast = useToast()

const jetzt = aktuellesJahr()
const jahre = Array.from({ length: 6 }, (_, i) => jetzt - i)
const quartale = [1, 2, 3, 4].map((q) => ({ label: `Q${q}`, value: q }))

const jahr = ref<number>(Number(route.query.jahr) || jetzt)
const quartal = ref<number>(Number(route.query.quartal) || aktuellesQuartal())

const daten = ref<UStVA | null>(null)
const laedt = ref(false)
const bucht = ref(false)
const fehler = ref<string | null>(null)
const offline = ref(false)

async function laden() {
  laedt.value = true
  fehler.value = null
  offline.value = false
  try {
    daten.value = await api.ustva(jahr.value, quartal.value)
  } catch (e) {
    daten.value = null
    fehler.value = fehlerText(e)
    offline.value = istOffline(e)
  } finally {
    laedt.value = false
  }
}

watch([jahr, quartal], ([j, q]) => {
  router.replace({ query: { jahr: String(j), quartal: String(q) } })
  laden()
})
onMounted(laden)

const frist = computed(() => ustvaFrist(jahr.value, quartal.value))
const quartalVorbei = computed(() => new Date() > new Date(jahr.value, quartal.value * 3, 0, 23, 59, 59))
const fristUeberschritten = computed(() => !daten.value?.gebucht && new Date() > new Date(frist.value.getTime() + 86_399_000))
const erstattung = computed(() => daten.value != null && num(daten.value.kz83) < 0)
/** booked, but VAT bookings of the quarter were added afterwards → correction entry */
const nachtragOffen = computed(() => daten.value != null && daten.value.gebucht && num(daten.value.nachtrag) !== 0)
/** ELSTER: Bemessungsgrundlagen in whole euros (cents dropped) */
function ganzeEuro(wert: string): string {
  return String(Math.trunc(num(wert)))
}

async function kopieren(wert: string, kz: string) {
  try {
    await navigator.clipboard.writeText(wert)
    toast.add({ severity: 'secondary', summary: `Kz. ${kz} kopiert`, detail: wert, life: 2000 })
  } catch {
    toast.add({ severity: 'error', summary: 'Kopieren nicht möglich', detail: 'Zwischenablage nicht verfügbar.', life: 4000 })
  }
}

function verbuchen() {
  const d = daten.value
  if (!d) return
  const korrektur = d.gebucht
  confirm.require({
    header: korrektur ? `Korrektur zu UStVA Q${d.quartal}/${d.jahr} verbuchen?` : `UStVA Q${d.quartal}/${d.jahr} verbuchen?`,
    message: korrektur
      ? `Nach der Abschlussbuchung kamen Buchungen dieses Quartals hinzu (Nachtrag Kz. 83: ${elster(d.nachtrag)} €). ` +
        `Es wird eine Korrekturbuchung zum ${datum(d.bis)} geschrieben, die die Steuerkonten wieder ausgleicht. ` +
        `Die Voranmeldung muss bei ELSTER berichtigt werden.`
      : `Es wird eine Abschlussbuchung zum ${datum(d.bis)} ins Journal geschrieben: ` +
        `Umsatzsteuer und Vorsteuer (Kz. 66: ${elster(d.kz66)} €) werden auf die Umsatzsteuer-Forderung bzw. -Verbindlichkeit umgebucht ` +
        `(Kz. 83: ${elster(d.kz83)} €). Erst verbuchen, nachdem die Voranmeldung bei ELSTER übermittelt wurde.`,
    icon: 'pi pi-book',
    acceptProps: { label: 'Verbuchen', icon: 'pi pi-check' },
    rejectProps: { label: 'Abbrechen', severity: 'secondary', outlined: true },
    accept: async () => {
      bucht.value = true
      try {
        const r = await api.ustvaBuchen(d.jahr, d.quartal)
        daten.value = r
        const commit = r.commit ? ` (${commitText(r.commit)})` : ''
        toast.add({ severity: 'success', summary: 'Verbucht', detail: `UStVA Q${d.quartal}/${d.jahr} wurde ins Journal geschrieben${commit}.`, life: 6000 })
        if (r.push_fehler) {
          toast.add({ severity: 'warn', summary: 'Push fehlgeschlagen', detail: `Der Commit ist lokal gespeichert. ${r.push_fehler}`, life: 10000 })
        }
        allesLaden()
      } catch (e) {
        if (e instanceof ApiError && e.status === 409) {
          toast.add({ severity: 'info', summary: 'Bereits verbucht', detail: e.message, life: 5000 })
          laden()
        } else {
          toast.add({ severity: 'error', summary: 'Verbuchen fehlgeschlagen', detail: fehlerText(e), life: 8000 })
        }
      } finally {
        bucht.value = false
      }
    },
  })
}
</script>

<template>
  <header class="seitenkopf">
    <div>
      <h1>Umsatzsteuer-Voranmeldung</h1>
      <p>Quartalsweise Abgabe über ELSTER</p>
    </div>
    <div class="werkzeuge">
      <Select v-model="jahr" :options="jahre" aria-label="Jahr" style="width: 7rem" />
      <SelectButton v-model="quartal" :options="quartale" option-label="label" option-value="value" :allow-empty="false" aria-label="Quartal" />
    </div>
  </header>

  <Fehlermeldung v-if="fehler" :text="fehler" :offline="offline" @retry="laden" />

  <section class="panel formular">
    <div class="panel-kopf">
      <div>
        <h2>Voranmeldungszeitraum {{ jahr }} · {{ quartal }}. Kalendervierteljahr</h2>
        <p class="leise klein" style="margin: 0.2rem 0 0">
          <template v-if="daten">{{ datum(daten.von) }} – {{ datum(daten.bis) }}</template>
          <template v-else>&nbsp;</template>
        </p>
      </div>
      <Tag v-if="daten" :value="daten.gebucht ? 'verbucht' : 'offen'" :severity="daten.gebucht ? 'success' : 'warn'" :icon="daten.gebucht ? 'pi pi-check' : 'pi pi-clock'" />
    </div>

    <template v-if="laedt && !daten">
      <Skeleton height="3.5rem" class="mb" />
      <Skeleton height="3.5rem" />
    </template>

    <template v-else-if="daten">
      <h3 class="abschnitt">Steuerpflichtige Umsätze</h3>
      <div class="zeile">
        <div class="beschreibung">
          Umsätze zum Steuersatz von 19 % (Bemessungsgrundlage ohne Umsatzsteuer, volle Euro)
          <div class="leise klein">Umsatzsteuer laut Konto: <Geld :wert="daten.ust81" /></div>
        </div>
        <div class="kz">81</div>
        <div class="feld"><span class="mono">{{ ganzeEuro(daten.kz81) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="'Kennzahl 81 kopieren'" v-tooltip.left="'Kopieren'" @click="kopieren(ganzeEuro(daten.kz81), '81')" />
      </div>
      <div v-if="num(daten.kz86) !== 0 || num(daten.ust86) !== 0" class="zeile">
        <div class="beschreibung">
          Umsätze zum Steuersatz von 7 % (Bemessungsgrundlage ohne Umsatzsteuer, volle Euro)
          <div class="leise klein">Umsatzsteuer laut Konto: <Geld :wert="daten.ust86" /></div>
        </div>
        <div class="kz">86</div>
        <div class="feld"><span class="mono">{{ ganzeEuro(daten.kz86) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="'Kennzahl 86 kopieren'" v-tooltip.left="'Kopieren'" @click="kopieren(ganzeEuro(daten.kz86), '86')" />
      </div>

      <h3 class="abschnitt">Abziehbare Vorsteuerbeträge</h3>
      <div class="zeile">
        <div class="beschreibung">Vorsteuerbeträge aus Rechnungen von anderen Unternehmern (§ 15 Abs. 1 Satz 1 Nr. 1 UStG)</div>
        <div class="kz">66</div>
        <div class="feld"><span class="mono">{{ elster(daten.kz66) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="'Kennzahl 66 kopieren'" v-tooltip.left="'Kopieren'" @click="kopieren(elster(daten.kz66), '66')" />
      </div>

      <h3 class="abschnitt">Berechnung</h3>
      <div class="zeile hervor">
        <div class="beschreibung">
          <strong>Verbleibende Umsatzsteuer-Vorauszahlung</strong> bzw. <strong>verbleibender Überschuss</strong>
          <div class="leise klein">Überschuss mit Minuszeichen eintragen</div>
        </div>
        <div class="kz">83</div>
        <div class="feld" :class="{ negativ: erstattung }"><span class="mono">{{ elster(daten.kz83) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="'Kennzahl 83 kopieren'" v-tooltip.left="'Kopieren'" @click="kopieren(elster(daten.kz83), '83')" />
      </div>

      <Message v-for="(h, i) in daten.hinweise" :key="i" severity="warn" :closable="false" class="mt">{{ h }}</Message>
      <Message v-if="nachtragOffen" severity="warn" :closable="false" class="mt">
        Nach der Abschlussbuchung kamen Buchungen dieses Quartals hinzu: Nachtrag Kz. 83 {{ elster(daten.nachtrag) }} €.
        Die Voranmeldung bei ELSTER berichtigen und die Korrektur verbuchen.
      </Message>

      <p class="ergebnis">
        <template v-if="erstattung">Erstattung durch das Finanzamt: <Geld :wert="-num(daten.kz83)" stark /></template>
        <template v-else-if="num(daten.kz83) > 0">Zahllast an das Finanzamt: <Geld :wert="daten.kz83" stark /></template>
        <template v-else>Keine Zahlung oder Erstattung.</template>
      </p>
    </template>
  </section>

  <div class="aktionen" v-if="daten">
    <Message severity="secondary" :closable="false" class="hinweis">
      <i class="pi pi-calendar" /> Abgabe bis zum 10. des Folgemonats nach Quartalsende –
      für dieses Quartal bis <strong>{{ datumDE(frist) }}</strong>.
      <span v-if="fristUeberschritten" style="color: var(--negativ)"> Frist überschritten.</span>
      <span v-else-if="!quartalVorbei" class="leise"> Das Quartal läuft noch; Werte können sich ändern.</span>
    </Message>
    <Button
      v-if="nachtragOffen"
      label="Korrektur verbuchen"
      icon="pi pi-book"
      severity="warn"
      :loading="bucht"
      v-tooltip.top="'Korrekturbuchung über den Nachtrag ins Journal schreiben'"
      @click="verbuchen"
    />
    <Button
      v-else-if="!daten.gebucht"
      label="Verbuchen"
      icon="pi pi-book"
      :loading="bucht"
      :disabled="!quartalVorbei"
      v-tooltip.top="quartalVorbei ? 'Abschlussbuchung ins Journal schreiben' : 'Erst nach Quartalsende möglich'"
      @click="verbuchen"
    />
    <span v-else class="ok-zeile"><i class="pi pi-check-circle" /> Abschlussbuchung ist im Journal</span>
  </div>
</template>

<style scoped>
.formular { max-width: 860px; }
.abschnitt { margin: 1.25rem 0 0.5rem; font-size: 0.8rem; font-weight: 600; text-transform: uppercase; letter-spacing: 0.04em; color: var(--text-leise); }
.zeile {
  display: grid; grid-template-columns: 1fr 3rem 9rem 2.5rem; align-items: center; gap: 0.75rem;
  padding: 0.75rem 0.75rem; border: 1px solid var(--rand); border-radius: 8px;
}
.zeile.hervor { background: color-mix(in srgb, var(--p-primary-color) 6%, transparent); }
.kz {
  justify-self: center; font-weight: 700; font-variant-numeric: tabular-nums;
  padding: 0.15rem 0.45rem; border-radius: 4px; background: color-mix(in srgb, var(--text) 8%, transparent);
}
.feld {
  text-align: right; padding: 0.4rem 0.6rem; border: 1px solid var(--rand); border-radius: 6px;
  background: var(--bg); font-size: 1.05rem; font-variant-numeric: tabular-nums;
}
.feld.negativ { color: var(--negativ); }
.ergebnis { margin: 1rem 0 0; }
.aktionen { display: flex; flex-wrap: wrap; align-items: center; gap: 1rem; margin-top: 1rem; max-width: 860px; justify-content: space-between; }
.hinweis { flex: 1; min-width: 16rem; }
.mb { margin-bottom: 0.75rem; }
.mt { margin-top: 0.75rem; }

@media (max-width: 560px) {
  .zeile { grid-template-columns: 1fr auto 2.5rem; }
  .beschreibung { grid-column: 1 / -1; }
  .kz { justify-self: start; }
}
</style>
