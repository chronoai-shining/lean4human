import { z } from 'zod'
import { pageHref, type Locale } from './locale.ts'
import { paperHref } from './paperRoutes.ts'
import { problemHref, validProblemId } from './problems.ts'
import { decimalId, honorCategory, validFormFlag, proofProblemId, proofSha, proofTotals, proofVerdict, receiptTime, type HonorCategory } from './leaderboard.ts'

import type { AgentService } from './config'

export function cliServicePrompt(copy: Record<string, string>, origin: string, service?: AgentService, personalPapers = false): string | null {
  if (new URL(origin).protocol !== 'https:') return null
  let goal = copy.cliPublic
  if (service?.catalogSlug) goal = copy.cliCatalog
  else if (service) goal = personalPapers ? copy.cliPapers : copy.cliShared
  const values: Record<string, string> = { origin, id: service?.id ?? '', slug: service?.catalogSlug ?? '' }
  return goal.replace(/\{(origin|id|slug)\}/g, (_, key: string) => values[key])
}

export type BrowserSession = {
  enabled: boolean
  hostedNyxID?: boolean
  user: { subject: string; name: string | null } | null
}

type BrowserAccountState = {
  session: BrowserSession | null
  displayIdentity?: string
}

export function updateBrowserAccount(
  previous: BrowserAccountState, result: BrowserSession | 'unavailable' | 'changed',
): BrowserAccountState {
  if (result === 'unavailable') return { ...previous, session: null }
  if (result === 'changed') return { session: null }
  return {
    session: result,
    displayIdentity: result.user?.name?.trim() || result.user?.subject,
  }
}

export const accountChannelName = 'chrono-app:account'

export function expectedSubjectHeader(subject: string) {
  return { 'X-Chrono-Expected-Subject': encodeURIComponent(subject) }
}

export async function readAccountSample<T>(path: string, schema: z.ZodType<T>, subject: string, signal: AbortSignal, request: typeof fetch = fetch) {
  const response = await request(path, {
    credentials: 'same-origin', cache: 'no-store', signal,
    headers: { Accept: 'application/json', ...expectedSubjectHeader(subject) },
  })
  if (!response.ok) {
    const errors: Record<number, string> = { 401: 'signedOut', 403: 'denied', 409: 'accountChanged' }
    throw new Error(errors[response.status] ?? 'unavailable')
  }
  const data = schema.parse(await response.json())
  if (data && typeof data === 'object' && 'subject' in data && data.subject !== subject) throw new Error('accountChanged')
  return data
}

export function signInHref(locale: string, returnTo?: 'agent-activity'): string {
  const params = new URLSearchParams({ lang: locale })
  if (returnTo) params.set('returnTo', returnTo)
  return '/api/auth/nyxid/login?' + params
}

export function authNotice(marker: string | null): string {
  switch (marker) {
    case 'serviceSignIn':
    case 'serviceUnavailable':
    case 'cancelled':
    case 'failed':
    case 'unavailable': return marker
    default: return ''
  }
}

export async function requestSession(
  action: 'session' | 'logout', signal?: AbortSignal, request: typeof fetch = fetch, expectedSubject?: string,
): Promise<BrowserSession> {
  const response = await request('/api/auth/nyxid/' + action, {
    method: action === 'logout' ? 'POST' : 'GET', credentials: 'same-origin',
    headers: { Accept: 'application/json', ...(expectedSubject === undefined ? {} : expectedSubjectHeader(expectedSubject)) },
    cache: 'no-store', signal,
  })
  if (!response.ok) throw new Error('The session API returned HTTP ' + response.status + '.')
  const data = await response.json()
  if (typeof data?.enabled !== 'boolean') throw new Error('Unexpected session response.')
  const provider = data.hostedNyxID === true ? { hostedNyxID: true } : {}
  if (data.user === null) return { ...provider, enabled: data.enabled, user: null }
  if (action !== 'session' || !data.enabled || typeof data.user?.subject !== 'string' ||
      !data.user.subject || !(data.user.name === null || typeof data.user.name === 'string')) {
    throw new Error('Unexpected session response.')
  }
  return { ...provider, enabled: true, user: { subject: data.user.subject, name: data.user.name } }
}

export type GitHubAccountStatus = {
  enabled: boolean
  identity: { githubId: string; login: string } | null
  delegation: 'none' | 'temporary' | 'renewable' | 'expired' | 'unavailable'
  renewRequested: boolean
  accessExpiresAt: number | null
  refreshExpiresAt: number | null
}

export function githubNotice(marker: string | null): string {
  switch (marker) {
    case 'cancelled': return 'githubCancelled'
    case 'conflict': return 'githubConflict'
    case 'failed': return 'githubFailed'
    case 'unavailable': return 'githubUnavailable'
    default: return ''
  }
}

