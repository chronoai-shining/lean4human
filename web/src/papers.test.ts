import test from 'node:test'
import assert from 'node:assert/strict'
import { countedPaperList, paperWorkDetail, paperWorks, activityList, activityReport, commentList, paperComment, paperDetail, paperList, paperRequest, personalPaperList, versionList, hasPublicProblem, ownerActions, paperHistoryDays, paperProgress, paperStages, roundProblemItems, type Paper, type PlanResult } from './papers.ts'
// The knowledge-graph model has no entry of its own in the npm test list; it runs with this file.
import { externalSource, publicRevision, unresolvedPoints } from './papers.ts'

const paper: Paper = {
  id: 'frozen-round', title: 'An example', status: 'changes-requested', pointCount: 1, isOwner: true,
  sourceSha256: 'e'.repeat(64), sourceUrl: 'https://example.org/v1', points: [],
}

test('owner actions follow round state while public visitors only read the plan and outcomes', () => {
  assert.deepEqual(ownerActions({ ...paper, status: 'pending' }), { withdraw: true, revise: false })
  assert.deepEqual(ownerActions({ ...paper, status: 'verified' }), { withdraw: true, revise: false })
  assert.deepEqual(ownerActions({ ...paper, status: 'verified', canWithdraw: false }), { withdraw: false, revise: false })
  assert.deepEqual(ownerActions({ ...paper, status: 'verified', canWithdraw: true }), { withdraw: true, revise: false })
  assert.deepEqual(ownerActions(paper), { withdraw: false, revise: true })
  assert.deepEqual(ownerActions({ ...paper, status: 'blocked' }), { withdraw: false, revise: true })
  for (const status of ['materializing', 'completed']) {
    assert.deepEqual(ownerActions({ ...paper, status }), { withdraw: false, revise: false })
  }
  for (const status of ['pending', 'verified', 'changes-requested', 'returned', 'withdrawn', 'blocked']) {
    assert.deepEqual(ownerActions({ ...paper, status, isOwner: false }), { withdraw: false, revise: false })
  }
})

test('paper progress reports the current phase for primary and branching round states', () => {
  assert.deepEqual(paperStages, ['review', 'execute', 'complete'])
  const cases = [
    ['pending', 'review', 'active'],
    ['adjudicating', 'review', 'attention'],
    ['changes-requested', 'review', 'attention'],
    ['verified', 'execute', 'active'],
    ['materializing', 'execute', 'active'],
    ['blocked', 'execute', 'attention'],
    ['completed', 'complete', 'success'],
    ['returned', null, 'attention'],
    ['withdrawn', null, 'neutral'],
    ['superseded', null, 'neutral'],
    ['accepted', null, 'neutral'],
  ] as const
  for (const [status, stage, tone] of cases) {
    assert.deepEqual(paperProgress(status), { status, stage, tone })
  }
})

test('new or unrecognized state codes cannot supply a phase or enable owner actions', () => {
  for (const status of ['in-review', '', '__proto__', 'constructor', 'toString']) {
    assert.deepEqual(paperProgress(status), { status: 'unknown', stage: null, tone: 'neutral' })
    assert.deepEqual(ownerActions({ ...paper, status }), { withdraw: false, revise: false })
  }
  assert.deepEqual(ownerActions({ ...paper, status: 'accepted' }), { withdraw: false, revise: false })
})

test('the history groups instants by UTC day and keeps untimed reports out of the chronology', () => {
  const history = {
    submittedAt: '2026-12-02T00:30:00+08:00',
    milestones: [
      { status: 'completed', at: '2026-12-02T16:00:00Z' },
      { status: 'verified', at: '2026-12-02T12:00:00Z' },
    ],
    review: { supports: 3, objections: 1, days: [
      { date: '2026-12-02', supports: 2, objections: 0 },
      { date: '2026-12-01', supports: 0, objections: 1 },
    ] },
  }
  const { days, undated } = paperHistoryDays(history)
  assert.deepEqual(days.map(day => day.date), ['2026-12-01', '2026-12-02'])
  assert.deepEqual(days[0].events, [{ status: 'submitted', at: history.submittedAt }])
  assert.deepEqual(days[1].events.map(event => event.status), ['verified', 'completed'])
  assert.deepEqual(days.map(day => day.review), [{ supports: 0, objections: 1 }, { supports: 2, objections: 0 }])
  assert.equal(undated, 1)
  const early = paperHistoryDays({ submittedAt: history.submittedAt, milestones: [], review: null })
  assert.equal(early.days.length, 1)
  assert.equal(early.days[0].review, undefined)
})

