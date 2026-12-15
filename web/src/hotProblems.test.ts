import assert from 'node:assert/strict'
import test from 'node:test'
import { CatalogError, readCatalogOverview, readVerifiedExample, type ProofInscription } from './problems.ts'
import { ProblemVoteError, readHotProblems, readProblemVote, voteForProblem, watchHotProblems } from './hotProblems.ts'

const problemId = 'L4H-20261202-120102-ABCD-TwoIsEven'
const row = { problemId, title: 'Two is even', tags: [{ category: 'subject', key: 'Arithmetic', en: 'Arithmetic', zh: '算术' }], voteCount: 3, voted: false }
const subject = 'Ada/甲'

test('the public feed works without a session cookie and preserves its ranking', async () => {
  const signal = new AbortController().signal
  const problems = [row, { ...row, problemId: 'L4H-20261202-120103-FEDC-ThreeIsOdd', voteCount: 2 }]
  assert.deepEqual(await readHotProblems('zh', null, signal, async (url, init) => {
    assert.equal(url, '/api/v1/problems/hot?locale=zh')
    assert.equal(init?.signal, signal)
    assert.equal(init?.credentials, 'omit')
    assert.equal(init?.cache, 'no-store')
    assert.equal(new Headers(init?.headers).has('X-Chrono-Expected-Subject'), false)
    return Response.json({ problems })
  }), { problems, requiresSignIn: false })
})

test('a signed-in feed is bound to the current account and exposes the recorded vote', async () => {
  const voted = { ...row, voted: true }
  assert.deepEqual(await readHotProblems('en', subject, new AbortController().signal, async (url, init) => {
    assert.equal(url, '/api/v1/problems/hot?locale=en')
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'Ada%2F%E7%94%B2')
    return Response.json({ problems: [voted] })
  }), { problems: [voted], requiresSignIn: false })
})

test('an expired or changed browser account can still read public votes', async () => {
  const signal = new AbortController().signal
  for (const status of [401, 409]) {
    const credentials: Array<RequestCredentials | undefined> = []
    const result = await readHotProblems('zh', subject, signal, async (url, init) => {
      assert.equal(url, '/api/v1/problems/hot?locale=zh')
      credentials.push(init?.credentials)
      if (init?.credentials === 'same-origin') return new Response(null, { status })
      return Response.json({ problems: [row] })
    })
    assert.deepEqual(credentials, ['same-origin', 'omit'])
    assert.deepEqual(result, { problems: [row], requiresSignIn: true })
  }
})

test('the feed rejects invalid identifiers or inconsistent vote counts before rendering', async () => {
  const signal = new AbortController().signal
  for (const change of [{ problemId: '1' }, { voteCount: -1 }, { voteCount: 2.5 }, { voted: true, voteCount: 0 }]) {
    await assert.rejects(readHotProblems('zh', null, signal, async () => Response.json({ problems: [{ ...row, ...change }] })),
      /Unexpected hot problems response/)
  }
})

test('the detail reads one problem with either a public or account-bound request', async () => {
  const signal = new AbortController().signal
  for (const voter of [null, subject]) {
    const expected = { voteCount: 7, voted: voter !== null }
    const result = await readProblemVote(problemId, voter, signal, async (url, init) => {
      assert.equal(url, '/api/v1/problems/' + problemId + '/vote')
      assert.equal(init?.credentials, voter ? 'same-origin' : 'omit')
      assert.equal(init?.cache, 'no-store')
      assert.equal(init?.signal, signal)
      assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), voter && encodeURIComponent(voter))
      return Response.json(expected)
    })
    assert.deepEqual(result, expected)
  }
})

test('detail rejects inconsistent votes and preserves the reason a read failed', async () => {
  const signal = new AbortController().signal
  for (const data of [{ voted: true, voteCount: 0 }, { voted: false, voteCount: -1 }, { voteCount: 2 }, null]) {
    await assert.rejects(readProblemVote(problemId, null, signal, async () => Response.json(data)), /Unexpected vote/)
  }
  for (const [status, error] of [[401, 'login_required'], [409, 'problem_resolved'], [409, 'account_changed'], [404, 'missing']] as const) {
    await assert.rejects(readProblemVote(problemId, subject, signal, async () => Response.json({ error }, { status })),
      (cause: unknown) => cause instanceof ProblemVoteError && cause.status === status && cause.code === error)
  }
})

