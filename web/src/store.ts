import { reactive } from 'vue'
import { api, fehlerText, istOffline, type Status } from './api'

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