test('only site problem receipts from this round appear in inventory order, including partial execution', () => {
  const points = ['proposed', 'reuse', 'external', 'new', 'derived', 'uncertain'].map(locator => ({ locator }))
  const receipts: PlanResult[] = [
    { locator: 'new', kind: 'create', problemId: 'E6ED', publicationStage: 'queued' },
    { locator: 'external', kind: 'external', target: 'https://example.org/work' },
    { locator: 'reuse', kind: 'local', problemId: '48E4' },
    { locator: 'derived', kind: 'derived', target: 'new' },
    { locator: 'uncertain', kind: 'uncertain' },
  ]
  const results = new Map(receipts.map(receipt => [receipt.locator, receipt]))
  assert.deepEqual(roundProblemItems(points, results), [
    { number: 2, result: receipts[2] }, { number: 4, result: receipts[0] },
  ])
  assert.deepEqual(roundProblemItems(points, new Map()), [])
})

test('a new problem ID becomes a public link only with a ready receipt', () => {
  for (const publicationStage of [undefined, 'queued', 'provisioning', 'failed', 'deleted', 'future']) {
    assert.equal(hasPublicProblem({ locator: 'item', kind: 'create', problemId: 'E6ED', publicationStage }), false)
  }
  assert.equal(hasPublicProblem({ locator: 'item', kind: 'create', problemId: 'E6ED', publicationStage: 'ready' }), true)
  assert.equal(hasPublicProblem({ locator: 'item', kind: 'local', problemId: '48E4' }), true)
  assert.equal(hasPublicProblem({ locator: 'item', kind: 'create', publicationStage: 'ready' }), false)
})

test('a failed paper read rejects before state is replaced and the same read can recover', async t => {
  const path = '/api/v1/papers'
  const fetch = t.mock.method(globalThis, 'fetch')
  const read = () => paperRequest(path, null).then(paperList.parse)
  for (const body of ['<html>unavailable</html>', '{}', '{"papers":[null],"nextCursor":null}']) {
    fetch.mock.mockImplementationOnce(async () => new Response(body))
    await assert.rejects(read())
  }
  fetch.mock.mockImplementationOnce(async () => Response.json({ error: 'sign_in_required' }, { status: 401 }))
  await assert.rejects(read(), { message: 'sign_in_required' })
  fetch.mock.mockImplementationOnce(async () => Response.json({ papers: [], nextCursor: null }))
  assert.deepEqual(await read(), { papers: [], nextCursor: null })
  fetch.mock.mockImplementationOnce(async () => new Response(null, { status: 204 }))
  await paperRequest(path + '/withdraw', 'subject', { method: 'POST', body: '{}' })
})

test('summary, detail, versions and comments decode the fields read by their respective pages', () => {
  const summary = { id: 'current', title: 'A', status: 'new-status', pointCount: 1 }
  const page = { papers: [summary], nextCursor: 'next-page' }
  assert.deepEqual(paperList.parse(page), page)
  const personal = { ...page, credits: -1, pendingLimit: 2, governance: { restriction: 'normal', cases: [] } }
  assert.deepEqual(personalPaperList.parse(personal), personal)
  assert.equal(personalPaperList.safeParse({ ...personal, governance: { cases: [null] } }).success, false)

  const detail = { ...paper, blockedLocator: null, moderationReason: null,
    points: [{ locator: '§2', statement: 'x', quote: 'y', form: 'definition' }],
    history: { milestones: [], submittedAt: '2026-12-01T00:00:00Z', review: null } }
  assert.deepEqual(paperDetail.parse(detail), detail)
  const license = 'CC-BY-4.0'
  assert.deepEqual(paperDetail.parse({ ...detail, contentLicense: license }), { ...detail, contentLicense: license })
  assert.deepEqual(paperDetail.parse({ ...detail, contentLicense: null }), { ...detail, contentLicense: null })
  for (const invalid of [
    { points: null }, { points: [{}] }, { feedback: [{ coverage: 'A', checks: [null] }] },
    { history: { ...detail.history, review: { supports: 1, objections: 0, days: [{ date: 'bad', supports: 1, objections: 0 }] } } },
  ]) assert.equal(paperDetail.safeParse({ ...detail, ...invalid }).success, false)
  assert.equal(versionList.safeParse({ ...page, papers: [{ ...summary, contributor: {} }] }).success, false)
  assert.deepEqual(versionList.parse(page), page)
  const comment = { id: 'c', contributor: 'alias', message: 'text', createdAt: '2026-12-01T00:00:00Z', locator: null }
  assert.deepEqual(paperComment.parse(comment), comment)
  const licensedCorrection = { ...comment, contentLicense: license }
  assert.deepEqual(paperComment.parse(licensedCorrection), licensedCorrection)
  assert.deepEqual(commentList.parse({ comments: [comment, licensedCorrection], nextCursor: null }).comments,
    [comment, licensedCorrection])
  assert.deepEqual(commentList.parse({ comments: [comment], nextCursor: null }).comments, [comment])
  assert.equal(commentList.safeParse({ comments: [{ ...comment, message: {} }], nextCursor: null }).success, false)
})

