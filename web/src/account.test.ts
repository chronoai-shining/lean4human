import { startBrowserPresence } from './browserPresence.ts'
import { assignmentOutcome, readAssignments, type Assignment } from './paperAssignmentModel.ts'
import assert from 'node:assert/strict'
import test from 'node:test'
import { ALL_MILESTONE_KINDS, authNotice, cliServicePrompt, githubNotice, honorEvidenceHref, paperEvidenceHref, readAccountHonors, readContributions, requestGitHubAccount, readDisclosure, requestSession, signInHref, updateBrowserAccount, type AccountHonors } from './account.ts'
import { pageHref } from './locale.ts'
import { paperHref } from './paperRoutes.ts'
import { problemHref } from './problems.ts'

import en from './messages/en/account.json' with { type: 'json' }
import zh from './messages/zh/account.json' with { type: 'json' }

const signedIn = { enabled: true, user: { subject: 'person-1', name: 'Ada' } }
const signedOut = { enabled: true, user: null }

const ticket: Assignment = {
  roundId: 'a'.repeat(24), title: 'A lemma', status: 'pending', issuedAt: null,
  expiresAt: '2026-12-12T12:00:00Z', claimed: true, timeoutPenalty: 1, missedAssignments: 2,
}
const observation = { subject: 'a/b', observedAt: '2026-12-12T11:00:00Z', tasks: [ticket], watch: null }
const watched = { roundId: ticket.roundId, reviewed: false, materialOnly: false, missedAssignments: 2 }

test('personal assignments are read-only, bound to the signed-in account and independent of history paging', async () => {
  const signal = new AbortController().signal
  const path = '/api/v1/account/paper-assignments'
  const invitation = { ...ticket, claimed: false, timeoutPenalty: 0 }
  const first = await readAssignments(observation.subject, undefined, signal, async (url, init) => {
    assert.equal(url, path)
    assert.equal(init?.method ?? 'GET', 'GET')
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(init?.cache, 'no-store')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'a%2Fb')
    assert.equal(init?.signal, signal)
    return Response.json({ ...observation, tasks: [invitation] })
  })
  assert.deepEqual(first.tasks, [invitation])
  await readAssignments(observation.subject, ticket, signal, async url => {
    assert.equal(url, path + '?watch=' + ticket.roundId)
    return Response.json({ ...observation, watch: watched })
  })
  await assert.rejects(readAssignments('other', undefined, signal, async () => Response.json(observation)), /accountChanged/)
  await assert.rejects(readAssignments(observation.subject, undefined, signal, async () => new Response(null, { status: 409 })), /accountChanged/)
  for (const invalid of [{ claimed: undefined }, { timeoutPenalty: -1 }, { expiresAt: 'bad' }, { status: 'completed' }]) {
    await assert.rejects(readAssignments(observation.subject, undefined, signal, async () =>
      Response.json({ ...observation, tasks: [{ ...ticket, ...invalid }] })))
  }
})

test('assignment changes require an observation of the same round and never infer a debit from the clock', () => {
  const next = { ...observation, tasks: [], watch: watched }
  assert.equal(assignmentOutcome(ticket, observation), null)
  assert.equal(assignmentOutcome(ticket, { ...next, watch: { ...watched, roundId: 'b'.repeat(24) } }), null)
  assert.equal(assignmentOutcome(ticket, { ...next, tasks: [ticket] }), null)
  assert.equal(assignmentOutcome(ticket, next), 'assignmentReleased')
  assert.equal(assignmentOutcome(ticket, { ...next, watch: { ...watched, reviewed: true } }), 'assignmentAccepted')
  assert.equal(assignmentOutcome(ticket, { ...next, watch: { ...watched, reviewed: true, materialOnly: true } }), 'assignmentMaterialOnly')
  const debited = { ...watched, missedAssignments: 3 }
  assert.equal(assignmentOutcome(ticket, { ...next, watch: debited }), 'assignmentMissed')
  assert.equal(assignmentOutcome(ticket, { ...next, watch: debited, tasks: [{ ...ticket, expiresAt: '2026-12-12T15:00:00Z' }] }), 'assignmentMissed')
  const legacy = { ...ticket, timeoutPenalty: 0 as const }
  assert.equal(assignmentOutcome(legacy, next), 'assignmentExempt')
  assert.equal(assignmentOutcome({ ...legacy, claimed: false }, { ...next, tasks: [legacy] }), null)
})