export type GitHubGrantChoice = 'none' | 'temporary' | 'renewable'
type GitHubAccountOptions = { signal?: AbortSignal; locale?: string; delegation?: GitHubGrantChoice; request?: typeof fetch }

export function requestGitHubAccount(action: 'status', subject: string, options?: GitHubAccountOptions): Promise<GitHubAccountStatus>
export function requestGitHubAccount(action: 'start', subject: string, options?: GitHubAccountOptions): Promise<string>
export function requestGitHubAccount(action: 'unlink' | 'stop', subject: string, options?: GitHubAccountOptions): Promise<void>
export async function requestGitHubAccount(
  action: 'status' | 'start' | 'unlink' | 'stop', subject: string, { signal, locale, delegation, request = fetch }: GitHubAccountOptions = {},
): Promise<GitHubAccountStatus | string | void> {
  let endpoint = action === 'stop' ? 'delegation' : 'identity'
  if (action === 'start') {
    const params = new URLSearchParams({ lang: locale ?? '' })
    if (delegation === 'temporary' || delegation === 'renewable') params.set('delegate', 'true')
    if (delegation === 'renewable') params.set('renew', 'true')
    endpoint = 'start?' + params
  }
  const response = await request('/api/auth/github/' + endpoint, {
    method: action === 'status' ? 'GET' : action === 'start' ? 'POST' : 'DELETE',
    credentials: 'same-origin',
    headers: { Accept: 'application/json', ...expectedSubjectHeader(subject) },
    cache: 'no-store',
    signal,
  })
  if (!response.ok) {
    if (response.status === 401 && (await response.json()).error === 'reauthentication_required') {
      throw new Error('reauthentication_required')
    }
    throw new Error('The GitHub account API returned HTTP ' + response.status + '.')
  }
  if (action === 'unlink' || action === 'stop') {
    if (response.status !== 204) throw new Error('GitHub account change was not confirmed.')
    return
  }
  const data = await response.json()
  if (action === 'start') {
    if (typeof data?.authorizeUrl !== 'string') throw new Error('Missing GitHub authorization URL.')
    const url = new URL(data.authorizeUrl)
    if (url.origin !== 'https://github.com' || url.pathname !== '/login/oauth/authorize' || url.username || url.password) {
      throw new Error('Unexpected GitHub authorization URL.')
    }
    return url.href
  }
  if (typeof data?.enabled !== 'boolean' || typeof data.renewRequested !== 'boolean'
    || !['none', 'temporary', 'renewable', 'expired', 'unavailable'].includes(data.delegation)
    || ![data.accessExpiresAt, data.refreshExpiresAt].every(t => t === null || (Number.isSafeInteger(t) && t > 0 && t <= 8640000000000))) {
    throw new Error('Unexpected GitHub account response.')
  }
  const { enabled, renewRequested, accessExpiresAt, refreshExpiresAt } = data
  const status = { enabled, delegation: data.delegation, renewRequested, accessExpiresAt, refreshExpiresAt }
  if (data.identity === null) return { ...status, identity: null }
  const { githubId, login } = data.identity ?? {}
  if (typeof githubId !== 'string' || !/^[1-9][0-9]*$/.test(githubId) || typeof login !== 'string' || !login) {
    throw new Error('Unexpected GitHub identity.')
  }
  return { ...status, identity: { githubId, login } }
}

export type ProofContribution = {
  problemId: string
  problemTitle: string
  firstAccepted?: boolean
  verdict?: 'proved' | 'disproved'
  category?: HonorCategory
  otherSourceForm?: boolean
  repositoryId: string
  pullRequestNumber: string
  proofSha: string
  pullRequestUrl: string
  pullRequestCreatedAt?: string | null
  commitUrl: string
  runUrl: string
}

export type ContributionPage = {
  githubId: string
  contributions: ProofContribution[]
  nextCursor: string | null
}

const contributionId = /^[1-9][0-9]{0,19}$/
const githubRun = /^https:\/\/github\.com\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\/actions\/runs\/[1-9][0-9]*\/attempts\/[1-9][0-9]*$/

