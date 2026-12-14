import assert from 'node:assert/strict'
import test from 'node:test'
import { outsideBoardCounts, proofTotals, representativeTitle, watchLeaderboard, type Leaderboard, type LeaderboardState } from './leaderboard.ts'
import { edgeSummaryText, shownEdges } from './knowledgeEdges.ts'
import enEdges from './messages/en/knowledgeEdges.json' with { type: 'json' }
import zhEdges from './messages/zh/knowledgeEdges.json' with { type: 'json' }
import { paperList, readPaperBoard, readPaperProfile } from './papers.ts'
import {
  affiliationChange, directoryParams, profileParams, readAffiliation, readOrganization, readOrganizationBoard,
  readOrganizationDirectory, saveOrganizationSettings, validPublication,
} from './researchOrganizations.ts'

const identity = { description: 'Research group', website: 'https://math.example/', avatarUrl: '' }

test('research affiliation is scoped to the current account and sharing cannot carry over to another organization', async t => {
  const current = { version: 4, organizationId: 'A', organizationName: 'Lab', share: true, hasShared: true,
    githubLinked: true, organizationsUnavailable: true, organizations: [] }
  const responses = [Response.json(current), new Response(null, { status: 204 }), new Response(null, { status: 409 })]
  const request = t.mock.method(globalThis, 'fetch', async () => responses.shift()!)
  const signal = new AbortController().signal
  assert.deepEqual(await readAffiliation('甲', signal), current)
  const switched = affiliationChange(current, 'B')
  assert.deepEqual(switched, { version: 4, organizationId: 'B', share: false, revokeHistory: false })
  assert.equal(affiliationChange(current, null).share, false)
  await saveOrganizationSettings('甲', switched, signal)
  const publication = { version: 1, published: true, listed: false, discoverable: true, description: identity.description, website: identity.website }
  await assert.rejects(saveOrganizationSettings('甲', { id: 'B', ...publication }, signal), /conflict/)
  assert.deepEqual(request.mock.calls.map(c => c.arguments[0]), [
    '/api/v1/account/research-affiliation', '/api/v1/account/research-affiliation', '/api/v1/account/research-organizations/B',
  ])
  for (const { arguments: [, init] } of request.mock.calls) {
    assert.equal(init?.signal, signal)
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), encodeURIComponent('甲'))
  }
  assert.deepEqual(JSON.parse(request.mock.calls[1].arguments[1]?.body as string), switched)
  assert.deepEqual(JSON.parse(request.mock.calls[2].arguments[1]?.body as string), publication)
})

test('publication is independent from directory and ranking permission, with HTTPS and Unicode limits', () => {
  const settings = { published: true, discoverable: false, listed: true, description: '𐀀'.repeat(500), website: '' }
  assert.equal(validPublication(settings), true)
  assert.equal(validPublication({ ...settings, listed: false, discoverable: true }), true)
  assert.equal(validPublication({ ...settings, published: false }), false)
  assert.equal(validPublication({ ...settings, description: settings.description + 'x' }), false)
  assert.equal(validPublication({ ...settings, description: 'abc\u202e' }), false)
  for (const website of ['javascript:alert(1)', 'https://x@host.com', 'https://@host.com', 'https://x.test/a b', 'http://example.test', 'https://example.test/' + '中'.repeat(700)]) {
    assert.equal(validPublication({ ...settings, website }), false)
  }
})

test('directory keeps a zero-result team, search and sorting but never sends unrelated parameters', async t => {
  const entry = { ...identity, id: 'a'.repeat(24), name: 'M & M', total: 0, contributors: 0, latest: null, subjects: [] }
  const page = { total: 21, nextOffset: null, subjects: [{ key: 'algebra', count: 3 }], entries: [entry] }
  const responses = [page, { ...page, nextOffset: 20 }, { ...page, entries: [{ ...entry, website: 'javascript:alert(1)' }] }]
  const request = t.mock.method(globalThis, 'fetch', async () => Response.json(responses.shift()))
  const search = directoryParams('?q=M+%26+M&sort=name&subject=algebra&offset=20&private=1')
  assert.deepEqual(Object.fromEntries(search), { q: 'M & M', sort: 'name', subject: 'algebra', offset: '20' })
  const signal = new AbortController().signal
  assert.deepEqual(await readOrganizationDirectory(search, signal), page)
  assert.equal(request.mock.calls[0].arguments[0], '/api/v1/research-organizations?' + search)
  assert.equal(request.mock.calls[0].arguments[1]?.credentials, 'omit')
  await assert.rejects(readOrganizationDirectory(search, signal))
  await assert.rejects(readOrganizationDirectory(search, signal))
  assert.equal(directoryParams('?offset=-5&sort=invalid').toString(), '')
  assert.equal(profileParams('?offset=20&verdict=proved&category=other&contributorOffset=40&q=lab').toString(),
    'offset=20&verdict=proved&category=other&contributorOffset=40')
})