test('activity login carries the fixed return destination and the current language', () => {
  for (const locale of ['zh', 'en']) {
    const url = new URL(signInHref(locale, 'agent-activity'), 'https://example.test')
    assert.equal(url.pathname, '/api/auth/nyxid/login')
    assert.deepEqual([...url.searchParams], [['lang', locale], ['returnTo', 'agent-activity']])
    assert.equal(signInHref(locale), '/api/auth/nyxid/login?lang=' + locale)
  }
})

test('a failed session read retains only the display identity until the next confirmed response', async () => {
  let state = updateBrowserAccount({ session: null }, signedIn)
  const unavailable = async () => new Response(null, { status: 503 })
  await assert.rejects(requestSession('session', undefined, unavailable), /503/)
  state = updateBrowserAccount(state, 'unavailable')
  assert.equal(state.session, null)
  assert.equal(state.displayIdentity, 'Ada')
  assert.equal(updateBrowserAccount(state, 'unavailable').displayIdentity, 'Ada')
  assert.deepEqual(updateBrowserAccount(state, signedIn).session, signedIn)

  const switched = updateBrowserAccount(state, 'changed')
  assert.equal(switched.session, null)
  assert.equal(switched.displayIdentity, undefined)
  assert.equal(updateBrowserAccount(switched, 'unavailable').displayIdentity, undefined)
  const bob = { enabled: true, user: { subject: 'person-2', name: null } }
  const next = updateBrowserAccount(switched, bob)
  assert.equal(next.displayIdentity, 'person-2')
  assert.deepEqual(next.session, bob)

  const guest = updateBrowserAccount(next, signedOut)
  assert.deepEqual(guest.session, signedOut)
  assert.equal(guest.displayIdentity, undefined)
})

test('the session endpoint supplies the account when sign-in is enabled', async () => {
  for (const state of [signedIn, { ...signedIn, hostedNyxID: true }, { ...signedIn, user: { subject: 'person-1', name: null } }, signedOut, { enabled: false, user: null }]) {
    const result = await requestSession('session', undefined, async (url, init) => {
      assert.equal(url, '/api/auth/nyxid/session')
      assert.equal(init?.method, 'GET')
      assert.equal(init?.credentials, 'same-origin')
      assert.equal(init?.cache, 'no-store')
      return Response.json(state)
    })
    assert.deepEqual(result, state)
  }
})

test('logout posts to the same-origin API and checks that the session ended', async () => {
  const result = await requestSession('logout', undefined, async (url, init) => {
    assert.equal(url, '/api/auth/nyxid/logout')
    assert.equal(init?.method, 'POST')
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(init?.body, undefined)
    return Response.json(signedOut)
  })
  assert.deepEqual(result, signedOut)
  await assert.rejects(requestSession('logout', undefined, async () => Response.json(signedIn)))
})

test('unavailable or malformed responses never appear as signed out', async () => {
  for (const payload of [null, {}, { enabled: false, user: signedIn.user }, { enabled: true, user: {} }]) {
    await assert.rejects(requestSession('session', undefined, async () => Response.json(payload)))
  }
  await assert.rejects(requestSession('session', undefined, async () => new Response(null, { status: 503 })), /503/)
})

test('only fixed provider outcomes reach the browser message', () => {
  for (const code of ['cancelled', 'unavailable', 'failed', 'serviceSignIn', 'serviceUnavailable']) assert.equal(authNotice(code), code)
  for (const marker of [null, 'anything from a query', 'constructor']) assert.equal(authNotice(marker), '')
})

test('assistant account calls bind the request to the verified subject', async () => {
  for (const action of ['session', 'logout'] as const) {
    await requestSession(action, undefined, async (_, init) => {
      assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'Ada%2F%E7%94%B2')
      return Response.json(signedOut)
    }, 'Ada/甲')
  }
})

