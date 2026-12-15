import { reactive } from 'vue'
import { api, fehlerText, istOffline, type GitStatus, type Status } from './api'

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