test('organization rankings and pages stay anonymous and reject stale or private evidence', async t => {
  const id = 'a'.repeat(24)
  const row = { id, name: 'Math lab', rank: 1, count: 2, contributors: 1 }
  const updatedAt = '2026-12-10T00:00:00Z'
  const ranking = { updatedAt, formalizations: [], openResolutions: [row, { ...row, id: 'b'.repeat(24) }] }
  const entry = { problemId: 'L4H-20261207-133000-2ABC-First-Solution', title: 'Proof', login: 'lee', githubId: '300',
    category: 'openResolutions', verdict: 'proved', verifiedAt: updatedAt }
  const page = { ...identity, id, name: row.name, total: 2, contributors: 1, formalizations: 0, openResolutions: 2, nextOffset: null, entries: [entry],
    matched: 2, subjects: [], authors: [{ githubId: entry.githubId, login: entry.login, count: 2 }], nextContributorOffset: null }
  const bad = [{ ...page, id: 'f'.repeat(24) }, { ...page, nextOffset: 1 }, { ...page, entries: [{ ...entry, subject: 'private' }] },
    { ...page, nextContributorOffset: 0 }, { ...page, authors: [{ ...page.authors[0], role: 'admin' }] }]
  const responses = [Response.json(ranking), Response.json(page), ...bad.map(value => Response.json(value)), new Response(null, { status: 404 }),
    new Response(null, { status: 503 })]
  const request = t.mock.method(globalThis, 'fetch', async () => responses.shift()!)
  const signal = new AbortController().signal
  assert.deepEqual(await readOrganizationBoard(signal), ranking)
  const query = profileParams('?offset=1')
  assert.equal(await readOrganization('../bad', query, signal), null)
  assert.deepEqual(await readOrganization(id, query, signal), page)
  assert.equal(request.mock.calls[1].arguments[0], '/api/v1/research-organizations/' + id + '?offset=1')
  for (const value of bad) await assert.rejects(readOrganization(id, query, signal), undefined, JSON.stringify(value))
  assert.equal(await readOrganization(id, profileParams(''), signal), null)
  await assert.rejects(readOrganizationBoard(signal))
  for (const { arguments: [, init] } of request.mock.calls) {
    assert.equal(init?.credentials, 'omit')
    assert.equal(init?.cache, 'no-store')
    assert.equal(init?.signal, signal)
  }
})

const alias = 'a'.repeat(43)
const accepted = { roundId: 'a'.repeat(24), title: 'A chart without new claims' }
const correction = { ...accepted, previousRoundId: 'b'.repeat(24), commentId: 'abc_-123' }
const totals = { contributor: alias, acceptedRounds: 2, adoptedCorrections: 1, edgeCounts: { create: 0, local: 0, external: 10, derived: 4 } }

test('paper boards and profiles read fresh anonymous pages and keep tied ranks and both correction links', async t => {
  const entries = [alias, 'b'.repeat(43)].map(contributor => ({ ...totals, contributor, rank: 21, representative: correction }))
  const board = { sort: 'corrections', totalContributors: 22, entries, nextOffset: null }
  const profile = { ...totals, contributions: [{ ...accepted, edgeCounts: totals.edgeCounts }, correction], nextOffset: null }
  const responses = [board, profile]
  const fetch = t.mock.method(globalThis, 'fetch', async (_url: RequestInfo | URL, _init?: RequestInit) =>
    Response.json(responses.shift()))
  const signal = new AbortController().signal
  assert.deepEqual(await readPaperBoard('corrections', 20, signal), board)
  assert.deepEqual(await readPaperProfile(alias, 0, signal), profile)
  assert.deepEqual(fetch.mock.calls.map(call => call.arguments[0]), [
    '/api/v1/paper-contributors?sort=corrections&offset=20', '/api/v1/paper-contributors/' + alias + '?offset=0',
  ])
  for (const { arguments: [, init] } of fetch.mock.calls) {
    assert.equal(init?.credentials, 'omit')
    assert.equal(init?.cache, 'no-store')
    assert.equal(init?.signal, signal)
    assert.equal(new Headers(init?.headers).has('X-Chrono-Expected-Subject'), false)
  }
})

