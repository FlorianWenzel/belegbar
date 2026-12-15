<script setup lang="ts">
import { computed } from 'vue'
import { geld, negativ } from '../format'
import type { Dezimal } from '../api'

const props = defineProps<{ wert: Dezimal | number | null | undefined; stark?: boolean }>()
const neg = computed(() => props.wert != null && negativ(props.wert))
</script>

<template>
  <span class="geld" :class="{ negativ: neg, stark }">{{ geld(wert) }}</span>
</template>
