type Append = (id: string, data: unknown) => void
type Get = (path: string) => Promise<Record<string, unknown>>
type Cursor = string | null | undefined

const catalog = '/api/v1/problems'
const problemIdPattern = /^L4H-[A-Za-z0-9-]{1,96}$/
const identifier = /^[1-9][0-9]{0,19}$/
const commit = /^[0-9a-f]{40}(?:[0-9a-f]{24})?$/

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw Error('invalid object')
  return value as Record<string, unknown>
}

function field(value: unknown, pattern: RegExp): string {
  if (typeof value !== 'string' || !pattern.test(value)) throw Error('invalid public field')
  return value
}

// Both APIs return the last key as the exclusive upper bound of the next page.
function cursor(next: unknown, previous: Cursor, last: unknown): string | null {
  if (next === null) return null
  if (typeof next !== 'string' || next !== last || (previous && next >= previous)) {
    throw Error('invalid pagination cursor')
  }
  return next
}

async function receipts(problemId: string, get: Get, append: Append) {
  let proof: Cursor
  let disproof: Cursor
  let binding: string | undefined
  do {
    const query = new URLSearchParams()
    if (proof) query.set('proofBefore', proof)
    if (disproof) query.set('disproofBefore', disproof)
    const page = await get(catalog + '/' + problemId + (query.size ? '?' + query : ''))
    const repositoryId = field(record(page.repository).id, identifier)
    const targetDigest = field(record(page.target).digest, /^[0-9a-f]{64}$/)
    const prefix = ['lean4human', repositoryId, targetDigest].join(':')
    if (problemId !== page.problemId || (binding && binding !== prefix)) {
      throw Error('problem binding changed')
    }
    binding = prefix

    // An exhausted side returns its first page again when its cursor is omitted.
    const batch = []
    for (const [verdict, rows, before, next] of [
      ['proved', page.proofs, proof, page.nextProofBefore],
      ['disproved', page.disproofs, disproof, page.nextDisproofBefore],
    ] as const) {
      if (before === null) continue
      if (!Array.isArray(rows)) throw Error('invalid receipt list')
      let last: string | undefined
      for (const item of rows) {
        const row = record(item)
        const proofSha = field(row.proofSha, commit)
        const runId = field(row.runId, identifier)
        const pullRequestNumber = field(row.pullRequestNumber, identifier)
        const runAttempt = row.runAttempt
        if (typeof runAttempt !== 'number' || !Number.isSafeInteger(runAttempt) || runAttempt < 1) {
          throw Error('invalid run attempt')
        }
        if ((last && proofSha >= last) || (before && proofSha >= before)) throw Error('invalid receipt order')
        last = proofSha
        batch.push({ problemId, repositoryId, targetDigest, proofSha, verdict, runId, runAttempt, pullRequestNumber })
      }
      const after = cursor(next, before, last)
      if (verdict === 'proved') proof = after
      else disproof = after
    }
    for (const row of batch) append(prefix + ':' + row.proofSha, row)
  } while (proof || disproof)
}

// Catalog IDs and commit hashes are not arrival times. Each sweep revisits all
// resolved problems and lets the durable ledger deduplicate exact replays.
export async function collect(baseUrl: string, append: Append, signal: AbortSignal, request = fetch) {
  const get: Get = async path => {
    signal.throwIfAborted()
    const response = await request(new URL(path, baseUrl), {
      redirect: 'error', signal: AbortSignal.any([signal, AbortSignal.timeout(30_000)]),
    })
    if (!response.ok) {
      await response.body?.cancel()
      throw Error('catalog HTTP ' + response.status)
    }
    const page = record(await response.json())
    signal.throwIfAborted()
    return page
  }

  const errors = []
  let before: Cursor
  do {
    const query = '?tag.status=proved&tag.status=disproved&limit=50'
    const page = await get(catalog + query + (before ? '&before=' + before : ''))
    if (!Array.isArray(page.problems)) throw Error('invalid problem list')
    const next = cursor(page.nextBefore, before, page.problems.at(-1)?.problemId)
    for (const row of page.problems) {
      try {
        const problem = record(row)
        const id = field(problem.problemId, problemIdPattern)
        if (problem.status !== 'proved' && problem.status !== 'disproved') throw Error('unsolved problem')
        await receipts(id, get, append)
      } catch (error) {
        signal.throwIfAborted()
        errors.push(error)
      }
    }
    before = next === null ? null : field(next, problemIdPattern)
  } while (before)
  if (errors.length) throw new AggregateError(errors, errors.length + ' problems failed to import')
}