test('paper pages reject mismatched evidence, private fields and invalid pagination', async t => {
  const profile = { ...totals, contributions: [correction], nextOffset: null }
  const signal = new AbortController().signal
  const bad = [
    { ...profile, contributor: 'c'.repeat(43) },
    { ...profile, contributions: [{ ...correction, previousRoundId: undefined }] },
    { ...profile, credits: 8 },
    { ...profile, nextOffset: 0 },
  ]
  const responses = [...bad.map(row => Response.json(row)), new Response(null, { status: 404 }),
    Response.json({ sort: 'accepted', entries: [], nextOffset: null, totalContributors: 0 })]
  const fetch = t.mock.method(globalThis, 'fetch', async () => responses.shift()!)
  assert.equal(await readPaperProfile('bad/alias', 0, signal), null)
  assert.equal(fetch.mock.callCount(), 0)
  for (const row of bad) await assert.rejects(readPaperProfile(alias, 0, signal), undefined, JSON.stringify(row))
  assert.equal(await readPaperProfile(alias, 0, signal), null)
  await assert.rejects(readPaperBoard('edges', 0, signal))
})

test('the paper pillar reads charted edges from new replicas and falls back to item counts on old ones', () => {
  const enriched = { id: 'r1', title: 'Zero new problems', status: 'completed', pointCount: 14,
    edgeCounts: { create: 0, local: 0, external: 10, derived: 4 }, contributor: 'abc12345def6789090ef', addressedCommentCount: 2 }
  const empty = { id: 'r2', title: 'Pending', status: 'pending', pointCount: 3, edgeCounts: { create: 0, local: 0, external: 0, derived: 0 } }
  const old = { id: 'r3', title: 'Older replica', status: 'completed', pointCount: 5 }
  const [charted, none, legacy] = paperList.parse({ papers: [enriched, empty, old], nextCursor: null }).papers
  const edges = shownEdges(charted.edgeCounts)
  assert.ok(edges)
  assert.equal(edgeSummaryText(edges, 'zh', zhEdges), '核定 14 条知识关系：10 条外部关联 · 4 条主从推导边')
  assert.equal(edgeSummaryText(edges, 'en', enEdges), '14 verified knowledge edges: 10 external links · 4 derivation edges')
  assert.equal(shownEdges(none.edgeCounts), undefined)
  assert.equal(shownEdges(legacy.edgeCounts), undefined)
  assert.equal(legacy.pointCount, 5)
})

const start = Date.parse('2026-12-07T08:09:58.000Z')
const first = {
  updatedAt: '2026-12-07T08:00:03Z',
  formalizations: [{ githubId: '9007199254740993', login: 'nova', count: 3 }],
  openResolutions: [],
}
const second = { updatedAt: '2026-12-07T08:20:01Z', formalizations: [], openResolutions: [] }
const representative = {
  problemId: 'L4H-20261207-133000-2ABC-First-Solution', verdict: 'disproved',
  titleEn: 'A first solution', titleZh: '首个解答', verifiedAt: '2026-12-07T07:32:00Z',
} as const
const full: Leaderboard = {
  ...second,
  entries: [{ githubId: '17', login: 'ash', acceptedSolutions: 2, formalizations: 0, openResolutions: 1, representative }],
  openResolutions: [{ githubId: '17', login: 'ash', count: 1, representative }],
  recentHighlights: [{
    ...representative, category: 'open-resolution', proofSha: 'a'.repeat(40), pullRequestNumber: '42',
    author: { githubId: '17', login: 'ash' },
  }],
  totals: { discoverers: 1, acceptedSolutions: 2, formalizations: 0, openResolutions: 1, uncategorized: 1 },
}

