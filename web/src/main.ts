import { createApp } from 'vue'
import PrimeVue from 'primevue/config'
import Aura from '@primeuix/themes/aura'
import { definePreset } from '@primeuix/themes'
import ToastService from 'primevue/toastservice'
import ConfirmationService from 'primevue/confirmationservice'
import Tooltip from 'primevue/tooltip'
import 'primeicons/primeicons.css'
import './style.css'

import App from './App.vue'
import { router } from './router'
import { t } from './sprache/index.ts'
import { appLaden } from './store'

// Calm teal primary instead of Aura's default emerald.
const Belegbar = definePreset(Aura, {
  semantic: {
    primary: {
      50: '{teal.50}', 100: '{teal.100}', 200: '{teal.200}', 300: '{teal.300}', 400: '{teal.400}',
      500: '{teal.500}', 600: '{teal.600}', 700: '{teal.700}', 800: '{teal.800}', 900: '{teal.900}', 950: '{teal.950}',
    },
  },
})

// Erst der Zustand der App: Er nennt die Sprache dieses Geräts, sonst blitzt beim Start die andere auf.
appLaden().then(() =>
  createApp(App)
    .use(router)
    .use(PrimeVue, {
      theme: { preset: Belegbar, options: { darkModeSelector: 'system' } },
      // nach einem Wechsel der Sprache setzt App.vue die Texte neu
      locale: structuredClone(t.value.primevue),
    })
    .use(ToastService)
    .use(ConfirmationService)
    .directive('tooltip', Tooltip)
    .mount('#app'),
)
