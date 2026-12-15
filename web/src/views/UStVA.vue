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
import Rich from '../components/Rich.vue'
import { api, ApiError, commitText, fehlerText, istOffline, type UStVA } from '../api'
import { allesLaden } from '../store'
import { aktuellesJahr, aktuellesQuartal, datum, elster, geldImSatz, isoHeute, num, quartalText } from '../format'
import { t } from '../sprache/index.ts'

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

const frist = computed(() => daten.value?.frist ?? null)
const quartalVorbei = computed(() => new Date() > new Date(jahr.value, quartal.value * 3, 0, 23, 59, 59))
const fristUeberschritten = computed(() => !daten.value?.gebucht && !!frist.value && isoHeute() > frist.value)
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
    toast.add({ severity: 'secondary', summary: t.value.ustva.kopiert(kz), detail: wert, life: 2000 })
  } catch {
    toast.add({ severity: 'error', summary: t.value.ustva.kopierenNicht, detail: t.value.ustva.keineZwischenablage, life: 4000 })
  }
}

function verbuchen() {
  const d = daten.value
  if (!d) return
  const korrektur = d.gebucht
  const q = quartalText(d.quartal, d.jahr)
  const tu = t.value.ustva
  confirm.require({
    header: korrektur ? tu.frageKorrektur(q) : tu.frage(q),
    message: korrektur
      ? tu.textKorrektur(geldImSatz(d.nachtrag), datum(d.bis))
      : tu.text(datum(d.bis), geldImSatz(d.kz66), geldImSatz(d.kz83)),
    icon: 'pi pi-book',
    acceptProps: { label: tu.verbuchen, icon: 'pi pi-check' },
    rejectProps: { label: t.value.allgemein.abbrechen, severity: 'secondary', outlined: true },
    accept: async () => {
      bucht.value = true
      try {
        const r = await api.ustvaBuchen(d.jahr, d.quartal)
        daten.value = r
        const commit = r.commit ? ` (${commitText(r.commit)})` : ''
        toast.add({ severity: 'success', summary: tu.verbuchtToast, detail: tu.verbuchtDetail(q, commit), life: 6000 })
        if (r.push_fehler) {
          toast.add({ severity: 'warn', summary: t.value.allgemein.pushFehlgeschlagen, detail: t.value.allgemein.pushDetail(r.push_fehler), life: 10000 })
        }
        allesLaden()
      } catch (e) {
        if (e instanceof ApiError && e.status === 409) {
          toast.add({ severity: 'info', summary: tu.schonVerbucht, detail: e.message, life: 5000 })
          laden()
        } else {
          toast.add({ severity: 'error', summary: tu.fehlgeschlagen, detail: fehlerText(e), life: 8000 })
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
      <h1>{{ t.ustva.titel }}</h1>
      <p>{{ t.ustva.untertitel }}</p>
    </div>
    <div class="werkzeuge">
      <Select v-model="jahr" :options="jahre" :aria-label="t.allgemein.jahr" style="width: 7rem" />
      <SelectButton v-model="quartal" :options="quartale" option-label="label" option-value="value" :allow-empty="false" :aria-label="t.allgemein.quartal" />
    </div>
  </header>

  <Fehlermeldung v-if="fehler" :text="fehler" :offline="offline" @retry="laden" />

  <section class="panel voranmeldung">
    <div class="panel-kopf">
      <div>
        <h2>{{ t.ustva.zeitraum(jahr, quartal) }}</h2>
        <p class="leise klein" style="margin: 0.2rem 0 0">
          <template v-if="daten">{{ datum(daten.von) }} – {{ datum(daten.bis) }}</template>
          <template v-else>&nbsp;</template>
        </p>
      </div>
      <Tag v-if="daten" :value="daten.gebucht ? t.allgemein.verbucht : t.allgemein.offen" :severity="daten.gebucht ? 'success' : 'warn'" :icon="daten.gebucht ? 'pi pi-check' : 'pi pi-clock'" />
    </div>

    <template v-if="laedt && !daten">
      <Skeleton height="3.5rem" class="mb" />
      <Skeleton height="3.5rem" />
    </template>

    <template v-else-if="daten">
      <h3 class="abschnitt">{{ t.ustva.umsaetze }}</h3>
      <div class="zeile">
        <div class="beschreibung">
          {{ t.ustva.kz81 }}
          <div class="leise klein">{{ t.ustva.lautKonto }} <Geld :wert="daten.ust81" /></div>
        </div>
        <div class="kz">81</div>
        <div class="feld"><span class="mono">{{ ganzeEuro(daten.kz81) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="t.ustva.kennzahlKopieren('81')" v-tooltip.left="t.allgemein.kopieren" @click="kopieren(ganzeEuro(daten.kz81), '81')" />
      </div>
      <div v-if="num(daten.kz86) !== 0 || num(daten.ust86) !== 0" class="zeile">
        <div class="beschreibung">
          {{ t.ustva.kz86 }}
          <div class="leise klein">{{ t.ustva.lautKonto }} <Geld :wert="daten.ust86" /></div>
        </div>
        <div class="kz">86</div>
        <div class="feld"><span class="mono">{{ ganzeEuro(daten.kz86) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="t.ustva.kennzahlKopieren('86')" v-tooltip.left="t.allgemein.kopieren" @click="kopieren(ganzeEuro(daten.kz86), '86')" />
      </div>

      <h3 class="abschnitt">{{ t.ustva.vorsteuer }}</h3>
      <div class="zeile">
        <div class="beschreibung">{{ t.ustva.kz66 }}</div>
        <div class="kz">66</div>
        <div class="feld"><span class="mono">{{ elster(daten.kz66) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="t.ustva.kennzahlKopieren('66')" v-tooltip.left="t.allgemein.kopieren" @click="kopieren(elster(daten.kz66), '66')" />
      </div>

      <h3 class="abschnitt">{{ t.ustva.berechnung }}</h3>
      <div class="zeile hervor">
        <div class="beschreibung">
          <Rich :text="t.ustva.kz83" />
          <div class="leise klein">{{ t.ustva.kz83Hinweis }}</div>
        </div>
        <div class="kz">83</div>
        <div class="feld" :class="{ negativ: erstattung }"><span class="mono">{{ elster(daten.kz83) }}</span></div>
        <Button icon="pi pi-copy" text rounded severity="secondary" :aria-label="t.ustva.kennzahlKopieren('83')" v-tooltip.left="t.allgemein.kopieren" @click="kopieren(elster(daten.kz83), '83')" />
      </div>

      <Message v-for="(h, i) in daten.hinweise" :key="i" severity="warn" :closable="false" class="mt">{{ h }}</Message>
      <Message v-if="nachtragOffen" severity="warn" :closable="false" class="mt">
        {{ t.ustva.nachtrag(geldImSatz(daten.nachtrag)) }}
      </Message>

      <p class="ergebnis">
        <template v-if="erstattung">{{ t.ustva.erstattung }} <Geld :wert="-num(daten.kz83)" stark /></template>
        <template v-else-if="num(daten.kz83) > 0">{{ t.ustva.zahllast }} <Geld :wert="daten.kz83" stark /></template>
        <template v-else>{{ t.ustva.keineZahlung }}</template>
      </p>
    </template>
  </section>

  <div class="aktionen" v-if="daten">
    <Message severity="secondary" :closable="false" class="hinweis">
      <i class="pi pi-calendar" /> {{ ' ' }}<Rich :text="t.ustva.abgabe(datum(frist))" />{{ ' ' }}
      <span v-if="fristUeberschritten" style="color: var(--negativ)">{{ t.ustva.ueberschritten }}</span>
      <span v-else-if="!quartalVorbei" class="leise">{{ t.ustva.laeuftNoch }}</span>
    </Message>
    <Button
      v-if="nachtragOffen"
      :label="t.ustva.korrekturVerbuchen"
      icon="pi pi-book"
      severity="warn"
      :loading="bucht"
      v-tooltip.top="t.ustva.korrekturTooltip"
      @click="verbuchen"
    />
    <Button
      v-else-if="!daten.gebucht"
      :label="t.ustva.verbuchen"
      icon="pi pi-book"
      :loading="bucht"
      :disabled="!quartalVorbei"
      v-tooltip.top="quartalVorbei ? t.ustva.verbuchenTooltip : t.ustva.erstNachEnde"
      @click="verbuchen"
    />
    <span v-else class="ok-zeile"><i class="pi pi-check-circle" /> {{ t.ustva.imJournal }}</span>
  </div>
</template>

<style scoped>
.voranmeldung { max-width: 860px; }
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
