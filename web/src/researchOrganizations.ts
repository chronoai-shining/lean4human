import { z } from 'zod'
import { expectedSubjectHeader, readAccountSample } from './account.ts'
import { proofProblemId, proofVerdict, publicProofAuthor, receiptTime } from './leaderboard.ts'

const accountPath = '/api/v1/account/research-affiliation'
const publicPath = '/api/v1/research-organizations/'
const count = z.int().nonnegative()
const publicId = z.string().regex(/^[a-f0-9]{24}$/)
const text = z.string().trim().min(1)
const organization = z.object({
  id: text, name: text, role: z.enum(['admin', 'member', 'viewer']),
  publicId: publicId.nullable(), published: z.boolean(), listed: z.boolean(), version: count,
})
const affiliation = z.object({
  version: count, organizationId: text.nullable(), organizationName: text.nullable(),
  share: z.boolean(), hasShared: z.boolean(), githubLinked: z.boolean(),
  organizationsUnavailable: z.boolean(), organizations: z.array(organization),
})
export type Affiliation = z.infer<typeof affiliation>
type Change = Pick<Affiliation, 'organizationId' | 'version' | 'share'> & { revokeHistory: boolean }
type Publication = Pick<z.infer<typeof organization>, 'id' | 'published' | 'listed' | 'version'>

export function readAffiliation(subject: string, signal: AbortSignal) {
  return readAccountSample(accountPath, affiliation, subject, signal)
}

export function affiliationChange(current: Affiliation, organizationId: string | null): Change {
  return { version: current.version, organizationId, revokeHistory: false,
    share: Boolean(organizationId && current.organizationId === organizationId && current.share) }
}

export async function saveOrganizationSettings(subject: string, change: Change | Publication, signal: AbortSignal) {
  const path = 'id' in change ? '/api/v1/account/research-organizations/' + encodeURIComponent(change.id) : accountPath
  const payload = 'id' in change ? { version: change.version, published: change.published, listed: change.listed } : change
  const response = await fetch(path, {
    method: 'PUT', signal, credentials: 'same-origin', cache: 'no-store',
    headers: { 'Content-Type': 'application/json', ...expectedSubjectHeader(subject) },
    body: JSON.stringify(payload),
  })
  if (response.status !== 204) {
    const errors: Record<number, string> = { 401: 'signedOut', 403: 'denied', 409: 'conflict' }
    throw new Error(errors[response.status] ?? 'saveFailed')
  }
}

const ranked = z.strictObject({
  id: publicId, name: text, rank: count.positive(), count: count.positive(), contributors: count.positive(),
})
const board = z.strictObject({
  updatedAt: receiptTime, formalizations: z.array(ranked), openResolutions: z.array(ranked),
})
const contribution = z.strictObject({
  ...publicProofAuthor.shape, problemId: proofProblemId, title: text, titleZh: z.string().nullish(), titleEn: z.string().nullish(),
  verifiedAt: receiptTime, category: z.enum(['formalizations', 'openResolutions', 'other']), verdict: proofVerdict,
})
const profile = z.strictObject({
  id: publicId, name: text, total: count, contributors: count, formalizations: count, openResolutions: count,
  entries: z.array(contribution), nextOffset: count.nullable(),
}).refine(page => page.formalizations + page.openResolutions <= page.total && page.contributors <= page.total)
export type OrganizationBoard = z.infer<typeof board>
export type Organization = z.infer<typeof profile>

function readPublic(path: string, signal: AbortSignal) {
  return fetch(publicPath + path, { signal, credentials: 'omit', cache: 'no-store', headers: { Accept: 'application/json' } })
}

export async function readOrganizationBoard(signal: AbortSignal) {
  const response = await readPublic('leaderboard', signal)
  if (!response.ok) throw new Error('unavailable')
  return board.parse(await response.json())
}

export async function readOrganization(id: string, offset: number, signal: AbortSignal) {
  if (!publicId.safeParse(id).success) return null
  const response = await readPublic(id + '?offset=' + offset, signal)
  if (response.status === 404) return null
  if (!response.ok) throw new Error('unavailable')
  const result = profile.parse(await response.json())
  if (result.id !== id || (result.nextOffset !== null && result.nextOffset <= offset)) throw new Error('invalidPage')
  return result
}
