import assert from 'node:assert/strict'
import { once } from 'node:events'
import test from 'node:test'

test('the proxied hot list delivers a snapshot', { timeout: 8000 }, async () => {
  const socket = new WebSocket('ws://127.0.0.1:5173/api/v1/problems/hot/live?locale=zh')
  try {
    const [frame] = await once(socket, 'message', { signal: AbortSignal.timeout(5000) })
    assert.ok(Array.isArray(JSON.parse(frame.data).problems))
  } finally {
    socket.close()
  }
})