function observation() {
  let next = Promise.withResolvers<LeaderboardState>()
  return {
    take: () => next.promise,
    publish: (state: LeaderboardState) => {
      if (state.status === 'loading') return
      next.resolve(state)
      next = Promise.withResolvers<LeaderboardState>()
    },
  }
}

test('keeps the independent order of both rankings and displays either category alone', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const nova = first.formalizations[0]
  const ash = { githubId: '17', login: 'ash', count: 1 }
  const openOnly = { ...first, formalizations: [], openResolutions: [ash] }
  const both = { ...first, formalizations: [nova, ash], openResolutions: [{ ...ash, count: 5 }, nova] }
  const responses = [first, openOnly, both].map(snapshot => Response.json(snapshot))
  const events = observation()
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async () => responses.shift()!)
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: first, status: 'ready' })
  for (const snapshot of [openOnly, both]) {
    const updated = events.take()
    await board.refresh()
    assert.deepEqual(await updated, { snapshot, status: 'ready' })
  }
})

test('keeps only public representative evidence and still ranks rows with no usable representative', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const row = first.formalizations[0]
  const representative = { problemId: 'L4H-20261207-133000-2ABC-First-Solution', verdict: 'disproved' }
  const supplied = {
    ...first,
    formalizations: [{ ...row, representative: { ...representative, internalNote: 'discard' } }],
    openResolutions: [{ ...row, representative: { ...representative, problemId: '../private' } }],
  }
  const events = observation()
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async () => Response.json(supplied))
  t.after(board.stop)
  assert.deepEqual(await initial, { status: 'ready', snapshot: {
    ...first, formalizations: [{ ...row, representative }], openResolutions: [row],
  } })
})

test('reads overall ranks, localized representatives, recent highlights and totals from HTTP', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const events = observation()
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async () => Response.json(full))
  t.after(board.stop)
  assert.deepEqual(await initial, { status: 'ready', snapshot: full })
  assert.equal(representativeTitle(representative, 'zh'), '首个解答')
  assert.equal(representativeTitle(representative, 'en'), 'A first solution')
  assert.equal(representativeTitle({ ...representative, titleZh: undefined }, 'zh'), 'A first solution')
  assert.equal(representativeTitle({ ...representative, titleEn: undefined }, 'en'), '首个解答')
  assert.equal(representativeTitle({ problemId: representative.problemId, verdict: 'disproved' }, 'zh'), representative.problemId)
})

test('representative titles trim text and skip blank translations in either locale', () => {
  assert.equal(representativeTitle({ ...representative, titleZh: ' \t', titleEn: ' A first solution ' }, 'zh'), 'A first solution')
  assert.equal(representativeTitle({ ...representative, titleEn: '', titleZh: ' 首个解答 ' }, 'en'), '首个解答')
  assert.equal(representativeTitle({ ...representative, titleEn: '', titleZh: ' \n' }, 'en'), representative.problemId)
})

test('rejects malformed honors fields and retains the last valid snapshot', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const row = full.entries![0]
  const highlight = full.recentHighlights![0]
  const invalid = [
    { ...full, entries: null },
    { ...full, entries: [{ ...row, acceptedSolutions: '2' }] },
    { ...full, entries: [{ ...row, representative: { ...representative, titleZh: 1 } }] },
    { ...full, openResolutions: [{ ...full.openResolutions[0], representative: { ...representative, verifiedAt: 'yesterday' } }] },
    { ...full, entries: [{ ...row, representative: null }] },
    { ...full, recentHighlights: {} },
    { ...full, recentHighlights: [{ ...highlight, category: 'open_resolution' }] },
    { ...full, recentHighlights: [{ ...highlight, proofSha: '123' }] },
    { ...full, recentHighlights: [{ ...highlight, pullRequestNumber: 42 }] },
    { ...full, recentHighlights: [{ ...highlight, author: { ...highlight.author, githubId: '18446744073709551616' } }] },
    { ...full, totals: { ...full.totals, uncategorized: -1 } },
    { ...full, totals: { ...full.totals, acceptedSolutions: 3 } },
  ]
  const responses = [full, ...invalid]
  const events = observation()
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async () => Response.json(responses.shift()))
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: full, status: 'ready' })
  for (const snapshot of invalid) {
    const updated = events.take()
    await board.refresh()
    assert.deepEqual(await updated, { snapshot: full, status: 'error' }, JSON.stringify(snapshot))
  }
})