test('GitHub linking and unlinking use the current subject and same-origin API', async () => {
  const urls = { status: '/api/auth/github/identity', start: '/api/auth/github/start?lang=zh', unlink: '/api/auth/github/identity', stop: '/api/auth/github/delegation' }
  const methods = { status: 'GET', start: 'POST', unlink: 'DELETE', stop: 'DELETE' }
  const status = { enabled: true, identity: { githubId: '9007199254740993', login: 'ada' },
    delegation: 'renewable', renewRequested: true, accessExpiresAt: 1800000000, refreshExpiresAt: 1810000000 }
  const authorizeUrl = 'https://github.com/login/oauth/authorize?state=fixture'
  const requestFor = (action: keyof typeof urls): typeof fetch => async (url, init) => {
    assert.equal(url, urls[action])
    assert.equal(init?.method, methods[action])
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(init?.cache, 'no-store')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'Ada%2F%E7%94%B2')
    if (action === 'status') return Response.json(status)
    if (action === 'start') return Response.json({ authorizeUrl })
    return new Response(null, { status: 204 })
  }
  assert.deepEqual(await requestGitHubAccount('status', 'Ada/甲', { request: requestFor('status') }), status)
  assert.equal(await requestGitHubAccount('start', 'Ada/甲', { locale: 'zh', request: requestFor('start') }), authorizeUrl)
  assert.equal(await requestGitHubAccount('unlink', 'Ada/甲', { request: requestFor('unlink') }), undefined)
  assert.equal(await requestGitHubAccount('stop', 'Ada/甲', { request: requestFor('stop') }), undefined)
})

test('only the requested GitHub grant is sent and stopping requires acknowledgement', async () => {
  for (const delegation of ['temporary', 'renewable'] as const) {
    await requestGitHubAccount('start', 'ada', { locale: 'en', delegation, request: async url => {
      const extra = delegation === 'renewable' ? '&renew=true' : ''
      assert.equal(url, '/api/auth/github/start?lang=en&delegate=true' + extra)
      return Response.json({ authorizeUrl: 'https://github.com/login/oauth/authorize' })
    } })
  }
  await assert.rejects(requestGitHubAccount('stop', 'ada', { request: async () => Response.json({}) }))
  const status = { enabled: true, identity: { githubId: '42', login: 'ada' },
    delegation: 'temporary', renewRequested: true, accessExpiresAt: 1800000000, refreshExpiresAt: null }
  const read = (value: unknown) => requestGitHubAccount('status', 'ada', { request: async () => Response.json(value) })
  assert.deepEqual(await read(status), status)
  await assert.rejects(read({ ...status, delegation: 'unrecognized' }))
  await assert.rejects(read({ ...status, accessExpiresAt: 'immediately' }))
})

test('the GitHub account client accepts only confirmed status and GitHub authorization redirects', async () => {
  assert.equal(githubNotice('conflict'), 'githubConflict')
  assert.equal(githubNotice('arbitrary message'), '')
  await assert.rejects(requestGitHubAccount('status', 'ada', {
    request: async () => Response.json({ enabled: true, identity: { githubId: 123, login: 'ada' } }),
  }))
  await assert.rejects(requestGitHubAccount('unlink', 'ada', {
    request: async () => Response.json({}),
  }))
  await assert.rejects(requestGitHubAccount('start', 'ada', {
    request: async () => Response.json({ authorizeUrl: 'https://outside.example/login/oauth/authorize' }),
  }))
})

const githubId = '9007199254740993'
const sha = 'd'.repeat(40)
const proof = {
  problemId: 'L4H-20261202-120102-ABCD-ExactCase', problemTitle: 'A proof problem', repositoryId: '9007199254740995',
  pullRequestNumber: '42', proofSha: sha,
  pullRequestUrl: 'https://github.com/example/problem/pull/42',
  commitUrl: 'https://github.com/example/problem/commit/' + sha,
  runUrl: 'https://github.com/example/problem/actions/runs/98/attempts/2',
}

