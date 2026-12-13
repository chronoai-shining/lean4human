import assert from 'node:assert/strict'
import { test } from 'node:test'
import { collect } from './source.ts'

const base = 'https://api.invalid'
const list = '/api/v1/problems?tag.status=proved&tag.status=disproved&limit=50'
const p = 'L4H-20261202-120000-ABCD-Test'
const q = 'L4H-20261201-120000-ABCD-Other'
const path = '/api/v1/problems/' + p
const digest = 'a'.repeat(64)
const high = 'f'.repeat(40)
const low = '1'.repeat(40)
const citation = { runId: '306', runAttempt: 2, pullRequestNumber: '4' }
const proof = { ...citation, proofSha: high, author: { login: 'omit' }, comment: 'omit' }
const first = { problemId: p, status: 'proved' }
const catalog = { problems: [first], nextBefore: null }
const detail = {
  problemId: p, repository: { id: '10' }, target: { digest },
  proofs: [proof], disproofs: [], nextProofBefore: null, nextDisproofBefore: null,
  acceptedSolution: { login: 'omit' },
}

function source(...pages: unknown[]) {
  const requests: string[] = []
  const request: typeof fetch = async (input, options) => {
    const url = new URL(String(input))
    assert.equal(url.origin, base)
    assert.equal(options?.redirect, 'error')
    assert.ok(options?.signal)
    requests.push(url.pathname + url.search)
    assert.ok(pages.length, 'unexpected request')
    const page = pages.shift()
    return page instanceof Response ? page : Response.json(page)
  }
  return { requests, request }
}

test('paginates solved problems and each verdict, projecting only public evidence', async () => {
  const disproof = { ...proof, proofSha: 'e'.repeat(40) }
  const mixed = { ...detail, disproofs: [disproof] }
  const { request, requests } = source(
    { ...catalog, nextBefore: p },
    { ...mixed, nextProofBefore: high, nextDisproofBefore: disproof.proofSha },
    { ...mixed, proofs: [{ ...proof, proofSha: low }], disproofs: [{ ...proof, proofSha: 'b'.repeat(40) }],
      nextDisproofBefore: 'b'.repeat(40) },
    { ...mixed, disproofs: [{ ...proof, proofSha: 'a'.repeat(64) }] },
    { problems: [{ problemId: q, status: 'disproved' }], nextBefore: null },
    { ...detail, problemId: q, repository: { id: '11' }, proofs: [], disproofs: [proof] },
  )
  const records: [string, unknown][] = []
  await collect(base, (id, data) => records.push([id, data]), new AbortController().signal, request)
  assert.deepEqual(requests, [
    list, path, path + '?proofBefore=' + high + '&disproofBefore=' + disproof.proofSha,
    path + '?disproofBefore=' + 'b'.repeat(40), list + '&before=' + p, '/api/v1/problems/' + q,
  ])
  const expected = (problemId: string, repositoryId: string, proofSha: string, verdict: string) => [
    ['lean4human', repositoryId, digest, proofSha].join(':'),
    { problemId, repositoryId, targetDigest: digest, proofSha, verdict, ...citation },
  ]
  assert.deepEqual(records, [
    expected(p, '10', high, 'proved'), expected(p, '10', disproof.proofSha, 'disproved'),
    expected(p, '10', low, 'proved'), expected(p, '10', 'b'.repeat(40), 'disproved'),
    expected(p, '10', 'a'.repeat(64), 'disproved'), expected(q, '11', high, 'disproved'),
  ])
})

test('replays stable ids for the ledger after an error, including a late SHA on an earlier page', async () => {
  const ids: string[] = []
  const run = (...pages: unknown[]) => collect(base, id => ids.push(id),
    new AbortController().signal, source(catalog, ...pages).request)
  const older = { ...detail, proofs: [{ ...proof, proofSha: low }] }
  await assert.rejects(run({ ...older, nextProofBefore: low }, new Response(null, { status: 503 })), AggregateError)
  await run({ ...detail, nextProofBefore: high }, older)
  assert.deepEqual(ids, [low, high, low].map(sha => 'lean4human:10:' + digest + ':' + sha))
})

test('rejects bad bindings, malformed receipts and invalid cursors, and still visits other problems', async () => {
  const { request } = source(
    { problems: [first, { problemId: q, status: 'proved' }], nextBefore: null },
    { ...detail, problemId: q }, { ...detail, problemId: q },
  )
  const ids: string[] = []
  await assert.rejects(collect(base, id => ids.push(id), new AbortController().signal, request), AggregateError)
  assert.deepEqual(ids, ['lean4human:10:' + digest + ':' + high])

  for (const invalid of [
    { ...detail, target: { digest: 'wrong' } },
    { ...detail, proofs: [{ ...proof, runId: 'not public metadata' }] },
    { ...detail, proofs: [{ ...proof, runAttempt: 0 }] },
    { ...detail, nextProofBefore: low },
    { ...detail, nextDisproofBefore: undefined },
  ]) {
    await assert.rejects(collect(base, id => ids.push(id), new AbortController().signal,
      source(catalog, invalid).request), AggregateError)
  }
  assert.equal(ids.length, 1)
})

test('stops cyclic pagination and honors cancellation', async () => {
  const repeat = { ...catalog, nextBefore: p }
  const { request, requests } = source(repeat, detail, repeat)
  await assert.rejects(collect(base, () => {}, new AbortController().signal, request))
  assert.deepEqual(requests, [list, path, list + '&before=' + p])
  const empty = source()
  await assert.rejects(collect(base, () => {}, AbortSignal.abort(), empty.request), { name: 'AbortError' })
  assert.equal(empty.requests.length, 0)
})
