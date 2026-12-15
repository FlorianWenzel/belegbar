import { reactive } from 'vue'
import { api, appApi, fehlerText, istOffline, type AppZustand, type GitStatus, type Status } from './api'
import { sprache, spracheMerken, type Sprache } from './sprache/index.ts'

/** App-wide status (shared by navigation badges, Übersicht and Import). */
export const statusStore = reactive({
  status: null as Status | null,
  laedt: false,
  fehler: null as string | null,
  offline: false,
})

let laufend: Promise<void> | null = null

export function statusLaden(): Promise<void> {
  if (laufend) return laufend
  statusStore.laedt = true
  laufend = api
    .status()
    .then((s) => {
      statusStore.status = s
      statusStore.fehler = null
      statusStore.offline = false
    })
    .catch((e) => {
      statusStore.fehler = fehlerText(e)
      statusStore.offline = istOffline(e)
    })
    .finally(() => {
      statusStore.laedt = false
      laufend = null
    })
  return laufend
}

/** git state of the data directory (sidebar indicator, Verlauf). */
export const gitStore = reactive({
  status: null as GitStatus | null,
  fehler: null as string | null,
})

let gitLaufend: Promise<void> | null = null

export function gitLaden(): Promise<void> {
  if (gitLaufend) return gitLaufend
  gitLaufend = api
    .git()
    .then((s) => {
      gitStore.status = s
      gitStore.fehler = null
    })
    .catch((e) => {
      gitStore.fehler = fehlerText(e)
    })
    .finally(() => {
      gitLaufend = null
    })
  return gitLaufend
}

/** Reload journal status and git status after a write. */
export function allesLaden(): Promise<unknown> {
  return Promise.all([statusLaden(), gitLaden()])
}

/** Desktop/Android app state; `app` stays null in the browser (`belegbar serve`). */
export const appStore = reactive({
  app: null as AppZustand | null,
  geladen: false,
})

export async function appLaden(): Promise<AppZustand | null> {
  try {
    // at the start only the app knows the language of this device
    appStore.app = await appApi.zustand(appStore.geladen)
  } catch {
    appStore.app = null
  }
  if (appStore.app && !appStore.geladen) sprache.value = appStore.app.sprache
  appStore.geladen = true
  return appStore.app
}

/** Switch the language of this device: at once, and messages of the server on screen are fetched again. */
export async function spracheSetzen(s: Sprache): Promise<void> {
  sprache.value = s
  try {
    if (appStore.app) appStore.app = await appApi.sprache(s)
    else spracheMerken(s)
  } finally {
    if (!gesperrt() && !einrichtungNoetig()) {
      // a request that is already running answers in the old language
      await Promise.all([laufend, gitLaufend])
      allesLaden()
    }
  }
}

/** true while a system screen of the app (scanner, picker, unlock prompt) covers it – not "in the background" */
export const nativ = reactive({ aktiv: false })

export async function mitNativ<T>(f: () => Promise<T>): Promise<T> {
  nativ.aktiv = true
  try {
    return await f()
  } finally {
    nativ.aktiv = false
  }
}

export const gesperrt = (): boolean => !!appStore.app?.gesperrt

/** Inside the app without a data directory: only the setup screen makes sense. */
export function einrichtungNoetig(): boolean {
  return !!appStore.app && !appStore.app.eingerichtet
}