test('contribution pages use the signed-in browser session and the returned cursor', async () => {
  const signal = new AbortController().signal
  const data = { githubId, contributions: [proof], nextCursor: '9007199254740995:42' }
  assert.deepEqual(await readContributions('Ada/甲', githubId, {
    locale: 'zh', cursor: '800:9', signal, request: async (url, init) => {
      assert.equal(url, '/api/v1/account/contributions?locale=zh&cursor=800%3A9')
      assert.equal(init?.credentials, 'same-origin')
      assert.equal(init?.cache, 'no-store')
      assert.equal(init?.signal, signal)
      const headers = new Headers(init?.headers)
      assert.equal(headers.get('X-Chrono-Expected-Subject'), 'Ada%2F%E7%94%B2')
      assert.equal(headers.get('Authorization'), null)
      return Response.json(data)
    },
  }), data)
})

test('a stale binding or malformed positive proof cannot reach the account UI', async () => {
  const read = (data: unknown) => readContributions('ada', githubId, { locale: 'en', request: async () => Response.json(data) })
  for (const identity of [null, '777']) {
    await assert.rejects(read({ githubId: identity, contributions: [], nextCursor: null }), /github_binding_changed/)
  }
  for (const contribution of [
    { ...proof, commitUrl: 'https://example.test/commit/' + sha },
    { ...proof, commitUrl: 'https://github.com/example/problem/commit/' + 'a'.repeat(40) },
    { ...proof, pullRequestUrl: 'https://github.com/example/other/pull/42' },
    { ...proof, firstAccepted: 'true' },
    { ...proof, problemId: '../../other' },
    { ...proof, problemId: 'l4h-20261202-120102-ABCD-ExactCase' },
    { ...proof, problemId: '1' },
    { ...proof, problemId: 'L4H-000001' },
    { ...proof, problemId: undefined, problemNumber: '82' },
  ]) {
    await assert.rejects(read({ githubId, contributions: [contribution], nextCursor: null }), /Unexpected contribution/)
  }
  await assert.rejects(readContributions('ada', githubId, {
    locale: 'en', request: async () => Response.json({ error: 'sign_in_required' }, { status: 401 }),
  }), /401/)
})

test('proof contributions preserve optional verdicts and honors categories', async () => {
  const read = (contributions: unknown[]) => readContributions('ada', githubId, {
    locale: 'en', request: async () => Response.json({ githubId, contributions, nextCursor: null }),
  })
  const contributions = [
    proof,
    { ...proof, firstAccepted: true, verdict: 'proved', category: 'formalization' },
    { ...proof, firstAccepted: false, verdict: 'disproved', category: 'uncategorized' },
  ]
  assert.deepEqual((await read(contributions)).contributions, contributions)
  for (const fields of [{ verdict: 'unproved' }, { verdict: null }, { category: 'open_resolution' }, { category: null }]) {
    await assert.rejects(read([{ ...proof, ...fields }]), /Unexpected contribution/)
  }
})