test('voting and retrying send the same authenticated PUT without an identity in the body', async () => {
  const signal = new AbortController().signal
  const request: typeof fetch = async (url, init) => {
    assert.equal(url, '/api/v1/problems/' + problemId + '/vote')
    assert.equal(init?.method, 'PUT')
    assert.equal(init?.signal, signal)
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(init?.body, undefined)
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'Ada%2F%E7%94%B2')
    return new Response(null, { status: 204 })
  }
  await voteForProblem(problemId, subject, signal, request)
  await voteForProblem(problemId, subject, signal, request)
})

test('a missing ballot receipt is reconciled once using the same voter and problem', async () => {
  for (const status of [0, 502, 503, 504]) {
    const signal = new AbortController().signal
    const methods: string[] = []
    const snapshot = await voteForProblem(problemId, subject, signal, async (url, init) => {
      assert.equal(url, '/api/v1/problems/' + problemId + '/vote')
      assert.equal(init?.signal, signal)
      assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), encodeURIComponent(subject))
      methods.push(init?.method ?? 'GET')
      if (methods.length === 1) {
        if (!status) throw new TypeError('connection closed')
        return new Response(null, { status })
      }
      return Response.json({ voted: true, voteCount: 9 })
    })
    assert.deepEqual(methods, ['PUT', 'GET'])
    assert.deepEqual(snapshot, { voted: true, voteCount: 9 })
  }
})

test('a lost receipt cannot confirm a different voter, a missing ballot or an aborted operation', async () => {
  for (const mode of ['changed', 'absent', 'abort', 'unavailable', 'limited']) {
    const controller = new AbortController()
    let requests = 0
    await assert.rejects(voteForProblem(problemId, subject, controller.signal, async () => {
      requests++
      if (requests === 1) {
        if (mode === 'abort') controller.abort()
        if (mode === 'limited') return new Response(null, { status: 429 })
        throw new TypeError('lost')
      }
      if (mode === 'changed') return Response.json({ error: 'account_changed' }, { status: 409 })
      if (mode === 'unavailable') throw new TypeError('unavailable')
      return Response.json({ voted: false, voteCount: 8 })
    }), (cause: unknown) => {
      if (mode === 'changed') return cause instanceof ProblemVoteError && cause.code === 'account_changed'
      if (mode === 'limited') return cause instanceof ProblemVoteError && cause.status === 429
      return cause instanceof TypeError
    })
    assert.equal(requests, mode === 'abort' || mode === 'limited' ? 1 : 2)
  }
})

test('a stale problem or changed account surfaces the API failure', async () => {
  const signal = new AbortController().signal
  for (const [status, error] of [[409, 'problem_resolved'], [409, 'account_changed'], [401, 'login_required']] as const) {
    await assert.rejects(voteForProblem(problemId, subject, signal, async () => Response.json({ error }, { status })),
      (cause: unknown) => cause instanceof ProblemVoteError && cause.code === error && cause.status === status)
  }
})
const proofSha = 'f'.repeat(40)
const inscription: ProofInscription = {
  verdict: 'proved', proofSha, commitUrl: `https://github.com/example/two-is-even/commit/${proofSha}`,
  runId: null, runAttempt: null, runUrl: null, pullRequestNumber: null, pullRequestUrl: null,
  author: { githubId: '42', login: 'ada' }, verifiedAt: '2026-12-07T00:15:30Z',
}

test('verified examples request the first localized result and preserve its inscription', async () => {
  const signal = new AbortController().signal
  for (const [locale, status] of [['zh', 'proved'], ['en', 'disproved']] as const) {
    const example = { ...row, status, inscription: { ...inscription, verdict: status } }
    const result = await readVerifiedExample(locale, status, signal, async (url, init) => {
      assert.equal(url, '/api/v1/problems?locale=' + locale + '&tag.status=' + status + '&limit=1')
      assert.equal(init?.signal, signal)
      return Response.json({ problems: [example] })
    })
    assert.deepEqual(result, example)
  }
})

