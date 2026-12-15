import { reconnectReadDelay, subscribeJson, type OpenSocket } from './liveSnapshots.ts'
import { expectedSubjectHeader } from './account.ts'
import type { Locale } from './locale.ts'
import { CatalogError, isProblemTag, validLiterature, validProblemId, type Literature, type ProblemTag } from './problems.ts'

export type ProblemVote = { voteCount: number; voted: boolean }

export type HotProblem = ProblemVote & {
  literature?: Literature
  problemId: string
  title: string
  tags: ProblemTag[]
}

const problems = '/api/v1/problems'

function isProblemVote(value: Partial<ProblemVote> | null): value is ProblemVote {
  return Boolean(value && typeof value.voteCount === 'number' && Number.isSafeInteger(value.voteCount) && value.voteCount >= 0
    && typeof value.voted === 'boolean' && (!value.voted || value.voteCount > 0))
}

function isHotProblem(row: Partial<HotProblem> | null): row is HotProblem {
  return Boolean(row && typeof row.problemId === 'string' && validProblemId(row.problemId)
    && typeof row.title === 'string' && Array.isArray(row.tags)
    && row.tags.every(isProblemTag)
    && validLiterature(row.literature) && isProblemVote(row))
}

function voteReadOptions(subject: string | null, signal: AbortSignal): RequestInit {
  return {
    headers: { Accept: 'application/json', ...(subject === null ? {} : expectedSubjectHeader(subject)) },
    credentials: subject === null ? 'omit' : 'same-origin',
    cache: 'no-store',
    signal,
  }
}

function decodeHotProblems(data: unknown): HotProblem[] {
  if (typeof data !== 'object' || data === null || !('problems' in data)
    || !Array.isArray(data.problems) || !data.problems.every(isHotProblem)) {
    throw new Error('Unexpected hot problems response.')
  }
  return data.problems
}

export async function readHotProblems(
  locale: Locale, subject: string | null, signal: AbortSignal, request = fetch,
): Promise<{ problems: HotProblem[]; requiresSignIn: boolean }> {
  const url = problems + '/hot?' + new URLSearchParams({ locale })
  const read = (expectedSubject: string | null) => request(url, voteReadOptions(expectedSubject, signal))
  let response = await read(subject)
  const requiresSignIn = subject !== null && (response.status === 401 || response.status === 409)
  if (requiresSignIn) response = await read(null)
  if (!response.ok) throw new CatalogError(response.status)
  return { problems: decodeHotProblems(await response.json()), requiresSignIn }
}

export class ProblemVoteError extends CatalogError {
  readonly code: string | undefined

  constructor(status: number, code: string | undefined) {
    super(status)
    this.code = code
  }
}

function voteUrl(problemId: string) {
  if (!validProblemId(problemId)) throw new Error('Invalid problem ID.')
  return problems + '/' + encodeURIComponent(problemId) + '/vote'
}

async function voteError(response: Response) {
  const data = await response.json().catch(() => null)
  return new ProblemVoteError(response.status, typeof data?.error === 'string' ? data.error : undefined)
}

export async function readProblemVote(problemId: string, subject: string | null, signal: AbortSignal, request = fetch): Promise<ProblemVote> {
  const response = await request(voteUrl(problemId), voteReadOptions(subject, signal))
  if (!response.ok) throw await voteError(response)
  const data = await response.json()
  if (!isProblemVote(data)) throw new Error('Unexpected vote response.')
  return data
}

export async function voteForProblem(problemId: string, subject: string, signal: AbortSignal, request = fetch) {
  try {
    const response = await request(voteUrl(problemId), {
      method: 'PUT',
      credentials: 'same-origin',
      headers: { Accept: 'application/json', ...expectedSubjectHeader(subject) },
      cache: 'no-store',
      signal,
    })
    if (response.status !== 204) throw await voteError(response)
  } catch (error) {
    const uncertain = error instanceof TypeError ||
      (error instanceof ProblemVoteError && [502, 503, 504].includes(error.status))
    if (signal.aborted || !uncertain) throw error
    // A transport failure can follow a committed ballot. Never replay the write.
    const current = await readProblemVote(problemId, subject, signal, request)
    if (signal.aborted || !current.voted) throw error
    return current
  }
}

