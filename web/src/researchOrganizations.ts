import { z } from 'zod'
import { expectedSubjectHeader, readAccountSample } from './account.ts'
import { proofProblemId, proofVerdict, publicProofAuthor, receiptTime } from './leaderboard.ts'

const accountPath = '/api/v1/account/research-affiliation'
const publicPath = '/api/v1/research-organizations'
const count = z.int().nonnegative()
const publicId = z.string().regex(/^[a-f0-9]{24}$/)
const text = z.string().trim().min(1)
const unsafeText = /[\p{Cc}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u
function https(value: string) {
  if (!value) return true
  if (!/^https:\/\/[^/?#@]+(?:[/?#]|$)/i.test(value) || unsafeText.test(value) || /[\s\\]/u.test(value)) return false
  const url = URL.parse(value)
  return Boolean(url && !url.username && !url.password)
}
const publicDetails = {
  website: z.string().refine(https), avatarUrl: z.string().refine(https), description: z.string(),
}
const organization = z.object({
  id: text, name: text, role: z.enum(['admin', 'member', 'viewer']),
  ...publicDetails, discoverable: z.boolean(),
  publicId: publicId.nullable(), published: z.boolean(), listed: z.boolean(), version: count,
})
const affiliation = z.object({
  version: count, organizationId: text.nullable(), organizationName: text.nullable(),
  share: z.boolean(), hasShared: z.boolean(), githubLinked: z.boolean(),
  organizationsUnavailable: z.boolean(), organizations: z.array(organization),
})
export type Affiliation = z.infer<typeof affiliation>
type Change = Pick<Affiliation, 'organizationId' | 'version' | 'share'> & { revokeHistory: boolean }
type Publication = Pick<z.infer<typeof organization>, 'id' | 'published' | 'listed' | 'discoverable' | 'version' | 'description' | 'website'>

export function validPublication(input: Omit<Publication, 'id' | 'version'>) {
  return (input.published || !(input.listed || input.discoverable)) && [...input.description].length <= 500
    && !unsafeText.test(input.description) && https(input.website) && new TextEncoder().encode(input.website).length <= 2048
}

export function readAffiliation(subject: string, signal: AbortSignal) {
  return readAccountSample(accountPath, affiliation, subject, signal)
}

export function affiliationChange(current: Affiliation, organizationId: string | null): Change {
  return { version: current.version, organizationId, revokeHistory: false,
    share: Boolean(organizationId && current.organizationId === organizationId && current.share) }
}

export async function saveOrganizationSettings(subject: string, change: Change | Publication, signal: AbortSignal) {
  const path = 'id' in change ? '/api/v1/account/research-organizations/' + encodeURIComponent(change.id) : accountPath
  const payload = 'id' in change ? {
    version: change.version, published: change.published, listed: change.listed, discoverable: change.discoverable,
    website: change.website, description: change.description,
  } : change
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
const subjects = z.array(z.strictObject({ key: text, count }))
const summary = { ...publicDetails, id: publicId, name: text, total: count, contributors: count, subjects }
const directory = z.strictObject({
  total: count, nextOffset: count.nullable(), subjects,
  entries: z.array(z.strictObject({ ...summary, latest: contribution.nullable() })),
})
const profile = z.strictObject({
  ...summary, formalizations: count, openResolutions: count, matched: count,
  authors: z.array(z.strictObject({ ...publicProofAuthor.shape, count: count.positive() })), nextContributorOffset: count.nullable(),
  entries: z.array(contribution), nextOffset: count.nullable(),
}).refine(page => page.formalizations + page.openResolutions <= page.total && page.contributors <= page.total && page.matched <= page.total)
export type OrganizationDirectory = z.infer<typeof directory>
export type OrganizationBoard = z.infer<typeof board>
export type Organization = z.infer<typeof profile>

function readPublic(path: string, signal: AbortSignal) {
  return fetch(publicPath + path, { signal, credentials: 'omit', cache: 'no-store', headers: { Accept: 'application/json' } })
}

export async function readOrganizationBoard(signal: AbortSignal) {
  const response = await readPublic('/leaderboard', signal)
  if (!response.ok) throw new Error('unavailable')
  return board.parse(await response.json())
}

function parameters(search: string) {
  const source = new URLSearchParams(search)
  const params = new URLSearchParams()
  const offset = source.get('offset')
  if (offset && /^[1-9]\d*$/.test(offset) && Number(offset) <= 4294967295) params.set('offset', offset)
  const subject = source.get('subject')
  if (subject) params.set('subject', subject)
  return { params, source }
}

export function directoryParams(search: string) {
  const { params, source } = parameters(search)
  const q = source.get('q')?.trim()
  if (q) params.set('q', q)
  const sort = source.get('sort')
  if (sort === 'name' || sort === 'total' || sort === 'recent') params.set('sort', sort)
  return params
}

export function profileParams(search: string) {
  const { params, source } = parameters(search)
  const verdict = source.get('verdict')
  if (verdict && proofVerdict.safeParse(verdict).success) params.set('verdict', verdict)
  const category = source.get('category')
  if (category && contribution.shape.category.safeParse(category).success) params.set('category', category)
  const contributors = source.get('contributorOffset')
  if (contributors && /^[1-9]\d*$/.test(contributors) && Number(contributors) <= 4294967295) params.set('contributorOffset', contributors)
  return params
}

export async function readOrganizationDirectory(params: URLSearchParams, signal: AbortSignal) {
  const response = await readPublic(params.size ? '?' + params : '', signal)
  if (!response.ok) throw new Error('unavailable')
  const page = directory.parse(await response.json())
  if (page.nextOffset !== null && page.nextOffset <= Number(params.get('offset'))) throw new Error('invalidPage')
  return page
}

export async function readOrganization(id: string, params: URLSearchParams, signal: AbortSignal) {
  if (!publicId.safeParse(id).success) return null
  const response = await readPublic('/' + id + (params.size ? '?' + params : ''), signal)
  if (response.status === 404) return null
  if (!response.ok) throw new Error('unavailable')
  const result = profile.parse(await response.json())
  if (result.id !== id || (result.nextOffset !== null && result.nextOffset <= Number(params.get('offset')))
    || (result.nextContributorOffset !== null && result.nextContributorOffset <= Number(params.get('contributorOffset')))) throw new Error('invalidPage')
  return result
}