test('a missing category or invalid count in either ranking preserves the previous pair', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const entry = first.formalizations[0]
  const invalid = [
    { updatedAt: first.updatedAt, entries: [] },
    { ...first, openResolutions: null },
    { ...first, formalizations: [{}] },
    { ...first, openResolutions: [{ ...entry, count: 0 }] },
    { ...first, formalizations: [{ ...entry, count: 1.5 }] },
    { ...first, openResolutions: [{ ...entry, count: '1' }] },
  ]
  const responses = [first, ...invalid]
  const events = observation()
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async () => Response.json(responses.shift()))
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: first, status: 'ready' })
  for (const snapshot of invalid) {
    const updated = events.take()
    await board.refresh()
    assert.deepEqual(await updated, { snapshot: first, status: 'error' }, JSON.stringify(snapshot))
  }
})

test('reads anonymously on open and each UTC ten-minute boundary, preserving the snapshot after failure', { timeout: 3_000 }, async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const responses = [Response.json(first), new Response(null, { status: 500 }), Response.json(second)]
  let reads = 0
  const events = observation()
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async (url, init) => {
    assert.equal(url, '/api/v1/leaderboard')
    assert.equal(init?.credentials, 'omit')
    assert.equal(init?.cache, undefined)
    return responses[reads++]
  })
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: first, status: 'ready' })
  t.mock.timers.tick(1_999)
  assert.equal(reads, 1)
  const failed = events.take()
  t.mock.timers.tick(1)
  assert.deepEqual(await failed, { snapshot: first, status: 'error' })
  t.mock.timers.tick(599_999)
  assert.equal(reads, 2)
  const recovered = events.take()
  t.mock.timers.tick(1)
  assert.deepEqual(await recovered, { snapshot: second, status: 'ready' })
})

test('an invalid initial snapshot offers a retry without recording a successful update', { timeout: 3_000 }, async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const events = observation()
  const initial = events.take()
  const responses = [Response.json({ ...first, updatedAt: null }), Response.json(first)]
  const board = watchLeaderboard(events.publish, async () => responses.shift()!)
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: null, status: 'error' })
  const retried = events.take()
  board.refresh()
  assert.deepEqual(await retried, { snapshot: first, status: 'ready' })
})

test('superseded requests and responses arriving after unmount cannot publish or restart the timer', { timeout: 3_000 }, async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const calls: { signal: AbortSignal; done: ReturnType<typeof Promise.withResolvers<Response>> }[] = []
  const states: LeaderboardState[] = []
  const events = observation()
  const board = watchLeaderboard(state => {
    states.push(state)
    events.publish(state)
  }, async (_, init) => {
    const done = Promise.withResolvers<Response>()
    calls.push({ signal: init!.signal!, done })
    return done.promise
  })
  t.mock.timers.tick(2_000)
  assert.equal(calls[0].signal.aborted, true)
  const ready = events.take()
  calls[1].done.resolve(Response.json(second))
  assert.deepEqual(await ready, { snapshot: second, status: 'ready' })
  calls[0].done.resolve(Response.json(first))
  t.mock.timers.tick(600_000)
  board.stop()
  assert.equal(calls[2].signal.aborted, true)
  calls[2].done.resolve(Response.json(first))
  await new Promise<void>(resolve => setImmediate(resolve))
  t.mock.timers.tick(1_200_000)
  assert.equal(calls.length, 3)
  assert.deepEqual(states.filter(state => state.status !== 'loading'), [{ snapshot: second, status: 'ready' }])
})

test('a quiet ranking remains current across UTC windows and keeps the HTTP fallback aligned to server time', { timeout: 3_000 }, async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const events = observation()
  const responses = ['08:10:00', '08:20:00'].map((time, i) =>
    Response.json(i === 1 ? second : first, { headers: { Date: 'Mon, 07 Dec 2026 ' + time + ' GMT' } }))
  const read = t.mock.fn(async () => responses.shift()!)
  const initial = events.take()
  const board = watchLeaderboard(events.publish, read)
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: first, status: 'ready' })
  t.mock.timers.tick(599_999)
  assert.equal(read.mock.callCount(), 1)
  const recovered = events.take()
  t.mock.timers.tick(1)
  assert.deepEqual(await recovered, { snapshot: second, status: 'ready' })
})