// The stream owns the public ranking. Only an account-bound HTTP read or the
// current user's PUT receipt can confirm a personal ballot.
export function watchHotProblems(
  locale: Locale, subject: string | null,
  publish: (result: Awaited<ReturnType<typeof readHotProblems>>) => void,
  failed: () => void, request = fetch, open?: OpenSocket,
) {
  let stopped = false
  let streaming = false
  let pending: AbortController | undefined
  let timer: ReturnType<typeof setTimeout>
  let retryLimit = 1000
  let rows: HotProblem[] = []
  let accountRows: Map<string, ProblemVote> | undefined
  let requiresSignIn = false

  function display() {
    if (subject === null || requiresSignIn) {
      publish({ problems: rows, requiresSignIn })
    } else if (accountRows) {
      const votes = accountRows
      const problems = rows.map(row => {
        const personal = votes.get(row.problemId)
        return personal ? { ...row, voteCount: Math.max(row.voteCount, personal.voteCount), voted: personal.voted } : row
      })
      // Keep the producer's order for ties. A private read can see newer counts.
      problems.sort((a, b) => b.voteCount - a.voteCount)
      publish({ problems, requiresSignIn })
    }
  }

  function schedule(delay: number) {
    clearTimeout(timer)
    timer = setTimeout(refresh, delay)
  }

  async function refresh() {
    if (stopped) return
    clearTimeout(timer)
    pending?.abort()
    const current = new AbortController()
    pending = current
    const before = rows
    let delay = 540_000 + Math.random() * 120_000
    try {
      const result = await readHotProblems(locale, subject, current.signal, request)
      if (current.signal.aborted) return
      retryLimit = 1000
      requiresSignIn = result.requiresSignIn
      if (subject !== null) {
        const votes = new Map<string, ProblemVote>(result.problems.map(row => [row.problemId, row]))
        // Another replica may serve a different Top 20. A missing row cannot
        // revoke a ballot already confirmed for a problem still on screen.
        if (!requiresSignIn) {
          for (const row of rows) {
            const previous = accountRows?.get(row.problemId)
            if (!votes.has(row.problemId) && previous?.voted) votes.set(row.problemId, previous)
          }
        }
        accountRows = votes
      }
      // A concurrent frame may have added or removed problems while HTTP ran.
      if (!streaming && rows === before) rows = result.problems
      display()
    } catch {
      if (!current.signal.aborted) {
        failed()
        delay = retryLimit * (0.5 + Math.random() / 2)
        retryLimit = Math.min(retryLimit * 2, 60_000)
      }
    } finally {
      if (pending === current) {
        pending = undefined
        if (!stopped && (subject !== null || !streaming)) schedule(delay)
      }
    }
  }

  function lost() {
    if (!streaming) return
    streaming = false
    if (!pending) schedule(reconnectReadDelay())
  }

  // A visitor can see a public frame while the browser is still checking the
  // session. Only a confirmed account needs HTTP to personalize that frame.
  if (subject === null) schedule(reconnectReadDelay())
  else void refresh()
  const unsubscribe = subscribeJson(problems + '/hot/live?' + new URLSearchParams({ locale }), data => {
    if (typeof data === 'object' && data !== null && 'type' in data && data.type === 'unavailable') {
      lost()
      return
    }
    const next = decodeHotProblems(data)
    if (next.some(row => row.voted)) throw new Error('Unexpected personal ballot in public hot problems.')
    rows = next
    streaming = true
    if (subject === null) {
      retryLimit = 1000
      clearTimeout(timer)
      pending?.abort()
      pending = undefined
    }
    display()
  }, lost, open)
  return {
    refresh,
    confirmVote(problemId: string) {
      const row = rows.find(row => row.problemId === problemId)
      if (row && accountRows && !stopped && !requiresSignIn) {
        accountRows.set(problemId, { voteCount: Math.max(1, row.voteCount, accountRows.get(problemId)?.voteCount ?? 0), voted: true })
        display()
      }
    },
    stop() {
      stopped = true
      pending?.abort()
      clearTimeout(timer)
      unsubscribe()
    },
  }
}