test('account activity preserves original reports and rejects malformed nested records', () => {
  const round = { ...paper, createdAt: '2026-12-01T00:00:00Z', canReadPaper: true,
    submission: null, assignment: null, review: null, receipts: [] }
  assert.equal(activityList.parse({ papers: [round], nextCursor: null }).papers[0].id, round.id)
  assert.equal(activityList.safeParse({ papers: [{ ...round, receipts: [null] }], nextCursor: null }).success, false)
  const redacted = { id: 'private-round', balanceOnly: true, earnedCredit: true, creditedCorrection: true, missedAssignments: 0 }
  assert.deepEqual(activityList.parse({ papers: [redacted], nextCursor: null }).papers, [redacted])
  const original = { report: { extra: 'raw', checks: [{ extra: 3, disposition: { kind: 'local', target: 'L4H' } }] } }
  assert.deepEqual(activityReport.parse(original), original)
  assert.equal(activityReport.safeParse({ report: { checks: [null] } }).success, false)
})

test('public findings expose scientific results and the personal activity copy includes the caller’s role', () => {
  const finding = { locator: 'Thm 2', claim: 'Assumption omitted', evidence: 'Requires $x > 0$',
    status: 'confirmed', resolutionEvidence: 'The inventory applies it at $x = 0$.' }
  const stored = { ...finding, role: 'raised', raisedBy: 'private', resolvedBy: 'other' }
  assert.deepEqual(paperDetail.parse({ ...paper, findingResults: [stored] }).findingResults, [finding])
  const review = { approved: false, coverage: 'Appendix', objectionResponse: null, at: null,
    findings: [stored], materialOnly: false }
  const round = { ...paper, createdAt: '2026-12-01T00:00:00Z', canReadPaper: true,
    submission: null, assignment: null, review, receipts: [] }
  const [item] = activityList.parse({ papers: [round], nextCursor: null }).papers
  assert.ok(!item.balanceOnly)
  assert.deepEqual(item.review?.findings, [{ ...finding, role: 'raised' }])
  const invalid = { ...finding, status: 'unsupported' }
  assert.equal(paperDetail.safeParse({ ...paper, findingResults: [invalid] }).success, false)
})

test('public paper reads omit account credentials while private reads bind the current subject', async t => {
  const requests: RequestInit[] = []
  t.mock.method(globalThis, 'fetch', async (_path: string, options: RequestInit) => {
    requests.push(options)
    return Response.json({})
  })
  await paperRequest('/api/v1/papers', null)
  await paperRequest('/api/v1/account/papers', 'member')
  assert.deepEqual(requests.map(request => request.credentials), ['omit', 'same-origin'])
  assert.equal(new Headers(requests[0].headers).has('x-chrono-expected-subject'), false)
  assert.equal(new Headers(requests[1].headers).get('x-chrono-expected-subject'), 'member')
})

test('directory responses distinguish zero from missing evidence and missing counts', () => {
  const counts = { unproved: 0, proved: 1, disproved: 0, unknown: 2 }
  const work = { id: 'arxiv', title: 'Work', sourceUrl: null, identityConfirmed: false, roundCount: 0, problemCounts: counts }
  const list = { total: 1, works: [work], nextCursor: null }
  assert.deepEqual(paperWorks.parse(list), list)
  assert.equal(paperWorks.safeParse({ ...list, works: [{ ...work, problemCounts: { proved: 1 } }] }).success, false)
  assert.equal(countedPaperList.safeParse({ papers: [], nextCursor: null }).success, false)
  const statusCounts = { pending: 0, adjudicating: 0, 'changes-requested': 0, verified: 0, materializing: 0, completed: 0, blocked: 0 }
  assert.deepEqual(countedPaperList.parse({ papers: [], nextCursor: null, statusCounts }).statusCounts, statusCounts)
})