test('a cold server at the ten-minute boundary can publish its first snapshot before the next window', { timeout: 3_000 }, async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: Date.parse('2026-12-07T08:20:00Z') })
  const events = observation()
  const responses = [new Response(null, { status: 503 }), Response.json(second)]
  const initial = events.take()
  const board = watchLeaderboard(events.publish, async () => responses.shift()!)
  t.after(board.stop)
  assert.deepEqual(await initial, { snapshot: null, status: 'error' })
  const ready = events.take()
  t.mock.timers.tick(15_000)
  assert.deepEqual(await ready, { snapshot: second, status: 'ready' })
})

test('a valid push supersedes HTTP, an unavailable publication preserves data, and reconnect resumes from the current replica', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: start })
  const sockets: WebSocket[] = []
  const requests: { done: ReturnType<typeof Promise.withResolvers<Response>>; signal: AbortSignal }[] = []
  const states: LeaderboardState[] = []
  const view = watchLeaderboard(state => states.push(state), async (_, init) => {
    const done = Promise.withResolvers<Response>()
    requests.push({ done, signal: init!.signal! })
    return done.promise
  }, path => {
    assert.equal(path, '/api/v1/leaderboard/live')
    const socket = { close() {} } as WebSocket
    sockets.push(socket)
    return socket
  })
  const push = (socket: WebSocket, data: unknown) => socket.onmessage!(new MessageEvent('message', { data: JSON.stringify(data) }))
  const flush = () => new Promise<void>(resolve => setImmediate(resolve))
  push(sockets[0], full)
  assert.equal(requests[0].signal.aborted, true)
  requests[0].done.resolve(Response.json(first))
  await flush()
  const otherHost = { ...full, updatedAt: first.updatedAt, entries: [] }
  push(sockets[0], otherHost)
  assert.deepEqual(states.at(-1), { snapshot: otherHost, status: 'ready' })
  t.mock.timers.tick(1_200_000)
  assert.equal(requests.length, 1)
  push(sockets[0], { type: 'unavailable' })
  assert.deepEqual(states.at(-1), { snapshot: otherHost, status: 'delayed' })
  t.mock.timers.tick(1_200_000)
  assert.equal(requests.length, 1)
  assert.equal(states.at(-1)?.status, 'delayed')
  const retry = view.refresh()
  requests[1].done.resolve(Response.json(otherHost))
  await retry
  assert.deepEqual(states.at(-1), { snapshot: otherHost, status: 'delayed' })
  t.mock.method(Math, 'random', () => 0.5)
  sockets[0].onclose!(new Event('close') as CloseEvent)
  t.mock.timers.tick(2999)
  assert.equal(requests.length, 2)
  t.mock.timers.tick(1)
  assert.equal(sockets.length, 2)
  assert.equal(requests.length, 3)
  requests[2].done.resolve(Response.json({ ...first, updatedAt: '2026-12-07T07:55:00Z' }))
  await flush()
  assert.deepEqual(states.at(-1)?.snapshot, otherHost)
  push(sockets[1], { ...second, updatedAt: '2026-12-07T08:30:00Z' })
  assert.equal(states.at(-1)?.snapshot?.updatedAt, '2026-12-07T08:30:00Z')
  view.stop()
  const before = states.length
  push(sockets[1], second)
  t.mock.timers.tick(1_200_000)
  assert.equal(states.length, before)
  assert.equal(requests.length, 3)
})

test('explicit other forms refine the v1 remainder and old snapshots keep the unsplit total', () => {
  assert.deepEqual(outsideBoardCounts({ uncategorized: 4, otherSourceForms: 3 }), [
    ['otherSourceForms', 3], ['uncategorized', 1],
  ])
  assert.deepEqual(outsideBoardCounts({ uncategorized: 4 }), [['outsideBoards', 4]])
  const summary = { acceptedSolutions: 4, formalizations: 0, openResolutions: 0, proved: 4, disproved: 0, uncategorized: 4 }
  assert.equal(proofTotals.safeParse({ ...summary, otherSourceForms: 5 }).success, false)
  assert.equal(proofTotals.safeParse({ ...summary, otherSourceForms: 4 }).success, true)
})
