import assert from 'node:assert/strict'
import test from 'node:test'
import { claimReplyRows, dispatchSchema, latestDelivery, overviewQuery, overviewSchema, presenceSchema, researchPath, researchSchema, researchTasks } from './adminPapers.ts'
import { readAccountSample } from './account.ts'
import { taskCountdown } from './paperAssignmentModel.ts'
import { expectedSubjectHeader } from './account.ts'
import { conditionBranches, checkManagementAccess, paperReviewThreshold, requestClaimOptions, requestPermissions, siteClaimValues, validClaimValue } from './permissions.ts'

const subject = 'user:管理'
const signal = new AbortController().signal
const review = {
  id: 'review', defaultRoles: ['admin'], roles: [], overridden: true,
  defaultAgentRoles: [], agentRoles: [], agentRolesOverridden: false,
  serviceAccountScope: 'app:review', serviceAccountSubjects: [],
}
const policy = {
  organizationId: 'org-a', currentRole: 'admin', roles: ['admin', 'member', 'viewer'],
  revision: 2, subject, actions: [review],
}

test('navigation requires a live administrator policy for the requested subject', async () => {
  const response = (data: unknown, status = 200) => async () => Response.json(data, { status })
  assert.equal(await checkManagementAccess(subject, signal, response(policy)), true)
  for (const read of [
    response({ ...policy, subject: 'another account' }),
    response({ ...policy, currentRole: 'member' }),
    response({ ...policy, currentRole: 'viewer' }),
    response({ subject, currentRole: 'admin' }),
    response({}, 401), response({}, 403), response({}, 404), response({}, 503),
    async () => { throw new TypeError('Failed to fetch') },
  ]) {
    assert.equal(await checkManagementAccess(subject, signal, read), false)
  }
  const obsolete = new AbortController()
  assert.equal(await checkManagementAccess(subject, obsolete.signal, async () => {
    obsolete.abort()
    return Response.json(policy)
  }), false)
})

test('reads current effective roles and allows an empty rule to deny every role', async () => {
  const result = await requestPermissions(subject, signal, undefined, async (url, options) => {
    assert.equal(url, '/api/v1/admin/permissions')
    assert.equal(options?.method, 'GET')
    assert.equal(options?.credentials, 'same-origin')
    assert.equal(options?.cache, 'no-store')
    return Response.json(policy)
  })
  assert.deepEqual(result, policy)
})

test('writes an override or restores defaults for the observed revision and signed-in subject', async () => {
  for (const roles of [null, [], ['member']]) {
    const change = { organizationId: 'org-a', revision: 2, action: 'review', roles }
    const updated = { ...policy, revision: 3, actions: [
      { ...review, roles: roles ?? ['admin'], overridden: roles !== null },
    ] }
    const received = await requestPermissions(subject, signal, change, async (url, options) => {
      assert.equal(url, '/api/v1/admin/permissions')
      assert.equal(options?.method, 'PUT')
      assert.equal(new Headers(options?.headers).get('Content-Type'), 'application/json')
      assert.deepEqual(JSON.parse(String(options?.body)), { organizationId: 'org-a', revision: 2, action: 'review', roles, subject })
      return Response.json(updated)
    })
    assert.deepEqual(received, updated)
  }
})

test('consumes policy responses only for the signed-in subject and declared roles', async () => {
  await assert.rejects(requestPermissions(subject, signal, undefined,
    async () => Response.json({ ...policy, subject: 'other' })), /accountChanged/)
  await assert.rejects(requestPermissions(subject, signal, undefined,
    async () => Response.json({ ...policy, roles: ['viewer'] })), /unavailable/)
  await assert.rejects(requestPermissions(subject, signal, undefined,
    async () => Response.json({ ...policy, actions: [{ ...policy.actions[0], roles: ['other'] }] })), /unavailable/)
})

