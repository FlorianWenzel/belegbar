<script setup lang="ts">
import Message from 'primevue/message'
import Button from 'primevue/button'

defineProps<{ text: string; offline?: boolean }>()
defineEmits<{ retry: [] }>()
</script>

<template>
  <Message :severity="offline ? 'warn' : 'error'" class="fehlermeldung">
    <div class="fehlermeldung-inhalt">
      <span v-if="offline">
        <strong>Server nicht erreichbar.</strong>
        Bitte <code>belegbar --daten &lt;datenverzeichnis&gt; serve</code> starten.
      </span>
      <span v-else>{{ text }}</span>
      <Button label="Erneut versuchen" icon="pi pi-refresh" size="small" text @click="$emit('retry')" />
    </div>
  </Message>
</template>