const verifiedAt = '2026-12-09T05:00:00Z'
const unlinkedHonors: AccountHonors = {
  proofs: {
    linked: false, verifiedPullRequests: 0, acceptedSolutions: 0, formalizations: 0,
    openResolutions: 0, uncategorized: 0, proved: 0, disproved: 0,
  },
  papers: {
    submittedRounds: 0, acceptedRounds: 0, creditedCorrections: 0, independentReviews: 0,
    confirmedObjections: 0, activeAssignments: 0, credits: 0, pendingLimit: 5,
    restriction: { status: 'normal' }, activeCases: 0, openAppeals: 0,
  },
  milestones: [],
}
const linkedHonors: AccountHonors = {
  proofs: {
    ...unlinkedHonors.proofs, linked: true, githubId, verifiedPullRequests: 2, acceptedSolutions: 1, openResolutions: 1, disproved: 1,
    latestEvidence: {
      repositoryId: proof.repositoryId, problemId: proof.problemId, pullRequestNumber: '42', proofSha: sha,
      verdict: 'disproved', verifiedAt,
    },
  },
  papers: {
    ...unlinkedHonors.papers, submittedRounds: 1, acceptedRounds: 1, creditedCorrections: 1, independentReviews: 1,
    confirmedObjections: 1, activeAssignments: 1, nextAssignmentExpiresAt: '2026-12-10T05:00:00Z',
    credits: -1, pendingLimit: 1, restriction: { status: 'downgraded', reason: 'Duplicate submission', until: '2026-12-11T05:00:00Z' },
    activeCases: 1, openAppeals: 1,
  },
  milestones: [
    { kind: 'first_verified_proof', visibility: 'public_named', at: verifiedAt },
    { kind: 'first_accepted_solution', visibility: 'public_named', at: verifiedAt },
    { kind: 'first_open_resolution', visibility: 'public_named', at: verifiedAt },
    { kind: 'first_accepted_paper', visibility: 'public_pseudonymous', at: null },
    { kind: 'first_credited_correction', visibility: 'public_pseudonymous', at: null },
    { kind: 'first_independent_review', visibility: 'private_only', at: verifiedAt },
    { kind: 'first_confirmed_objection', visibility: 'private_only', at: null },
  ],
}

test('private account honors use the expected subject and read linked, restricted and unlinked accounts', async t => {
  const signal = new AbortController().signal
  const linkedWithoutId = { ...linkedHonors, proofs: { ...linkedHonors.proofs, githubId: undefined } }
  const responses = [linkedHonors, unlinkedHonors, linkedWithoutId]
  const fetch = t.mock.method(globalThis, 'fetch', async (_input: RequestInfo | URL, _init?: RequestInit) => {
    return Response.json(responses.shift())
  })
  assert.deepEqual(await readAccountHonors(signal, 'Ada/甲'), { status: 'ok', honors: linkedHonors })
  assert.deepEqual(await readAccountHonors(), { status: 'ok', honors: unlinkedHonors })
  const olderLinked = await readAccountHonors()
  assert.equal(olderLinked.status, 'ok')
  assert.equal(olderLinked.honors.proofs.githubId, undefined)
  const [url, init] = fetch.mock.calls[0].arguments
  assert.equal(url, '/api/v1/account/honors')
  assert.equal(init?.credentials, 'same-origin')
  assert.equal(init?.cache, 'no-store')
  assert.equal(init?.signal, signal)
  assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), 'Ada%2F%E7%94%B2')
  assert.equal(new Headers(fetch.mock.calls[1].arguments[1]?.headers).has('X-Chrono-Expected-Subject'), false)
  assert.deepEqual(ALL_MILESTONE_KINDS.map(({ kind, visibility }) => [kind, visibility]), [
    ['first_verified_proof', 'public_named'],
    ['first_accepted_solution', 'public_named'],
    ['first_open_resolution', 'public_named'],
    ['first_formalization', 'public_named'],
    ['first_accepted_paper', 'public_pseudonymous'],
    ['first_credited_correction', 'public_pseudonymous'],
    ['first_independent_review', 'private_only'],
    ['first_confirmed_objection', 'private_only'],
  ])
})

test('account honors distinguish an expired session and rebind from unavailable data', async t => {
  const invalid = [
    { ...linkedHonors, proofs: { ...linkedHonors.proofs, linked: 'true' } },
    { ...unlinkedHonors, proofs: { ...unlinkedHonors.proofs, githubId } },
    { ...linkedHonors, proofs: { ...linkedHonors.proofs, githubId: '0' } },
    { ...linkedHonors, proofs: { ...linkedHonors.proofs, latestEvidence: { ...linkedHonors.proofs.latestEvidence, proofSha: 'bad' } } },
    { ...linkedHonors, papers: { ...linkedHonors.papers, restriction: { status: 'downgraded', until: 10 } } },
    { ...linkedHonors, milestones: [{ kind: 'first_independent_review', visibility: 'public_named', at: null }] },
    { ...linkedHonors, milestones: [{ kind: 'first_verified_proof', visibility: 'public_named' }] },
  ]
  const responses = [
    new Response(null, { status: 401 }), new Response(null, { status: 409 }), new Response(null, { status: 503 }),
    new Response('{'), ...invalid.map(value => Response.json(value)),
  ]
  t.mock.method(globalThis, 'fetch', async () => {
    const response = responses.shift()
    if (!response) throw new TypeError('offline')
    return response
  })
  assert.deepEqual(await readAccountHonors(), { status: 'signed_out' })
  assert.deepEqual(await readAccountHonors(), { status: 'changed' })
  for (const status of ['HTTP 503', 'malformed JSON', ...invalid, 'network error']) {
    assert.deepEqual(await readAccountHonors(), { status: 'error' }, JSON.stringify(status))
  }
})