test('saves independent Agent Key roles and rejects an acknowledgement for another rule', async () => {
  const base = { organizationId: 'org-a', revision: 2, action: 'review' }
  const update = { ...base, agentRoles: ['member'] }
  const saved = { ...review, agentRoles: ['member'], agentRolesOverridden: true }
  const result = await requestPermissions(subject, signal, update, async (_url, init) => {
    assert.deepEqual(JSON.parse(String(init?.body)), { ...update, subject })
    return Response.json({ ...policy, actions: [saved] })
  })
  assert.deepEqual(result.actions[0].roles, [])
  assert.deepEqual(result.actions[0].agentRoles, ['member'])
  for (const row of [review, { ...saved, agentRolesOverridden: false }]) {
    await assert.rejects(requestPermissions(subject, signal, update,
      async () => Response.json({ ...policy, actions: [row] })), /saveFailed/)
  }
  await assert.rejects(requestPermissions(subject, signal, { ...update, roles: [] },
    async () => Response.json({ ...policy, actions: [{ ...saved, roles: ['member'] }] })), /saveFailed/)
  for (const value of [null, []]) {
    const reply = { ...review, agentRolesOverridden: value !== null }
    await requestPermissions(subject, signal, { ...base, agentRoles: value },
      async () => Response.json({ ...policy, actions: [reply] }))
  }
})

test('reports stale revisions, session changes and authorization failures for recovery', async () => {
  const cases = [
    [401, 'login_required', 'signInRequired'], [403, 'denied', 'denied'], [404, 'unconfigured', 'unconfigured'],
    [409, 'policy_conflict', 'conflict'], [409, 'account_changed', 'accountChanged'], [503, 'unavailable', 'saveFailed'],
  ] as const
  for (const [status, error, reason] of cases) {
    await assert.rejects(requestPermissions(subject, signal, { organizationId: 'org-a', revision: 2, action: 'review', roles: [] },
      async () => Response.json({ error }, { status })), { message: reason })
  }
})

test('editing round-trips compound and legacy conditions, preserves untouched conditions and can clear all conditions', async () => {
  for (const condition of [undefined, null, { claim: 'groups' as const, value: 'publication' },
    { groups: ['review', 'publish'], permissions: ['draft:publish'] },
    { anyOf: [{ groups: ['editors'], permissions: ['draft.write'] }, { groups: ['on-call'], permissions: ['release.approve'] }] }]) {
    const change = { organizationId: 'org-a', revision: 2, action: 'review', roles: [],
      ...(condition !== undefined && { proxyCondition: condition }) }
    const data = { ...policy, actions: [{ ...policy.actions[0], supportsProxyCondition: true, proxyCondition: condition ?? null }] }
    const result = await requestPermissions(subject, signal, change, async (_url, options) => {
      const edit = JSON.parse(String(options?.body))
      assert.equal(Object.hasOwn(edit, 'proxyCondition'), condition !== undefined)
      assert.deepEqual(edit.proxyCondition, condition)
      return Response.json(data)
    })
    assert.deepEqual(result.actions[0].proxyCondition, condition ?? null)
  }
})

test('reads an action’s registered scope and confirms grants and revocation for that action', async () => {
  const id = 'df3b4c30-82ec-46bc-987f-e963fc340408'
  const actions = [
    { ...policy.actions[0], id: 'jobs.execute', serviceAccountScope: 'jobs:run', serviceAccountSubjects: [id] },
    { ...policy.actions[0], id: 'tasks.inspect', serviceAccountScope: 'tasks:inspect', serviceAccountSubjects: [] },
    policy.actions[0],
  ]
  const initial = await requestPermissions(subject, signal, undefined, async () => Response.json({ ...policy, actions }))
  assert.deepEqual(initial.actions, actions)

  for (const [action, expected] of [[actions[1], [id]], [actions[0], []]] as const) {
    const change = { organizationId: policy.organizationId, action: action.id, revision: 2, roles: [], serviceAccountSubjects: [...expected] }
    const saved = actions.map(row => row.id === action.id ? { ...row, serviceAccountSubjects: expected } : row)
    const result = await requestPermissions(subject, signal, change, async (_url, options) => {
      assert.deepEqual(JSON.parse(String(options?.body)), { ...change, subject })
      return Response.json({ ...policy, revision: 3, actions: saved })
    })
    assert.deepEqual(result.actions, saved)
    await assert.rejects(requestPermissions(subject, signal, change,
      async () => Response.json({ ...policy, actions })), /saveFailed/)
  }
})