test('an empty example is distinct from an unavailable or mismatched result', async () => {
  const signal = new AbortController().signal
  const read = (response: Response) => readVerifiedExample('en', 'proved', signal, async () => response)
  assert.equal(await read(Response.json({ problems: [] })), null)
  await assert.rejects(read(new Response(null, { status: 503 })), /503/)
  await assert.rejects(read(Response.json({ problems: [{ ...row, status: 'disproved' }] })), /example/)
  await assert.rejects(read(Response.json({ problems: [{ ...row, status: 'proved',
    inscription: { ...inscription, verdict: 'disproved' } }] })), /invalid verified example/)
})

const overview = { totalProblems: 10, unprovedProblems: 7, provedProblems: 2, disprovedProblems: 1, inscribedDiscoverers: 2 }

test('the public catalog overview returns the live counts', async () => {
  const signal = new AbortController().signal
  const result = await readCatalogOverview(signal, async (url, init) => {
    assert.equal(url, '/api/v1/problems/overview')
    assert.equal(init?.signal, signal)
    return Response.json(overview)
  })
  assert.deepEqual(result, overview)
})

test('the catalog overview rejects inconsistent totals and non-integer or negative counts', async () => {
  const signal = new AbortController().signal
  const read = (change: Partial<typeof overview>) =>
    readCatalogOverview(signal, async () => Response.json({ ...overview, ...change }))
  await assert.rejects(read({ totalProblems: 11 }), /Inconsistent catalog overview/)
  await assert.rejects(read({ unprovedProblems: -1, provedProblems: 10 }), /Invalid catalog overview/)
  await assert.rejects(read({ inscribedDiscoverers: 1.5 }), /Invalid catalog overview/)
})

test('the catalog overview reports an unsuccessful HTTP response as a CatalogError', async () => {
  const signal = new AbortController().signal
  await assert.rejects(readCatalogOverview(signal, async () => new Response(null, { status: 503 })),
    (cause: unknown) => cause instanceof CatalogError && cause.status === 503)
})

function push(socket: WebSocket, data: unknown) {
  socket.onmessage!(new MessageEvent('message', { data: JSON.stringify(data) }))
}
const flush = () => new Promise<void>(resolve => setImmediate(resolve))

test('public localized frames replace a pending HTTP read and a burst uses only the initial GET', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const pending = Promise.withResolvers<Response>()
  const read = t.mock.fn(async () => pending.promise)
  const socket = { close() {} } as WebSocket
  const counts: number[] = []
  const paths: string[] = []
  const view = watchHotProblems('zh', null, result => counts.push(result.problems[0].voteCount), assert.fail, read, path => {
    paths.push(path)
    return socket
  })
  t.after(view.stop)
  assert.deepEqual(paths, ['/api/v1/problems/hot/live?locale=zh'])
  push(socket, { type: 'unavailable' })
  assert.equal(read.mock.callCount(), 0)
  t.mock.timers.tick(5_000)
  assert.equal(read.mock.callCount(), 1)
  for (const voteCount of [5, 8, 10]) push(socket, { problems: [{ ...row, voteCount }] })
  pending.resolve(Response.json({ problems: [row] }))
  await flush()
  t.mock.timers.tick(1_200_000)
  assert.deepEqual(counts, [5, 8, 10])
  assert.equal(read.mock.callCount(), 1)
})