test('knowledge-graph fields decode when present and older replicas without them still parse', () => {
  const edgeCounts = { create: 0, local: 1, external: 10, derived: 4 }
  const summary = { id: 'round', title: 'A', status: 'completed', pointCount: 15, edgeCounts, contributor: 'abc12345def6789090ef', addressedCommentCount: 2 }
  assert.deepEqual(paperList.parse({ papers: [summary], nextCursor: null }).papers[0], summary)
  assert.equal(paperList.safeParse({ papers: [{ ...summary, edgeCounts: { ...edgeCounts, derived: -1 } }], nextCursor: null }).success, false)
  assert.equal(paperList.safeParse({ papers: [{ ...summary, edgeCounts: { create: 1 } }], nextCursor: null }).success, false)

  const counts = { unproved: 0, proved: 1, disproved: 0, unknown: 0 }
  const work = { id: 'arxiv.2401.01234', title: 'Work', sourceUrl: null, identityConfirmed: true, roundCount: 1, problemCounts: counts }
  const enriched = { ...work, edgeCounts, latestRoundId: 'round', contributor: 'abc12345def6789090ef', addressedCommentCount: 0 }
  assert.deepEqual(paperWorks.parse({ total: 1, works: [enriched], nextCursor: null }).works[0], enriched)
  const topology = { roundId: 'round', status: 'completed', contributor: 'abc12345def6789090ef', addressedCommentCount: 2, edges: [
    { locator: 'Thm 1', form: 'proved-in-source', kind: 'external', target: 'https://mathlib.example/thm1', externalEvidence: 'lean', leanDeclaration: 'Nat.foo' },
    { locator: 'Cor 1', form: 'proved-in-source', kind: 'derived', target: 'Thm 1' },
    { locator: 'Thm 2', form: 'conjecture', kind: 'local', problemId: 'L4H-A', problemTitle: 'T', problemStatus: 'proved' },
  ] }
  const detail = { work: enriched, problems: [], rounds: [summary], nextProblemCursor: null, nextRoundCursor: null }
  assert.deepEqual(paperWorkDetail.parse({ ...detail, topology }), { ...detail, topology })
  assert.deepEqual(paperWorkDetail.parse({ ...detail, work }), { ...detail, work })
  for (const edge of [{ ...topology.edges[0], kind: 'uncertain' }, { ...topology.edges[2], problemStatus: 'settled' }, { ...topology.edges[0], form: 'lemma' }]) {
    assert.equal(paperWorkDetail.safeParse({ ...detail, topology: { ...topology, edges: [edge] } }).success, false)
  }
})

test('paper links require matching evidence before labelling a named Lean declaration', () => {
  const link = { kind: 'external', reason: 'r', searchEvidence: 'e', target: 'https://example.org/target' }
  const point = { form: 'other', locator: 'I', quote: 'q', statement: 's' }
  const read = (fields: object) => paperDetail.parse({ ...paper, points: [{ ...point, disposition: { ...link, ...fields } }] }).points[0].disposition
  assert.deepEqual(externalSource(read({ externalEvidence: 'lean', leanDeclaration: 'Nat.foo' })), { type: 'lean', declaration: 'Nat.foo' })
  assert.deepEqual(externalSource(read({ externalEvidence: 'legacy-lean' })), { type: 'legacy-lean' })
  assert.deepEqual(externalSource(read({ externalEvidence: 'reference', leanDeclaration: 'Nat.foo' })), { type: 'reference' })
  assert.deepEqual(externalSource(read({ leanDeclaration: 'Nat.foo' })), { type: 'unknown' })
  assert.deepEqual(externalSource(read({ externalEvidence: 'lean' })), { type: 'unknown' })
})

test('a public revision follows the first version of this edition, including a newer review', () => {
  const current = { ...paper, isOwner: false, canProposeRevision: true, canComment: true }
  assert.equal(publicRevision(current, undefined), 'loading')
  assert.equal(publicRevision(current, null), 'unknown')
  assert.equal(publicRevision(current, current), 'current')
  assert.equal(publicRevision(current, { ...current, status: 'superseded' }), 'unknown')
  for (const status of ['pending', 'changes-requested', 'completed']) {
    const newer = { ...current, status, id: 'newer' }
    assert.equal(publicRevision(current, newer), 'newer')
  }
})

test('private returns and old author-only revisions retain their own workflow', () => {
  assert.equal(publicRevision(paper, paper), undefined)
  assert.equal(publicRevision({ ...paper, canComment: true, canProposeRevision: false }, paper), undefined)
  for (const status of ['returned', 'withdrawn', 'blocked', 'pending', 'adjudicating', 'superseded']) {
    assert.equal(publicRevision({ ...paper, status, canProposeRevision: true, canComment: true }, paper), undefined)
  }
})

test('unresolved points keep source numbers, labels and evidence even with no objections', () => {
  const point = { locator: 'A', statement: '', quote: '', form: 'other' as const }
  const disposition = { kind: 'uncertain' as const, reason: 'missing scope', searchEvidence: '' }
  assert.deepEqual(unresolvedPoints([point, { ...point, disposition, locatorLabel: 'B' },
    { ...point, disposition: { ...disposition, kind: 'external' } }, { ...point, disposition }]), [
    { number: 2, label: 'B', reason: 'missing scope' },
    { number: 4, label: 'A', reason: 'missing scope' },
  ])
  assert.deepEqual(unresolvedPoints([]), [])
})
