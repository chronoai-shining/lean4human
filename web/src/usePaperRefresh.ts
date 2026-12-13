import { useEffect, useReducer } from 'react'

type Reader = (signal: AbortSignal) => Promise<void>

// Readers publish their own result or error. Rejected reads back off until the next success.
export function watchPaperRefresh(read: Reader, intervalMs: number,
  doc: Pick<Document, 'visibilityState'> & EventTarget, win: EventTarget) {
  let controller: AbortController | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let delay = intervalMs

  function pause() {
    clearTimeout(timer)
    controller?.abort()
  }
  async function update() {
    pause()
    if (doc.visibilityState !== 'visible') return
    const request = new AbortController()
    controller = request
    try {
      await read(request.signal)
      if (!request.signal.aborted) delay = intervalMs
    } catch {
      if (!request.signal.aborted) delay = Math.min(delay * 2, 120_000)
    }
    if (!request.signal.aborted && delay) timer = setTimeout(update, delay)
  }
  doc.addEventListener('visibilitychange', update)
  win.addEventListener('online', update)
  void update()
  return () => {
    pause()
    doc.removeEventListener('visibilitychange', update)
    win.removeEventListener('online', update)
  }
}

export function usePaperRefresh(read: Reader, enabled = true, intervalMs = 30_000) {
  const [attempt, refresh] = useReducer(n => n + 1, 0)
  useEffect(() => {
    if (enabled) return watchPaperRefresh(read, intervalMs, document, window)
  }, [read, enabled, intervalMs, attempt])
  return refresh
}