test('an account joins one public stream, keeps confirmed votes and reconciles on its own timer', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  t.mock.method(Math, 'random', () => 0.5)
  const pending: ReturnType<typeof Promise.withResolvers<Response>>[] = []
  const socket = { close() {} } as WebSocket
  const results: { problems: typeof row[]; requiresSignIn: boolean }[] = []
  const view = watchHotProblems('en', subject, feed => results.push(feed), assert.fail, async (url, init) => {
    assert.equal(url, '/api/v1/problems/hot?locale=en')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), encodeURIComponent(subject))
    const response = Promise.withResolvers<Response>()
    pending.push(response)
    return response.promise
  }, () => socket)
  t.after(view.stop)
  const other = { ...row, problemId: 'L4H-20261202-120103-FEDC-ThreeIsOdd' }
  push(socket, { problems: [{ ...other, voteCount: 7 }, { ...row, voteCount: 5 }] })
  pending[0].resolve(Response.json({ problems: [{ ...row, voted: true }] }))
  await flush()
  assert.deepEqual(results.at(-1)?.problems.map(p => [p.problemId, p.voteCount, p.voted]), [
    [other.problemId, 7, false], [problemId, 5, true],
  ])
  view.confirmVote(other.problemId)
  assert.deepEqual(results.at(-1)?.problems.map(p => p.voted), [true, true])
  push(socket, { problems: [{ ...other, voteCount: 8 }, { ...row, voteCount: 6 }] })
  assert.deepEqual(results.at(-1)?.problems.map(p => p.voted), [true, true])
  assert.equal(pending.length, 1)
  t.mock.timers.tick(660_000)
  assert.equal(pending.length, 2)
  push(socket, { problems: [{ ...other, voteCount: 20 }, { ...row, voteCount: 15 }] })
  pending[1].resolve(Response.json({ problems: [{ ...row, voted: true }] }))
  await flush()
  assert.deepEqual(results.at(-1)?.problems.map(p => [p.problemId, p.voteCount, p.voted]), [
    [other.problemId, 20, true], [problemId, 15, true],
  ])
  const last = results.length
  const late = view.refresh()
  view.stop()
  pending[2].resolve(Response.json({ problems: [row] }))
  await late
  t.mock.timers.tick(1_200_000)
  assert.equal(pending.length, 3)
  assert.equal(results.length, last)
})

test('disconnected clients spread socket reconnection attempts and fallback reads across time', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const random = t.mock.method(Math, 'random', () => 0)
  const sockets: WebSocket[][] = [[], []]
  const reads = [0, 0]
  const counts = [0, 0]
  for (const i of [0, 1]) {
    random.mock.mockImplementation(() => i * 0.9)
    const view = watchHotProblems('en', null, value => { counts[i] = value.problems[0].voteCount }, assert.fail, async () => {
      reads[i]++
      return Response.json({ problems: [row] })
    }, () => {
      const socket = { close() {} } as WebSocket
      sockets[i].push(socket)
      return socket
    })
    t.after(view.stop)
    push(sockets[i][0], { problems: [{ ...row, voteCount: 4 }] })
    sockets[i][0].onclose!(new Event('close') as CloseEvent)
  }
  assert.deepEqual(reads, [0, 0])
  t.mock.timers.tick(500)
  assert.deepEqual(sockets.map(list => list.length), [2, 1])
  t.mock.timers.tick(500)
  assert.deepEqual(sockets.map(list => list.length), [2, 2])
  assert.deepEqual(reads, [1, 0])
  await flush()
  assert.deepEqual(counts, [3, 4])
  push(sockets[1][1], { problems: [{ ...row, voteCount: 9 }] })
  t.mock.timers.tick(5000)
  assert.deepEqual(reads, [1, 0])
  assert.deepEqual(counts, [3, 9])
})

test('without WebSocket a cold HTTP response retries and a later session obtains its own ballot', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  t.mock.method(Math, 'random', () => 0)
  let failures = 0
  const responses = [new Response(null, { status: 503 }), Response.json({ problems: [row] })]
  const publicRows: number[] = []
  const view = watchHotProblems('en', null, feed => publicRows.push(feed.problems[0].voteCount),
    () => { failures++ }, async () => responses.shift()!, () => { throw new Error('WebSocket disabled') })
  t.after(view.stop)
  t.mock.timers.tick(1000)
  await flush()
  assert.equal(failures, 1)
  t.mock.timers.tick(500)
  await flush()
  assert.deepEqual(publicRows, [3])
  view.stop()

  const received: boolean[] = []
  const old = Promise.withResolvers<Response>()
  const open = () => ({ close() {} }) as WebSocket
  const first = watchHotProblems('en', 'A', feed => received.push(feed.problems[0].voted), assert.fail, () => old.promise, open)
  first.stop()
  const next = watchHotProblems('zh', 'B', feed => received.push(feed.problems[0].voted), assert.fail, async (url, init) => {
    assert.equal(url, '/api/v1/problems/hot?locale=zh')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'B')
    return Response.json({ problems: [row] })
  }, open)
  t.after(next.stop)
  old.resolve(Response.json({ problems: [{ ...row, voted: true }] }))
  await flush()
  assert.deepEqual(received, [false])
})