test('honor receipts decode when present and each links one step to its evidence', async t => {
  const roundId = 'A'.repeat(4) + '0123456789abcdef0123'
  const enriched: AccountHonors = {
    ...linkedHonors,
    papers: {
      ...linkedHonors.papers, chartedEdges: { create: 1, local: 2, external: 10, derived: 4 },
      latestEvidence: { targetKind: 'paper_round', roundId, role: 'curator', title: 'Round', at: verifiedAt },
    },
    milestones: [
      { kind: 'first_verified_proof', visibility: 'public_named', at: verifiedAt,
        evidence: { targetKind: 'problem', targetId: proof.problemId, pullRequestNumber: '42', proofSha: sha, verdict: 'disproved' } },
      { kind: 'first_accepted_paper', visibility: 'public_pseudonymous', at: null, evidence: { targetKind: 'paper_round', targetId: roundId } },
      { kind: 'first_independent_review', visibility: 'private_only', at: verifiedAt, evidence: { targetKind: 'paper_round', targetId: roundId } },
    ],
  }
  const invalid = [
    { ...enriched, papers: { ...enriched.papers, chartedEdges: { create: 1 } } },
    { ...enriched, papers: { ...enriched.papers, latestEvidence: { ...enriched.papers.latestEvidence, role: 'author' } } },
    { ...enriched, milestones: [{ ...enriched.milestones[0], evidence: { targetKind: 'commit', targetId: 'x' } }] },
    { ...enriched, milestones: [{ ...enriched.milestones[0], evidence: { targetKind: 'problem', targetId: '' } }] },
  ]
  const responses = [enriched, ...invalid]
  t.mock.method(globalThis, 'fetch', async () => Response.json(responses.shift()))
  assert.deepEqual(await readAccountHonors(), { status: 'ok', honors: enriched })
  for (const value of invalid) assert.deepEqual(await readAccountHonors(), { status: 'error' }, JSON.stringify(value))

  const [proved, paper, review] = enriched.milestones.map(milestone => milestone.evidence!)
  assert.equal(honorEvidenceHref('en', proved), problemHref('en', proof.problemId) + '#disproofs')
  assert.equal(honorEvidenceHref('zh', { ...proved, verdict: 'proved' }), problemHref('zh', proof.problemId) + '#proofs')
  assert.equal(honorEvidenceHref('zh', { ...proved, verdict: undefined }), problemHref('zh', proof.problemId))
  assert.equal(honorEvidenceHref('en', paper), paperHref('en', { id: roundId.toLowerCase() }))
  assert.equal(honorEvidenceHref('en', review, 'private_only'), pageHref('en', 'account/agent-activity'))
  assert.equal(honorEvidenceHref('en', { targetKind: 'paper_activity', targetId: roundId }), pageHref('en', 'account/agent-activity'))
  assert.equal(honorEvidenceHref('en', { targetKind: 'paper_round', targetId: '../secret' }), null)
  assert.equal(honorEvidenceHref('en', { targetKind: 'problem', targetId: 'not a problem' }), null)
  const latest = enriched.papers.latestEvidence!
  assert.equal(paperEvidenceHref('zh', latest), paperHref('zh', { id: roundId.toLowerCase() }))
  for (const role of ['reviewer', 'objector'] as const) {
    assert.equal(paperEvidenceHref('en', { ...latest, role }), pageHref('en', 'account/agent-activity'))
  }
})

