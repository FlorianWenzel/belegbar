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

// Calm teal primary instead of Aura's default emerald.
const Belegbar = definePreset(Aura, {
  semantic: {
    primary: {
      50: '{teal.50}', 100: '{teal.100}', 200: '{teal.200}', 300: '{teal.300}', 400: '{teal.400}',
      500: '{teal.500}', 600: '{teal.600}', 700: '{teal.700}', 800: '{teal.800}', 900: '{teal.900}', 950: '{teal.950}',
    },
  },
})

createApp(App)
  .use(router)
  .use(PrimeVue, {
    theme: { preset: Belegbar, options: { darkModeSelector: 'system' } },
    locale: {
      accept: 'Ja',
      reject: 'Nein',
      choose: 'Auswählen',
      upload: 'Hochladen',
      cancel: 'Abbrechen',
      emptyMessage: 'Keine Einträge',
      emptyFilterMessage: 'Keine Treffer',
      emptySearchMessage: 'Keine Treffer',
      emptySelectionMessage: 'Keine Auswahl',
      pending: 'Ausstehend',
      completed: 'Abgeschlossen',
      fileSizeTypes: ['B', 'KB', 'MB', 'GB', 'TB', 'PB', 'EB', 'ZB', 'YB'],
      dayNames: ['Sonntag', 'Montag', 'Dienstag', 'Mittwoch', 'Donnerstag', 'Freitag', 'Samstag'],
      dayNamesShort: ['So', 'Mo', 'Di', 'Mi', 'Do', 'Fr', 'Sa'],
      dayNamesMin: ['So', 'Mo', 'Di', 'Mi', 'Do', 'Fr', 'Sa'],
      monthNames: ['Januar', 'Februar', 'März', 'April', 'Mai', 'Juni', 'Juli', 'August', 'September', 'Oktober', 'November', 'Dezember'],
      monthNamesShort: ['Jan', 'Feb', 'Mär', 'Apr', 'Mai', 'Jun', 'Jul', 'Aug', 'Sep', 'Okt', 'Nov', 'Dez'],
      firstDayOfWeek: 1,
      dateFormat: 'dd.mm.yy',
      aria: { close: 'Schließen', expandRow: 'Zeile aufklappen', collapseRow: 'Zeile zuklappen' },
    },
  })
  .use(ToastService)
  .use(ConfirmationService)
  .directive('tooltip', Tooltip)
  .mount('#app')
