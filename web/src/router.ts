import { appLaden, appStore, einrichtungNoetig } from './store'
import type { Texte } from './sprache/de.ts'
import { createRouter, createWebHistory } from 'vue-router'

declare module 'vue-router' {
  interface RouteMeta {
    /** Schlüssel in `t.nav` */
    titel?: keyof Texte['nav']
    ohneNavigation?: boolean
  }
}

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    { path: '/', name: 'uebersicht', component: () => import('./views/Uebersicht.vue'), meta: { titel: 'uebersicht' } },
    { path: '/journal', name: 'journal', component: () => import('./views/Journal.vue'), meta: { titel: 'journal' } },
    { path: '/belege', name: 'belege', component: () => import('./views/Belege.vue'), meta: { titel: 'belege' } },
    { path: '/import', name: 'import', component: () => import('./views/Import.vue'), meta: { titel: 'import' } },
    { path: '/ustva', name: 'ustva', component: () => import('./views/UStVA.vue'), meta: { titel: 'ustva' } },
    { path: '/verlauf', name: 'verlauf', component: () => import('./views/Verlauf.vue'), meta: { titel: 'verlauf' } },
    { path: '/einstellungen', name: 'einstellungen', component: () => import('./views/Einstellungen.vue'), meta: { titel: 'einstellungen' } },
    { path: '/einrichtung', name: 'einrichtung', component: () => import('./views/Einrichtung.vue'), meta: { titel: 'einrichtung', ohneNavigation: true } },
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