test('service account editing requires a registered scope and an exact list of distinct account IDs', async () => {
  const account = 'df3b4c30-82ec-46bc-987f-e963fc340408'
  const registered = { serviceAccountScope: 'jobs:run', serviceAccountSubjects: [account] }
  for (const props of [
    { serviceAccountSubjects: undefined }, { serviceAccountScope: undefined },
    ...[null, false, '', 'jobs:run roles', 'jobs:run\n', 'invalid"scope', 'invalid\\scope']
      .map(serviceAccountScope => ({ ...registered, serviceAccountScope })),
    ...[null, account, [account, account], ['sa_client'], [account.toUpperCase()], [account + '\n'], [1]]
      .map(serviceAccountSubjects => ({ ...registered, serviceAccountSubjects })),
  ]) {
    await assert.rejects(requestPermissions(subject, signal, undefined,
      async () => Response.json({ ...policy, actions: [{ ...policy.actions[0], ...props }] })), /unavailable/)
  }
})

test('registers an eligible account without granting access and confirms what the server saved', async () => {
  const account = 'df3b4c30-82ec-46bc-987f-e963fc340408'
  const action = { ...policy.actions[0], serviceAccountScope: 'jobs:run', serviceAccountSubjects: [] }
  const change = { organizationId: policy.organizationId, revision: 2, action: action.id, roles: [],
    verifiedServiceAccountSubjects: [account] }
  const stored = { ...action, verifiedServiceAccountSubjects: [account] }
  const read = (row: object) => async () => Response.json({ ...policy, actions: [row] })
  const updated = await requestPermissions(subject, signal, change, async (_url, options) => {
    assert.deepEqual(JSON.parse(String(options?.body)), { ...change, subject })
    return Response.json({ ...policy, actions: [stored] })
  })
  assert.deepEqual(updated.actions[0], stored)
  await assert.rejects(requestPermissions(subject, signal, change, read({ ...stored, verifiedServiceAccountSubjects: [] })), /saveFailed/)
  for (const invalid of [[account, account], ['invalid']]) {
    await assert.rejects(requestPermissions(subject, signal, undefined, read({ ...action, verifiedServiceAccountSubjects: invalid })), /unavailable/)
  }
  await assert.rejects(requestPermissions(subject, signal, undefined, read({
    ...policy.actions[0], serviceAccountScope: undefined, verifiedServiceAccountSubjects: [],
  })), /unavailable/)
})

test('invalid identity conditions cannot be displayed as an unrestricted operation', async () => {
  for (const props of [
    { supportsProxyCondition: false, proxyCondition: { claim: 'groups', value: 'review' } },
    { supportsProxyCondition: true },
    ...[{}, [], { anyOf: [] }, { anyOf: [null] }, { anyOf: [{}] }, { anyOf: [{ groups: [] }] },
      { anyOf: [{ claim: 'groups', value: 'review' }] }, { anyOf: [{ anyOf: [{ groups: ['x'] }] }] },
      { anyOf: [{ groups: ['x'] }], permissions: ['p'] }, { groups: [] }, { groups: 'review' }, { groups: ['review', 7] },
      { groups: ['review'], other: ['x'] }, { groups: ['review'], claim: 'groups', value: 'review' },
    ].map(proxyCondition => ({ supportsProxyCondition: true, proxyCondition })),
    { supportsProxyCondition: true, proxyCondition: { claim: 'sub', value: 'review' } },
    ...['', ' review', 'group\nname', '组'.repeat(86)].map(value => ({
      supportsProxyCondition: true, proxyCondition: { claim: 'roles', value },
    })),
  ]) {
    await assert.rejects(requestPermissions(subject, signal, undefined,
      async () => Response.json({ ...policy, actions: [{ ...policy.actions[0], ...props }] })), /unavailable/)
  }
})