test('connection calls carry the deployment and the requested access', () => {
  const origin = 'https://tenant.example:8443'
  for (const copy of [en, zh]) {
    assert.equal(cliServicePrompt(copy, 'http://localhost:5173'), null)
    assert.equal(cliServicePrompt(copy, origin), copy.cliPublic.replace('{origin}', origin))
    assert.equal(cliServicePrompt(copy, origin, { id: 'shared-7' }),
      copy.cliShared.replace('{origin}', origin).replace('{id}', 'shared-7'))
    assert.equal(cliServicePrompt(copy, origin, { id: 'shared-7' }, true),
      copy.cliPapers.replace('{origin}', origin))
    assert.equal(cliServicePrompt(copy, origin, { id: 'catalog-42', catalogSlug: 'tenant' }, true),
      copy.cliCatalog.replace('{origin}', origin).replace('{slug}', 'tenant').replace('{id}', 'catalog-42'))
  }
})

test('historical disclosure lookup reads only the named receipt for the current account', async () => {
  const id = 'ea29ede8-9f1e-4874-aeef-42f4db52745f'
  const subject = 'member/one'
  const recorded = { id, revision: 2, area: 'proof', reference: 'PR 23',
    agents: [{ tool: 'Codex', model: 'unknown', role: 'translated the lemma' }] }
  const result = await readDisclosure(id, subject, undefined, async (url, options) => {
    assert.equal(url, '/api/v1/account/agent-disclosures/' + id)
    assert.equal(options?.method, 'GET')
    assert.equal(options?.credentials, 'same-origin')
    assert.equal(options?.cache, 'no-store')
    assert.equal(new Headers(options?.headers).get('X-Chrono-Expected-Subject'), 'member%2Fone')
    assert.equal(options?.body, undefined)
    return Response.json(recorded)
  })
  assert.deepEqual(result, recorded)
  const missing = async () => Response.json({ error: 'not_found' }, { status: 404 })
  await assert.rejects(readDisclosure(id, 'another-member', undefined, missing), /not_found/)
  const anotherReceipt = async () => Response.json({ ...recorded, id: '16273b09-d95c-4258-9093-9f178d5596c2' })
  await assert.rejects(readDisclosure(id, subject, undefined, anotherReceipt), /unexpected_receipt/)
})

test('visible browser presence renews one authenticated account, stops when hidden and releases in-flight work', async () => {
  let state: DocumentVisibilityState = 'hidden'
  const visibility = new class extends EventTarget {
    get visibilityState() { return state }
  }()
  let next: (() => void) | undefined
  const clock = {
    setTimeout(fn: () => void, ms: number) { assert.equal(ms, 30_000); next = fn; return 1 },
    clearTimeout() { next = undefined },
  }
  const signals: AbortSignal[] = []
  const stop = startBrowserPresence('A/甲', visibility, clock, async (url, init) => {
    assert.equal(url, '/api/v1/account/presence')
    assert.equal(init?.method, 'POST')
    assert.equal(init?.credentials, 'same-origin')
    assert.equal(new Headers(init?.headers).get('x-chrono-expected-subject'), 'A%2F%E7%94%B2')
    signals.push(init!.signal!)
    return new Response(null, { status: 204 })
  })
  assert.equal(signals.length, 0)
  state = 'visible'
  visibility.dispatchEvent(new Event('visibilitychange'))
  await Promise.resolve()
  assert.equal(signals.length, 1)
  next!()
  assert.equal(signals.length, 2)
  state = 'hidden'
  visibility.dispatchEvent(new Event('visibilitychange'))
  await Promise.resolve()
  assert.equal(signals[1].aborted, true)
  assert.equal(next, undefined)
  state = 'visible'
  visibility.dispatchEvent(new Event('visibilitychange'))
  stop()
  await Promise.resolve()
  assert.equal(signals.length, 3)
  assert.equal(signals[2].aborted, true)
  assert.equal(next, undefined)
  visibility.dispatchEvent(new Event('visibilitychange'))
  assert.equal(signals.length, 3)
})
