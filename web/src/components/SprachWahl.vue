<script setup lang="ts">
import { ref } from 'vue'
import SelectButton from 'primevue/selectbutton'
import { useToast } from 'primevue/usetoast'
import { fehlerText } from '../api'
import { sprache, SPRACHEN, t, type Sprache } from '../sprache/index.ts'
import { spracheSetzen } from '../store'

/** Deutsch / English; gilt sofort und nur für dieses Gerät */
const toast = useToast()
const laeuft = ref(false)

async function waehlen(s: Sprache) {
  laeuft.value = true
  try {
    await spracheSetzen(s)
  } catch (e) {
    toast.add({ severity: 'warn', summary: t.value.sprache.nichtGespeichert, detail: fehlerText(e), life: 8000 })
  } finally {
    laeuft.value = false
  }
}
</script>

<template>
  <SelectButton
    :model-value="sprache"
    :options="SPRACHEN"
    option-label="name"
    option-value="wert"
    :allow-empty="false"
    :disabled="laeuft"
    :aria-label="t.sprache.titel"
    @update:model-value="waehlen"
  />
</template>