test('only claim values from the current administrator and deployment populate the picker', async () => {
  const options = { roles: ['editor'], groups: [], permissions: ['draft:read'] }
  const result = await requestClaimOptions(subject, 'org-a', signal, async (url, init) => {
    assert.equal(url, '/api/v1/admin/permissions/claim-options')
    assert.equal(init?.cache, 'no-store')
    assert.equal(init?.credentials, 'same-origin')
    return Response.json({ organizationId: 'org-a', subject, ...options })
  })
  assert.deepEqual(result, options)
  for (const patch of [{ subject: 'else' }, { organizationId: 'else' }, { roles: 'editor' }, { groups: [' '] }]) {
    await assert.rejects(requestClaimOptions(subject, 'org-a', signal,
      async () => Response.json({ subject, organizationId: 'org-a', ...options, ...patch })))
  }
  await assert.rejects(requestClaimOptions(subject, 'org-a', signal, async () => Response.json({}, { status: 503 })),
    /optionsUnavailable/)
})

test('saved choices share only the selected field and keep values no longer visible in NyxID', () => {
  const groups = ['local', 'old', 'old', 'shared'].map(value =>
    ({ ...policy.actions[0], proxyCondition: { claim: 'groups' as const, value } }))
  const rows = [...groups,
    { ...policy.actions[0], proxyCondition: { roles: ['review'], groups: ['old', 'new'] } },
    { ...policy.actions[0], proxyCondition: { anyOf: [{ groups: ['on-call'] }, { roles: ['other'], groups: ['night'] }] } },
  ]
  assert.deepEqual(conditionBranches(groups[0].proxyCondition), [{ groups: ['local'] }])
  assert.deepEqual(conditionBranches(null), [])
  assert.deepEqual(siteClaimValues(rows, 'groups', ['shared']), ['local', 'new', 'night', 'old', 'on-call'])
  assert.deepEqual(siteClaimValues(rows, 'groups', []), ['local', 'new', 'night', 'old', 'on-call', 'shared'])
})

test('an administrator can use an exact identifier outside the available and saved choices', async () => {
  const supplied = '审稿组/Réviseurs'
  assert.equal(validClaimValue(supplied), true)
  assert.equal(validClaimValue('组'.repeat(85) + 'a'), true)
  for (const invalid of ['', ' group', 'group ', 'review\nmanager', '组'.repeat(86), '\ud800']) {
    assert.equal(validClaimValue(invalid), false)
  }
  const change = { organizationId: 'org-a', revision: 2, action: 'review', roles: ['member'],
    proxyCondition: { groups: [supplied] } }
  const updated = await requestPermissions(subject, signal, change, async (_url, init) => {
    const request = JSON.parse(String(init?.body))
    assert.deepEqual(request.proxyCondition, { groups: [supplied] })
    return Response.json({ ...policy, actions: [{ ...policy.actions[0],
      roles: ['member'], supportsProxyCondition: true, proxyCondition: request.proxyCondition }] })
  })
  assert.deepEqual(siteClaimValues(updated.actions, 'groups', []), [supplied])
  assert.deepEqual(siteClaimValues(updated.actions, 'roles', []), [])
})

test('paper settings read the default and confirm changes from the site', async () => {
  assert.equal(await paperReviewThreshold(subject, signal, undefined, async () => Response.json({ approvalThreshold: 3 })), 3)
  await assert.rejects(paperReviewThreshold(subject, signal, undefined, async () => Response.json({ approvalThreshold: null })), /thresholdUnavailable/)
  assert.equal(await paperReviewThreshold(subject, signal, 3, async (url, init) => {
    assert.equal(url, '/api/v1/admin/papers/settings')
    assert.equal(init?.method, 'PUT')
    assert.equal(new Headers(init?.headers).get('X-Chrono-Expected-Subject'), encodeURIComponent(subject))
    assert.deepEqual(JSON.parse(String(init?.body)), { approvalThreshold: 3 })
    return Response.json({ approvalThreshold: 3 })
  }), 3)
  for (const reply of [Response.json({ approvalThreshold: 2 }), Response.json({ approvalThreshold: null }), new Response(null, { status: 503 })]) {
    await assert.rejects(paperReviewThreshold(subject, signal, 3, async () => reply), /thresholdUnavailable/)
  }
})