function isContribution(row: Partial<ProofContribution> | null): row is ProofContribution {
  if (!row ||
      typeof row.problemId !== 'string' || !validProblemId(row.problemId) ||
      typeof row.problemTitle !== 'string' || !row.problemTitle ||
      (row.firstAccepted !== undefined && typeof row.firstAccepted !== 'boolean') ||
      (row.verdict !== undefined && !proofVerdict.safeParse(row.verdict).success) ||
      (row.category !== undefined && !honorCategory.safeParse(row.category).success) ||
      (row.otherSourceForm !== undefined && typeof row.otherSourceForm !== 'boolean') || !validFormFlag(row) ||
      typeof row.repositoryId !== 'string' || !contributionId.test(row.repositoryId) ||
      typeof row.pullRequestNumber !== 'string' || !contributionId.test(row.pullRequestNumber) ||
      typeof row.proofSha !== 'string' || !/^[0-9a-f]{40}([0-9a-f]{24})?$/.test(row.proofSha) ||
      typeof row.runUrl !== 'string' || !githubRun.test(row.runUrl)) return false
  const repository = row.runUrl.split('/').slice(0, 5).join('/')
  return row.pullRequestUrl === repository + '/pull/' + row.pullRequestNumber &&
    row.commitUrl === repository + '/commit/' + row.proofSha
}

export async function readContributions(
  subject: string, githubId: string,
  { locale, cursor, signal, request = fetch }: { locale: Locale; cursor?: string; signal?: AbortSignal; request?: typeof fetch },
): Promise<ContributionPage> {
  const query = new URLSearchParams({ locale })
  if (cursor !== undefined) query.set('cursor', cursor)
  const response = await request('/api/v1/account/contributions?' + query, {
    credentials: 'same-origin', cache: 'no-store', signal,
    headers: { Accept: 'application/json', ...expectedSubjectHeader(subject) },
  })
  if (response.status === 409) throw new Error('github_binding_changed')
  if (!response.ok) throw new Error('The contributions API returned HTTP ' + response.status + '.')
  const data = await response.json()
  if (data?.githubId !== undefined && data.githubId !== githubId) throw new Error('github_binding_changed')
  if (data?.githubId !== githubId || !Array.isArray(data.contributions) ||
      !data.contributions.every(isContribution) ||
      !(data.nextCursor === null || (typeof data.nextCursor === 'string' &&
        /^[1-9][0-9]{0,19}:[1-9][0-9]{0,19}$/.test(data.nextCursor)))) {
    throw new Error('Unexpected contribution response.')
  }
  return data
}

export type MilestoneVisibility = 'public_named' | 'public_pseudonymous' | 'private_only'
export const ALL_MILESTONE_KINDS = [
  { kind: 'first_verified_proof', visibility: 'public_named' },
  { kind: 'first_accepted_solution', visibility: 'public_named' },
  { kind: 'first_open_resolution', visibility: 'public_named' },
  { kind: 'first_formalization', visibility: 'public_named' },
  { kind: 'first_accepted_paper', visibility: 'public_pseudonymous' },
  { kind: 'first_credited_correction', visibility: 'public_pseudonymous' },
  { kind: 'first_independent_review', visibility: 'private_only' },
  { kind: 'first_confirmed_objection', visibility: 'private_only' },
] as const satisfies readonly { kind: string; visibility: MilestoneVisibility }[]
export type MilestoneKind = typeof ALL_MILESTONE_KINDS[number]['kind']

const count = z.number().int().nonnegative()
const latestEvidence = z.object({
  repositoryId: decimalId,
  problemId: proofProblemId.optional(),
  pullRequestNumber: decimalId,
  proofSha,
  verdict: proofVerdict,
  verifiedAt: receiptTime,
})
const proofHonors = proofTotals.safeExtend({
  linked: z.boolean(),
  githubId: decimalId.optional(),
  verifiedPullRequests: count,
  latestEvidence: latestEvidence.optional(),
}).refine(({ linked, githubId }) => linked || githubId === undefined)
const honorRestriction = z.object({
  status: z.enum(['normal', 'downgraded', 'banned']),
  reason: z.string().optional(),
  until: receiptTime.optional(),
})
// The receipt behind one personal paper honor: a round the caller may read, or
// the private activity view when the round is restricted.
const paperLatestEvidence = z.object({
  targetKind: z.enum(['paper_round', 'paper_activity']),
  roundId: z.string().min(1),
  role: z.enum(['curator', 'corrector', 'reviewer', 'objector']),
  title: z.string().optional(),
  locator: z.string().optional(),
  at: receiptTime.optional(),
})
const chartedEdges = z.object({ create: count, local: count, external: count, derived: count })
const paperHonors = z.object({
  latestEvidence: paperLatestEvidence.optional(),
  chartedEdges: chartedEdges.optional(),
  submittedRounds: count,
  acceptedRounds: count,
  creditedCorrections: count,
  independentReviews: count,
  confirmedObjections: count,
  activeAssignments: count,
  nextAssignmentExpiresAt: receiptTime.optional(),
  credits: z.number().int(),
  pendingLimit: count,
  restriction: honorRestriction,
  activeCases: count,
  openAppeals: count,
})
const honorEvidenceRef = z.object({
  targetKind: z.enum(['problem', 'paper_round', 'paper_activity']),
  targetId: z.string().min(1),
  title: z.string().optional(),
  pullRequestNumber: decimalId.optional(),
  proofSha: proofSha.optional(),
  verdict: proofVerdict.optional(),
  locator: z.string().optional(),
})
const honorMilestone = z.object({
  kind: z.enum(ALL_MILESTONE_KINDS.map(({ kind }) => kind)),
  visibility: z.enum(['public_named', 'public_pseudonymous', 'private_only']),
  at: receiptTime.nullable(),
  evidence: honorEvidenceRef.optional(),
}).refine(({ kind, visibility }) => ALL_MILESTONE_KINDS.some(item => item.kind === kind && item.visibility === visibility))
const accountHonors = z.object({
  proofs: proofHonors,
  papers: paperHonors,
  milestones: z.array(honorMilestone)
    .refine(rows => new Set(rows.map(({ kind }) => kind)).size === rows.length),
})

