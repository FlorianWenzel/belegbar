<script setup lang="ts">
import Message from 'primevue/message'
import Button from 'primevue/button'
import Rich from './Rich.vue'
import { t } from '../sprache/index.ts'

defineProps<{ text: string; offline?: boolean }>()
defineEmits<{ retry: [] }>()
</script>

<template>
  <Message :severity="offline ? 'warn' : 'error'" class="fehlermeldung">
    <div class="fehlermeldung-inhalt">
      <span v-if="offline">
        <strong>{{ t.api.offlineTitel }}</strong>
        {{ ' ' }}<Rich :text="t.api.offlineHilfe" />
      </span>
      <span v-else>{{ text }}</span>
      <Button :label="t.allgemein.erneut" icon="pi pi-refresh" size="small" text @click="$emit('retry')" />
    </div>
  </Message>
</template>