test('administrator observations bind requests to the active account and preserve confirmed zero', async () => {
  const at = '2026-12-11T12:00:00Z'
  const path = '/api/v1/admin/presence'
  const zero = { activeAccounts: 0, windowSeconds: 90, observedAt: at }
  const result = await readAccountSample(path, presenceSchema, subject, signal, async (url, init) => {
    assert.equal(url, path)
    assert.equal(init?.cache, 'no-store')
    assert.equal(init?.credentials, 'same-origin')
    assert.deepEqual(init?.headers, { Accept: 'application/json', ...expectedSubjectHeader(subject) })
    return Response.json(zero)
  })
  assert.deepEqual(result, zero)
  for (const [status, error] of [[401, 'signedOut'], [403, 'denied'], [409, 'accountChanged'], [503, 'unavailable']] as const) {
    await assert.rejects(readAccountSample(path, presenceSchema, subject, signal, async () => new Response(null, { status })), { message: error })
  }
  await assert.rejects(readAccountSample(path, presenceSchema, subject, signal, async () => Response.json({ ...zero, activeAccounts: null })))
  assert.equal(presenceSchema.safeParse({ ...zero, observedAt: 'local noon' }).success, false)
})

test('round observation keeps private titles and unknown receipt counts distinguishable from public rows and zero', async () => {
  const at = '2026-12-11T12:00:00Z'
  const id = 'aaaaaaaaaaaaaaaaaaaaaaaa'
  const sample = {
    subject, observedAt: at, submittedWorks: 1, totalRounds: 2, statusCounts: { withdrawn: 1, pending: 1 },
    nextCursor: id, papers: [
      { id, title: 'Private revision', status: 'withdrawn', publicDetail: false, pointCount: 2,
        submittedAt: at, receiptCount: null, blockedReason: null, blockedLocator: null },
    ],
  }
  assert.deepEqual(overviewSchema.parse(sample), sample)
  const query = overviewQuery('changes-requested', id)
  assert.equal(query, '?status=changes-requested&before=' + id)
  assert.equal(overviewQuery(null, null), '')
  assert.equal(overviewQuery('blocked', null), '?status=blocked')
  await assert.rejects(readAccountSample('/api/v1/admin/papers/overview' + query, overviewSchema, 'another', signal,
    async () => Response.json(sample)), { message: 'accountChanged' })
})

test('dispatch keeps account, ticket and worker counts separate even when the actor cannot report its load', async () => {
  const sample = {
    subject, observedAt: '2026-12-11T12:00:00Z', page: 1, pageSize: 20,
    activeAgents: 1, activeTasks: 2, legacyInvitations: 3, expiredTickets: 4,
    tasks: [
      { roundId: 'a'.repeat(24), title: 'First', status: 'pending', issuedAt: null, expiresAt: '2026-12-11T12:00:05Z' },
      { roundId: 'b'.repeat(24), title: 'Second', status: 'adjudicating', issuedAt: '2026-12-11T11:00:00Z', expiresAt: '2026-12-11T13:00:00Z' },
    ],
    actor: { state: 'unreachable', leaseUntil: '2026-12-11T12:00:15Z', load: null },
  }
  const path = '/api/v1/admin/papers/dispatch?page=1'
  assert.deepEqual(await readAccountSample(path, dispatchSchema, subject, signal, async () => Response.json(sample)), sample)
  await assert.rejects(readAccountSample(path, dispatchSchema, 'someone else', signal, async () => Response.json(sample)), { message: 'accountChanged' })
  const load = { queuedAccounts: 0, blockedAccounts: 1, busyWorkers: 2, totalWorkers: 4,
    pendingAccounts: 3, accountLimit: 100, uncertainAccounts: 0 }
  const actor = { ...sample.actor, state: 'available', load }
  assert.deepEqual(dispatchSchema.parse({ ...sample, actor }).actor.load, load)
  assert.equal(dispatchSchema.safeParse({ ...sample, actor: { ...actor, load: null } }).success, false)
  assert.equal(dispatchSchema.safeParse({ ...sample, activeAgents: null }).success, false)
})

