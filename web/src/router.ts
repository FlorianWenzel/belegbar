import { appLaden, appStore, einrichtungNoetig } from './store'
import { createRouter, createWebHistory } from 'vue-router'

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    { path: '/', name: 'uebersicht', component: () => import('./views/Uebersicht.vue'), meta: { titel: 'Übersicht' } },
    { path: '/journal', name: 'journal', component: () => import('./views/Journal.vue'), meta: { titel: 'Journal' } },
    { path: '/belege', name: 'belege', component: () => import('./views/Belege.vue'), meta: { titel: 'Belege' } },
    { path: '/import', name: 'import', component: () => import('./views/Import.vue'), meta: { titel: 'Import' } },
    { path: '/ustva', name: 'ustva', component: () => import('./views/UStVA.vue'), meta: { titel: 'UStVA' } },
    { path: '/verlauf', name: 'verlauf', component: () => import('./views/Verlauf.vue'), meta: { titel: 'Verlauf' } },
    { path: '/einstellungen', name: 'einstellungen', component: () => import('./views/Einstellungen.vue'), meta: { titel: 'Einstellungen' } },
    { path: '/einrichtung', name: 'einrichtung', component: () => import('./views/Einrichtung.vue'), meta: { titel: 'Einrichtung', ohneNavigation: true } },
    { path: '/:pfad(.*)*', redirect: '/' },
  ],
})

// In the app without a data directory every page leads to the setup screen.
router.beforeEach(async (to) => {
  if (!appStore.geladen) await appLaden()
  if (einrichtungNoetig() && to.name !== 'einrichtung') return { name: 'einrichtung' }
  return true
})

// The browser title ("<page> · <company> · Belegbar") is set in App.vue.
