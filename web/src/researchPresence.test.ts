import assert from 'node:assert/strict'
import test from 'node:test'
import { readResearchPresence } from './researchPresence.ts'

const sample = {
  online: 3, working: 1, waiting: 2, observedAt: '2026-12-13T07:30:42Z',
  familiesObservedAt: '2026-12-13T07:30:03Z', families: [],
}
const signal = new AbortController().signal

test('the home page reads one public snapshot without an account and preserves a real zero', async () => {
  const empty = { ...sample, online: 0, working: 0, waiting: 0 }
  const result = await readResearchPresence(signal, async (path, init) => {
    assert.equal(path, '/api/v1/research/presence')
    assert.equal(init?.signal, signal)
    assert.equal(init?.credentials, 'omit')
    return Response.json(empty)
  })
  assert.deepEqual(result, empty)
  assert.deepEqual(await readResearchPresence(signal, async () => Response.json(sample)), sample)
})

test('family counts reflect their own sample even after sessions leave', async () => {
  const earlier = { ...sample, families: [{ family: 'gpt', sessions: 10 }, { family: 'other', sessions: 5 }] }
  assert.deepEqual(await readResearchPresence(signal, async () => Response.json(earlier)), earlier)
})

test('missing, inconsistent or unredacted statistics cannot become visible counts', async () => {
  for (const status of [404, 503]) {
    await assert.rejects(readResearchPresence(signal, async () => Response.json(sample, { status })))
  }
  for (const patch of [
    { online: 2 }, { working: -1, waiting: 4 }, { working: 1.5, waiting: 1.5 },
    { observedAt: 'yesterday' }, { familiesObservedAt: null }, { session: 'private' },
    { families: [{ family: 'gpt', sessions: 3 }] },
    { families: [{ family: 'gemini', sessions: 7 }] },
    { families: [{ family: 'private-model', sessions: 10 }] },
    { families: [{ family: 'claude', sessions: 5, model: 'private' }] },
    { families: [{ family: 'gpt', sessions: 5 }, { family: 'gpt', sessions: 5 }] },
  ]) {
    await assert.rejects(readResearchPresence(signal, async () => Response.json({ ...sample, ...patch })))
  }
})
