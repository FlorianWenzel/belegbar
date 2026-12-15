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

// Farben und Formen nach dem Logo: Blau statt Auras Grün, kühles Anthrazit im Dunkeln, runde Knöpfe.
const Belegbar = definePreset(Aura, {
  primitive: {
    borderRadius: { none: '0', xs: '4px', sm: '6px', md: '10px', lg: '12px', xl: '16px' },
  },
  semantic: {
    primary: {
      50: '#eff8ff', 100: '#dbeefe', 200: '#b9dffe', 300: '#86caff', 400: '#4ab1ff',
      500: '#128ff5', 600: '#0576d6', 700: '#0567bd', 800: '#0a5496', 900: '#0e467b', 950: '#0a2c50',
    },
    colorScheme: {
      light: {
        primary: { color: '{primary.600}', contrastColor: '#ffffff', hoverColor: '{primary.700}', activeColor: '{primary.800}' },
      },
      dark: {
        surface: {
          0: '#ffffff', 50: '#f3f5f7', 100: '#e4e8ec', 200: '#cdd3da', 300: '#b0b8c1', 400: '#98a1ab',
          500: '#727b86', 600: '#515963', 700: '#3a4149', 800: '#2a2f36', 900: '#1a1d21', 950: '#121417',
        },
      },
    },
  },
  components: {
    button: { root: { borderRadius: '999px' } },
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