test('task countdown uses sample time and monotonic elapsed time through the exact deadline', () => {
  const observed = '2026-12-11T12:00:00Z'
  const expires = '2026-12-11T22:00:00+08:00'
  assert.equal(taskCountdown(observed, expires, 0), '02:00:00')
  assert.equal(taskCountdown(observed, expires, 3_475_000), '01:02:05')
  assert.equal(taskCountdown(observed, expires, 7_199_999), '00:00:01')
  assert.equal(taskCountdown(observed, expires, 7_200_000), null)
  assert.equal(taskCountdown(observed, expires, 7_201_000), null)
})

test('claim replies preserve concurrent calls, mixed versions and ticket expiry across a coverage gap', () => {
  const observedAt = '2026-12-13T15:16:14Z'
  const earlier = '2026-12-13T11:00:00Z'
  const zero = { events: 0, accounts: 0 }
  const one = { events: 1, accounts: 1 }
  const history = {
    observedAt, since: earlier, windowSeconds: 86400, complete: false, tasks: [],
    coverage: { warmup: true, gap: true, truncated: false },
    review: { requests: { events: 8, accounts: 2 }, empty: one, issued: one, resumed: one,
      reports: zero, expired: one, cancelled: zero },
    lastReviewAt: { requests: observedAt, empty: earlier, issued: earlier, resumed: observedAt,
      reports: null, expired: earlier, cancelled: null },
  }
  const schema = researchSchema.shape.history.unwrap()
  // Older servers still know about empty replies, but give no result for the other calls.
  assert.deepEqual(claimReplyRows(schema.parse(history)), [{ key: 'empty', ...one, lastAt: earlier }])
  assert.equal(claimReplyRows(schema.parse({ ...history, lastReviewAt: undefined }))[0].lastAt, undefined)
  const claimReplies = {
    ticket: { events: 4, accounts: 1, lastAt: observedAt },
    empty: { ...one, lastAt: earlier },
    restricted: { ...zero, lastAt: null },
    unconfirmed: { ...one, lastAt: earlier },
    unclassified: { events: 2, accounts: 1, lastAt: earlier },
  }
  const sample = schema.parse({ ...history, claimReplies })
  assert.deepEqual(claimReplyRows(sample), Object.entries(claimReplies).map(([key, reply]) => ({ key, ...reply })))
  assert.deepEqual(sample.review, history.review)
  assert.equal(sample.lastReviewAt?.expired, earlier)
  assert.equal(sample.complete, false)
  for (const ticket of [undefined, { ...one, lastAt: 'yesterday' }, { ...one, accounts: -1, lastAt: observedAt }]) {
    assert.equal(schema.safeParse({ ...history, claimReplies: { ...claimReplies, ticket } }).success, false)
  }
})

