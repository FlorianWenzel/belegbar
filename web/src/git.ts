import { ref } from 'vue'
import { useToast } from 'primevue/usetoast'
import { api, fehlerText } from './api'
import { allesLaden } from './store'

const laeuft = ref(false)

/** "Synchronisieren": git fetch + fast-forward / push / rebase on the server, result as toasts. */
export function useSync() {
  const toast = useToast()

  async function synchronisieren() {
    if (laeuft.value) return
    laeuft.value = true
    try {
      const r = await api.sync()
      toast.add({
        severity: r.aktion === 'aktuell' ? 'info' : 'success',
        summary: r.aktion === 'aktuell' ? 'Bereits aktuell' : 'Synchronisiert',
        detail: r.meldung,
        life: 5000,
      })
      const fehler = r.pruefung?.fehler ?? []
      if (fehler.length) {
        toast.add({
          severity: 'warn',
          summary: `Journal hat ${fehler.length} Fehler`,
          detail: fehler.slice(0, 3).map((f) => `${f.datei}:${f.zeile} ${f.meldung}`).join('\n'),
          life: 10000,
        })
      }
    } catch (e) {
      toast.add({ severity: 'error', summary: 'Synchronisieren fehlgeschlagen', detail: fehlerText(e), life: 10000 })
    } finally {
      laeuft.value = false
      allesLaden()
    }
  }

  return { laeuft, synchronisieren }
}