export type LatestEvidence = z.infer<typeof latestEvidence>
export type ProofHonors = z.infer<typeof proofHonors>
export type HonorRestriction = z.infer<typeof honorRestriction>
export type PaperHonors = z.infer<typeof paperHonors>
export type HonorMilestone = z.infer<typeof honorMilestone>
export type HonorEvidenceRef = z.infer<typeof honorEvidenceRef>
export type PaperLatestEvidence = z.infer<typeof paperLatestEvidence>
export type AccountHonors = z.infer<typeof accountHonors>

const roundId = /^[\da-f]{24}$/i
const activityHref = (locale: Locale) => pageHref(locale, 'account/agent-activity')

// One click from a personal honor to its receipt. A private-only milestone
// always opens the private activity view; an identifier the page routes
// cannot address yields no link rather than a broken one.
export function honorEvidenceHref(
  locale: Locale, evidence: Pick<HonorEvidenceRef, 'targetKind' | 'targetId' | 'verdict'>,
  visibility?: MilestoneVisibility,
): string | null {
  if (visibility === 'private_only' || evidence.targetKind === 'paper_activity') return activityHref(locale)
  if (evidence.targetKind === 'problem') {
    if (!validProblemId(evidence.targetId)) return null
    const section = evidence.verdict === 'disproved' ? '#disproofs' : evidence.verdict === 'proved' ? '#proofs' : ''
    return problemHref(locale, evidence.targetId) + section
  }
  return roundId.test(evidence.targetId) ? paperHref(locale, { id: evidence.targetId.toLowerCase() }) : null
}

// Reviewers and objectors stay anonymous on public pages, so their latest
// receipt opens the private activity view.
export function paperEvidenceHref(locale: Locale, evidence: PaperLatestEvidence): string | null {
  if (evidence.role === 'reviewer' || evidence.role === 'objector') return activityHref(locale)
  return honorEvidenceHref(locale, { targetKind: evidence.targetKind, targetId: evidence.roundId })
}
export type AccountHonorsResult =
  | { status: 'ok'; honors: AccountHonors }
  | { status: 'signed_out' }
  | { status: 'changed' }
  | { status: 'error' }

export async function readAccountHonors(signal?: AbortSignal, expectedSubject?: string): Promise<AccountHonorsResult> {
  try {
    const response = await fetch('/api/v1/account/honors', {
      credentials: 'same-origin', cache: 'no-store', signal,
      headers: { Accept: 'application/json', ...(expectedSubject === undefined ? {} : expectedSubjectHeader(expectedSubject)) },
    })
    if (response.status === 401) return { status: 'signed_out' }
    if (response.status === 409) return { status: 'changed' }
    if (!response.ok) return { status: 'error' }
    const result = accountHonors.safeParse(await response.json())
    return result.success ? { status: 'ok', honors: result.data } : { status: 'error' }
  } catch {
    return { status: 'error' }
  }
}

const disclosureReceipt = z.object({
  id: z.uuidv4(),
  revision: z.number().int().positive(),
  area: z.string().min(1),
  reference: z.string().min(1),
  agents: z.array(z.object({ tool: z.string(), model: z.string(), role: z.string() })).min(1),
})

export type DisclosureReceipt = z.infer<typeof disclosureReceipt>

export async function readDisclosure(
  id: string, subject: string, signal?: AbortSignal, request: typeof fetch = fetch,
): Promise<DisclosureReceipt> {
  const response = await request('/api/v1/account/agent-disclosures/' + z.uuidv4().parse(id), {
    method: 'GET',
    headers: { Accept: 'application/json', ...expectedSubjectHeader(subject) },
    credentials: 'same-origin', cache: 'no-store', signal,
  })
  if (!response.ok) throw new Error((await response.json().catch(() => null))?.error ?? String(response.status))
  const receipt = disclosureReceipt.parse(await response.json())
  if (receipt.id !== id) throw new Error('unexpected_receipt')
  return receipt
}