test('research monitoring separates anonymous self-reports, subscriptions, accepted offers and formal tickets', async () => {
  const observedAt = '2026-12-13T15:16:14Z'
  const path = researchPath({ page: 2, task: 'review', state: 'waiting' })
  assert.equal(path, '/api/v1/admin/research/dispatch?page=2&task=review&state=waiting')
  assert.equal(researchPath({ page: 1, task: '', state: '' }), '/api/v1/admin/research/dispatch?page=1')
  const counts = { events: 0, accounts: 0 }
  const empty = { offered: 0, received: 0, accepted: 0 }
  const sample = {
    subject, observedAt, page: 2, pageSize: 1, redispatchEnabled: true,
    presence: { online: 4, working: 3, waiting: 1, observedAt },
    subscriptions: { observedAt, online: 2, lost: 0, total: 2, rows: [
      { alias: 'test', tasks: ['review'], state: 'waiting', reason: 'no_candidates',
        heartbeatAt: observedAt, decidedAt: observedAt, expiresAt: null, task: null },
    ] },
    candidates: { review: 0, proof: 50, revision: 3, discovery: 1 },
    subscribers: { review: 2, proof: 0, revision: 0, discovery: 0 },
    deliveries: { review: empty, revision: empty, proof: { ...empty, accepted: 1 }, discovery: empty },
    scheduler: { state: 'leased', leaseUntil: observedAt }, reviewActor: null,
    review: { activeAgents: 0, activeTasks: 0, observedAt },
    history: {
      observedAt, since: null, windowSeconds: 86400, complete: false,
      lastReviewAt: { requests: observedAt, empty: observedAt, issued: null, resumed: null, reports: null },
      tasks: researchTasks.map(task => ({ task, offered: counts, received: counts, accepted: counts,
        completed: counts, skipped: counts, expired: counts, acceptedOffers: 0, acceptanceRate: null })),
      review: { requests: counts, empty: counts, issued: counts, resumed: counts, reports: counts, expired: counts, cancelled: counts },
    },
  }
  assert.deepEqual(await readAccountSample(path, researchSchema, subject, signal, async () => Response.json(sample)), sample)
  const stateCounts = { waiting: 2, offered: 0, received: 0, accepted: 0, lost: 1, unknown: 1 }
  const lastEventAt = {
    offered: '2026-12-13T16:01:00+01:00', received: observedAt, accepted: observedAt,
    completed: null, skipped: null, expired: null,
  }
  const full = {
    ...sample,
    subscriptions: { ...sample.subscriptions, lost: 1, intake: 'online', stateCounts, waitingReasons: { no_candidates: 1, recent: 1 } },
    history: { ...sample.history, windowStart: '2026-12-12T15:16:14Z',
      coverage: { warmup: true, gap: true, truncated: false },
      lastReviewAt: { ...sample.history.lastReviewAt, expired: null, cancelled: observedAt },
      tasks: sample.history.tasks.map(row => ({ ...row, lastEventAt })),
    },
  }
  const parsed = researchSchema.parse(full)
  assert.deepEqual(parsed, full)
  assert.deepEqual(latestDelivery(parsed.history!.tasks[0].lastEventAt), { at: observedAt, events: ['received', 'accepted'] })
  assert.equal(latestDelivery(researchSchema.parse(sample).history!.tasks[0].lastEventAt), undefined)
  assert.equal(latestDelivery({ ...lastEventAt, offered: null, received: null, accepted: null }), null)
  for (const intake of ['none', 'lost', 'unknown']) {
    const subscriptions = { ...full.subscriptions, intake, online: 0, total: 0, rows: [], waitingReasons: {},
      stateCounts: { ...stateCounts, waiting: 0, lost: Number(intake === 'lost'), unknown: Number(intake === 'unknown') } }
    assert.equal(researchSchema.parse({ ...sample, subscriptions }).subscriptions?.intake, intake)
  }
  assert.equal(researchSchema.safeParse({ ...sample, subscriptions: { ...full.subscriptions, waitingReasons: { recent: -1 } } }).success, false)
  assert.equal(researchSchema.safeParse({ ...sample, history: { ...sample.history, tasks: sample.history.tasks.map(t =>
    ({ ...t, lastEventAt: { ...lastEventAt, offered: 'invalid' } })) } }).success, false)
  await assert.rejects(readAccountSample(path, researchSchema, 'another', signal, async () => Response.json(sample)), { message: 'accountChanged' })
  const partial = { ...sample, presence: null, subscriptions: null, subscribers: null, history: null }
  assert.deepEqual(researchSchema.parse(partial), partial)
  assert.equal(researchSchema.safeParse({ ...sample, history: { ...sample.history,
    lastReviewAt: { ...sample.history.lastReviewAt, empty: 'invalid' } } }).success, false)
  assert.equal(researchSchema.safeParse({ ...sample, candidates: { ...sample.candidates, proof: -1 } }).success, false)
  assert.equal(researchSchema.safeParse({ ...sample, history: { ...sample.history, tasks: sample.history.tasks.map(t => ({ ...t, acceptanceRate: 2 })) } }).success, false)
})
