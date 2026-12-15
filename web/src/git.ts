import { ref } from 'vue'
import { useToast } from 'primevue/usetoast'
import { api, fehlerText } from './api'
import { t } from './sprache/index.ts'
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
        summary: r.aktion === 'aktuell' ? t.value.git.aktuell : t.value.git.synchronisiert,
        detail: r.meldung,
        life: 5000,
      })
      const fehler = r.pruefung?.fehler ?? []
      if (fehler.length) {
        toast.add({
          severity: 'warn',
          summary: t.value.git.journalFehler(fehler.length),
          detail: fehler.slice(0, 3).map((f) => `${f.datei}:${f.zeile} ${f.meldung}`).join('\n'),
          life: 10000,
        })
      }
    } catch (e) {
      toast.add({ severity: 'error', summary: t.value.git.syncFehlgeschlagen, detail: fehlerText(e), life: 10000 })
    } finally {
      laeuft.value = false
      allesLaden()
    }
  }

  return { laeuft, synchronisieren }
}
