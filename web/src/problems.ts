import { watchPublicSnapshot, type OpenSocket, type SnapshotState } from './liveSnapshots.ts'
import type { ResearchTask } from './agentPrompt.ts'
import { formulaMatches, claimHeading, showClaimEvidence } from './browserPolicy.ts'
import { pageHref, type Locale } from './locale.ts'

const commitHash = /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/

export const proofStatuses = ['unproved', 'proved', 'disproved'] as const
export type ProofStatus = (typeof proofStatuses)[number]

export const backgroundFilters = ['written-proof', 'open-as-of', 'original-conjecture', 'prior-solution', 'unknown'] as const
export type BackgroundFilter = (typeof backgroundFilters)[number]
type LiteratureRole = Exclude<BackgroundFilter, 'unknown'>
const contributionKinds = ['formalized-proof', 'independent-proof', 'open-resolution', 'special-case'] as const

export type ProblemOrigin = { proposers: string[]; year?: number; sourceYear?: number; referenceIndex: number }

export type Literature = {
  origin?: ProblemOrigin
  originalAuthors?: string[]
  roles: LiteratureRole[]
  openAsOf?: string
  contribution?: {
    kind: (typeof contributionKinds)[number]
    proofSha: string
    referenceIndex: number
    explanation: string
  }
}

// Open the portal maintainers' public issue form with references from the published work.
export function attributionCorrectionHref(
  problem: Pick<ProblemDetail, 'problemId' | 'repository' | 'inscription'>,
  portalRepository: string, title: string, prompt: string,
) {
  const issue = new URL(portalRepository + '/issues/new')
  issue.searchParams.set('template', 'bug.yml')
  issue.searchParams.set('title', title.replace('{id}', problem.problemId))
  const sources = [problem.repository.sourceUrl, problem.inscription?.pullRequestUrl,
    problem.inscription?.commitUrl, problem.inscription?.runUrl].filter(Boolean)
  issue.searchParams.set('observed', [problem.problemId, ...sources, '', prompt].join('\n'))
  return issue.href
}

function formatNames(names: string[], locale: Locale) {
  return locale === 'zh' ? names.join('、') : new Intl.ListFormat(locale).format(names)
}

export function literatureByline(literature: Literature | undefined, locale: Locale, copy: Record<string, string>) {
  const origin = literature?.origin
  const credit = origin && originByline(origin, locale, copy)
  if (origin?.proposers.length || !literature?.originalAuthors?.length) return credit
  const authors = copy.originalAuthors.replace('{names}', () => formatNames(literature.originalAuthors!, locale))
  return credit ? authors + ' · ' + credit : authors
}

export function originByline(origin: ProblemOrigin, locale: Locale, copy: Record<string, string>) {
  const names = formatNames(origin.proposers, locale)
  let template = copy.proposedBy
  if (origin.year !== undefined) template = names ? copy.proposedByYear : copy.proposedInYear
  else if (origin.sourceYear !== undefined) template = names ? copy.proposedBySourceYear : copy.sourcePublishedInYear
  return template.replace(/\{(names|year)\}/g, (_, field) => field === 'names' ? names : String(origin.year ?? origin.sourceYear))
}

export function literatureRoleLabel(role: LiteratureRole, date: string | undefined, copy: Record<string, string>) {
  if (role === 'open-as-of' && date) return copy.openOnDate.replace('{date}', date)
  return copy[role]
}

export function contributionHeading(literature: Literature | undefined, status: ProofStatus, copy: Record<string, string>) {
  const kind = literature?.contribution?.kind
  const heading = claimHeading(Boolean(kind), status !== 'unproved', kind === 'open-resolution')
  if (heading === 'hidden') return
  return copy[heading === 'resolution' ? kind + '-' + status : kind!]
}

export function contributionEvidence(problem: ProblemDetail) {
  const claim = problem.literature?.contribution
  const reference = claim && problem.references[claim.referenceIndex]
  if (!showClaimEvidence(problem.status !== 'unproved', Boolean(claim), Boolean(reference))) return
  const referenceNumber = claim!.referenceIndex + 1
  return {
    referenceNumber,
    referenceHref: '#reference-' + referenceNumber,
    commitHref: problem.repository.url.replace(/\/$/, '') + '/commit/' + claim!.proofSha,
  }
}

export function validLiterature(value: unknown): boolean {
  if (value === undefined) return true // Pages served before literature was recorded.
  if (!value || typeof value !== 'object') return false
  const { roles, openAsOf, contribution, origin, originalAuthors } = value as Partial<Literature>
  if (originalAuthors !== undefined && (!Array.isArray(originalAuthors) || !originalAuthors.length
    || !originalAuthors.every(name => typeof name === 'string' && name.trim().length > 0))) return false
  if (!Array.isArray(roles) || !roles.every(role => backgroundFilters.some(key => key !== 'unknown' && key === role))) return false
  if (origin !== undefined) {
    if (!origin || !Array.isArray(origin.proposers) || !origin.proposers.every(name => typeof name === 'string' && name.trim().length > 0)) return false
    for (const year of [origin.year, origin.sourceYear]) {
      if (year !== undefined && (!Number.isInteger(year) || year < 1 || year > 9999)) return false
    }
    if (!Number.isSafeInteger(origin.referenceIndex) || origin.referenceIndex < 0 || (!origin.proposers.length && !origin.year && !origin.sourceYear)) return false
  }
  if (roles.includes('open-as-of') && (typeof openAsOf !== 'string' || !validDate(openAsOf))) return false
  return contribution == null || (contributionKinds.includes(contribution.kind)
    && typeof contribution.explanation === 'string' && contribution.explanation.trim().length > 0
    && commitHash.test(contribution.proofSha)
    && Number.isSafeInteger(contribution.referenceIndex) && contribution.referenceIndex >= 0)
}

function validDate(value: string) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false
  const date = new Date(value + 'T00:00:00Z')
  return Number.isFinite(date.getTime()) && date.toISOString().slice(0, 10) === value
}

export const editorialCategories = ['subject', 'source', 'form', 'collection'] as const
const computedKeys = { status: proofStatuses, background: backgroundFilters, contribution: contributionKinds }
export const tagCategories = ['status', 'background', 'contribution', ...editorialCategories] as const
export type TagCategory = (typeof tagCategories)[number]
export type TagFilter = { category: TagCategory | 'legacy'; key: string }
export type ProblemTag = { category: TagCategory; key: string; en: string; zh: string }
export type TagOption = ProblemTag & { aliases?: string[]; problemCount?: number }
export type ActiveSubject = TagOption & { category: 'subject'; problemCount: number }

export function isActiveSubject(tag: TagOption): tag is ActiveSubject {
  return tag.category === 'subject' && Number.isFinite(tag.problemCount) && (tag.problemCount ?? 0) > 0
}

export function subjectFilters(key: string): ProblemFilters {
  return { ...allProblems, tags: [{ category: 'subject', key }] }
}

export function tagName(tag: ProblemTag, locale: Locale) {
  return locale === 'zh' ? tag.zh : tag.en
}

export function isProblemTag(value: unknown): value is ProblemTag {
  if (!value || typeof value !== 'object') return false
  const tag = value as Partial<ProblemTag>
  return tagCategories.some(category => category === tag.category) &&
    typeof tag.key === 'string' && typeof tag.en === 'string' && typeof tag.zh === 'string'
}

export function tagOptions(tags: ProblemTag[], locale: Locale) {
  const seen = new Set<string>()
  const ambiguous = new Set<string>()
  for (const tag of tags) {
    const name = tagName(tag, locale)
    if (seen.has(name)) ambiguous.add(name)
    seen.add(name)
  }
  return tags.map(tag => {
    const name = tagName(tag, locale)
    return { tag, label: ambiguous.has(name) ? name + ' (' + tag.key + ')' : name }
  })
}

function validTags(tags: unknown): tags is ProblemTag[] {
  return Array.isArray(tags) && tags.every(isProblemTag)
}

export function sameTag(left: TagFilter, right: TagFilter) {
  return left.category === right.category && left.key === right.key
}

export type ProblemFilters = {
  q: string
  tags: TagFilter[]
  literatureSolution?: 'unrecorded'
  before?: string
  after?: string
}

export const allProblems: ProblemFilters = { q: '', tags: [] }

// The first trusted receipt that settled a proposition. The API omits it for unproved problems.
export type ProofInscription = {
  verdict: 'proved' | 'disproved'
  proofSha: string
  commitUrl: string
  trureturingRevision?: string
  runId: string | null
  runAttempt: number | null
  runUrl: string | null
  pullRequestNumber: string | null
  pullRequestUrl: string | null
  author: { githubId: string; login: string } | null
  verifiedAt: string
}

export type ProblemSummary = {
  literature?: Literature
  publishedAt?: string | null
  inscription?: ProofInscription
  tags: ProblemTag[]
  problemId: string
  title: string
  status: ProofStatus
}
type Summary = ProblemSummary

const nullableString = (value: unknown) => value === null || typeof value === 'string'

export function validInscription(value: unknown, status: unknown): boolean {
  if (value === undefined) return true // Unproved problems and catalogs served before inscriptions.
  if (!value || typeof value !== 'object') return false
  const inscription = value as Partial<Record<keyof ProofInscription, unknown>>
  const { verdict, proofSha, commitUrl, verifiedAt, author, runAttempt, trureturingRevision } = inscription
  if ((verdict !== 'proved' && verdict !== 'disproved') || verdict !== status) return false
  if (typeof proofSha !== 'string' || !commitHash.test(proofSha) || typeof commitUrl !== 'string') return false
  if (typeof verifiedAt !== 'string' || !Number.isFinite(Date.parse(verifiedAt))) return false
  if (trureturingRevision !== undefined && typeof trureturingRevision !== 'string') return false
  if (!['runId', 'runUrl', 'pullRequestNumber', 'pullRequestUrl'].every(key => nullableString(inscription[key as keyof ProofInscription]))) return false
  if (runAttempt !== null && !Number.isSafeInteger(runAttempt)) return false
  if (author === null) return true
  if (!author || typeof author !== 'object') return false
  const { githubId, login } = author as Partial<Record<'githubId' | 'login', unknown>>
  return typeof githubId === 'string' && typeof login === 'string' && login.length > 0
}

// The UTC calendar day of the verifying receipt, e.g. 2026-12-07.
export function inscriptionDate(inscription: Pick<ProofInscription, 'verifiedAt'>) {
  return new Date(inscription.verifiedAt).toISOString().slice(0, 10)
}

export function shortSha(sha: string) {
  return sha.slice(0, 12)
}

export type CatalogOverview = {
  updatedAt?: string
  totalProblems: number
  unprovedProblems: number
  provedProblems: number
  disprovedProblems: number
  inscribedDiscoverers: number
}

export type ProblemPage = {
  problems: Summary[]
  nextBefore: string | null
  previousAfter: string | null
}

type Reference = { citation: string; locator?: string; url?: string; role?: LiteratureRole; asOf?: string }
// What the checked proof took from the shared libraries, as its verified receipt reports it.
export type LibraryUse = {
  libraries: { name: string; revision: string; url?: string }[]
  declarations: { library: string; module: string; name: string }[]
  total: number
  complete: boolean
}

export type CitedDeclaration = { name: string; url?: string }

// Lists the declarations a proof used. A declaration links to its module source at the revision
// the proof was compiled with when its library is pinned to a GitHub commit.
export function citedDeclarations(use: unknown): { declarations: CitedDeclaration[]; unlisted: number } {
  const none = { declarations: [], unlisted: 0 }
  if (!use || typeof use !== 'object') return none
  const { libraries, declarations, total } = use as Partial<Record<keyof LibraryUse, unknown>>
  if (!Array.isArray(libraries) || !Array.isArray(declarations)) return none
  const sources = new Map<string, string>()
  for (const pin of libraries) {
    const { name, revision, url } = (pin ?? {}) as Record<string, unknown>
    if (typeof name !== 'string' || typeof revision !== 'string' || typeof url !== 'string') continue
    if (!commitHash.test(revision) || !/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+$/.test(url)) continue
    sources.set(name, url + '/blob/' + revision + '/')
  }
  const cited: CitedDeclaration[] = []
  for (const entry of declarations) {
    const { library, module, name } = (entry ?? {}) as Record<string, unknown>
    if (typeof name !== 'string' || !name) continue
    const source = typeof library === 'string' ? sources.get(library) : undefined
    const path = typeof module === 'string' && module ? module.split('.') : []
    cited.push(source && path.length > 0 && path.every(Boolean)
      ? { name, url: source + path.map(encodeURIComponent).join('/') + '.lean' }
      : { name })
  }
  const unlisted = Number.isSafeInteger(total) ? Math.max(0, (total as number) - cited.length) : 0
  return { declarations: cited, unlisted }
}

export type Proof = {
  trureturingRevision?: string
  libraryUse?: LibraryUse
  proofSha: string
  commitUrl: string
  runUrl: string | null
  pullRequestUrl: string | null
  pullRequestCreatedAt?: string | null
  pullRequestNumber: string | null
  author: { githubId: string; login: string } | null
  runId: string | null
  runAttempt: number | null
}

type AcceptedSolution = {
  githubId: string
  login: string
  pullRequestNumber: string
  pullRequestUrl: string
  pullRequestCreatedAt?: string | null
  mergeSha: string
  mergeUrl: string
}

// A paper work in the knowledge graph that charts this problem. workId is the
// directory key, so the link opens that work's page.
export type ChartedWork = {
  workId: string
  title: string
  locator?: string | null
  sourceUrl?: string | null
  confirmed: boolean
}

const workIdPattern = /^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*$/

function validChartedWork(value: unknown): value is ChartedWork {
  if (!value || typeof value !== 'object') return false
  const { workId, title, locator, sourceUrl, confirmed } = value as Partial<Record<keyof ChartedWork, unknown>>
  return typeof workId === 'string' && workIdPattern.test(workId) && workId.length <= 200
    && typeof title === 'string' && title.trim().length > 0 && typeof confirmed === 'boolean'
    && (locator == null || typeof locator === 'string')
    && (sourceUrl == null || (typeof sourceUrl === 'string' && /^https?:\/\//i.test(sourceUrl)))
}

// Keeps the readable entries of an optional upstream list. A malformed entry is
// dropped so the rest of the problem page still renders.
export function chartedWorkList(value: unknown): ChartedWork[] {
  return Array.isArray(value) ? value.filter(validChartedWork) : []
}

export type ProblemDetail = Summary & {
  chartedWorks?: ChartedWork[]
  acceptedSolution: AcceptedSolution | null
  statement: string
  source: string
  assumptions: string
  leanStatement: string
  references: Reference[]
  repository: { id: string; url: string; sourceUrl: string; proofUrl: string; contributionUrl?: string }
  target: { id: string; digest: string; baselineSha: string; sourcePath: string; proofPath: string }
  proofs: Proof[]
  nextProofBefore: string | null
  disproofs: Proof[]
  nextDisproofBefore: string | null
}

type ProblemFormula = {
  problemId: string
  targetId: string
  baselineSha: string
  digest: string
  latex: string
}

export function problemFormula({ problemId, target }: Pick<ProblemDetail, 'problemId' | 'target'>, formulas: readonly ProblemFormula[]) {
  return formulas.find(formula => formulaMatches(formula.problemId === problemId,
    formula.targetId === target.id, formula.baselineSha === target.baselineSha, formula.digest === target.digest))?.latex
}

const unansweredOriginals = {
  q: '',
  tags: [
    { category: 'form', key: 'conjecture' },
    { category: 'form', key: 'open-question' },
    { category: 'status', key: 'unproved' },
  ],
  literatureSolution: 'unrecorded',
} satisfies ProblemFilters

const endpoint = '/api/v1/problems'
const contributionSuffix = '/contribute'
export const maxTagFilters = 8
export const maxTagKeyBytes = 192
const legacyKeyCharacters = 80

export function validProblemId(value: string): boolean {
  if (value.length > 100) return false
  const parts = /^L4H-(\d{4})(\d{2})(\d{2})-([01]\d|2[0-3])([0-5]\d)([0-5]\d)-[0-9A-F]{4}(?:[0-9A-F]{2}){0,6}-(?=[A-Za-z0-9-]*[A-Za-z])[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$/.exec(value)
  if (!parts || parts[0] !== value) return false
  const [, year, month, day] = parts
  if (year === '0000') return false
  const iso = `${year}-${month}-${day}`
  const utc = new Date(iso)
  return Number.isFinite(utc.getTime()) && utc.toISOString().startsWith(iso)
}

function canonicalId(value: string | null | undefined): string | undefined {
  return value && validProblemId(value) ? value : undefined
}

export function problemRoute(url: URL) {
  const params = new URLSearchParams(url.search)
  const explicitScope = [...params.keys()].some(key =>
    key.startsWith('tag.') || ['status', 'background', 'subject', 'literatureSolution'].includes(key))
  if (!explicitScope) {
    appendTagParams(params, unansweredOriginals.tags)
    params.set('literatureSolution', unansweredOriginals.literatureSolution)
  }
  // Keep each legacy subject in its original cross-category OR group.
  const tags: TagFilter[] = []
  const solutionValues = params.getAll('literatureSolution')
  let invalidTags = solutionValues.length > 1 || solutionValues.some(value => value !== 'unrecorded')
  const legacyStatus = params.get('status')
  const legacyBackground = params.get('background')
  for (const category of ['legacy', ...editorialCategories] as const) {
    const param = category === 'legacy' ? 'subject' : 'tag.' + category
    const values = [...new Set(params.getAll(param).filter(Boolean))].slice(0, maxTagFilters - tags.length)
    tags.push(...values.map(key => ({ category, key })))
  }
  // Old bookmarks defaulted to unproved, including editorial-only tag searches.
  const hasComputed = Object.keys(computedKeys).some(category => params.has('tag.' + category))
  for (const category of ['status', 'background', 'contribution'] as const) {
    const values = params.getAll('tag.' + category)
    if (category === 'status') {
      if (legacyStatus && values.length) invalidTags = true
      if (values.includes('all') && values.some(value => value !== 'all')) invalidTags = true
      if (legacyStatus) values.push(legacyStatus)
      if (!hasComputed && legacyStatus !== 'all' && !proofStatuses.some(status => status === legacyStatus)) values.push('unproved')
    }
    if (category === 'background' && legacyBackground) {
      if (values.length) invalidTags = true
      values.push(legacyBackground)
    }
    for (const key of new Set(values)) {
      if (computedKeys[category].some(value => value === key)) tags.push({ category, key })
      else if (params.getAll('tag.' + category).includes(key) && !(category === 'status' && key === 'all')) invalidTags = true
    }
  }
  const filters: ProblemFilters = {
    q: (params.get('q') ?? '').trim(),
    tags,
    ...(solutionValues[0] === 'unrecorded' && { literatureSolution: 'unrecorded' as const }),
    before: canonicalId(params.get('before')),
    after: params.has('before') ? undefined : canonicalId(params.get('after')),
  }
  const detail = url.pathname.split('/').slice(3).join('/')
  const contribute = detail.endsWith(contributionSuffix)
  const identifier = canonicalId(contribute ? detail.slice(0, -contributionSuffix.length) : detail)
  return { rawIdentifier: detail || undefined, identifier, contribute, filters, invalidTags }
}

function appendTagParams(params: URLSearchParams, tags: TagFilter[]) {
  for (const { category, key } of tags) params.append(category === 'legacy' ? 'subject' : 'tag.' + category, key)
}

function filterQuery(filters: ProblemFilters, locale?: Locale) {
  const params = new URLSearchParams()
  if (locale) params.set('locale', locale)
  if (!filters.tags.some(tag => tag.category === 'status')) params.set('tag.status', 'all')
  if (filters.literatureSolution) params.set('literatureSolution', filters.literatureSolution)
  if (filters.q) params.set('q', filters.q)
  appendTagParams(params, filters.tags)
  if (filters.before) params.set('before', filters.before)
  if (filters.after) params.set('after', filters.after)
  const query = params.toString()
  return query ? '?' + query : ''
}

export function catalogHref(locale: Locale, filters: ProblemFilters) {
  return pageHref(locale, 'problems') + filterQuery(filters)
}

export function addTagFilter(locale: Locale, filters: ProblemFilters, { category, key: input }: TagFilter) {
  const key = input.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '')
  if (!key || filters.tags.some(tag => sameTag(tag, { category, key }))) return
  if (category === 'status' || category === 'background' || category === 'contribution') {
    if (!computedKeys[category].some(value => value === key)) return
  } else if (filters.tags.filter(tag => !(tag.category in computedKeys)).length >= maxTagFilters) return
  if (/\p{Cc}/u.test(key) || (new TextEncoder().encode(key).length > maxTagKeyBytes && [...key].length > legacyKeyCharacters)) return
  return catalogHref(locale, { ...filters, before: undefined, after: undefined, tags: [...filters.tags, { category, key }] })
}

export function removeTagFilter(locale: Locale, filters: ProblemFilters, tag: TagFilter) {
  return catalogHref(locale, { ...filters, before: undefined, after: undefined, tags: filters.tags.filter(selected => !sameTag(selected, tag)) })
}

export function catalogCollections(available: ProblemTag[]) {
  const classic = available.find(tag => tag.category === 'collection' && tag.key === 'classic-problems')
  const collections: ({ name: string } & Pick<ProblemFilters, 'tags' | 'literatureSolution'>)[] = [{
    name: 'unansweredOriginals',
    tags: unansweredOriginals.tags,
    literatureSolution: unansweredOriginals.literatureSolution,
  }]
  if (classic) collections.push({ name: 'classicProblems', tags: [classic] })
  return collections
}

export function problemHref(locale: Locale, identifier: string) {
  return pageHref(locale, 'problems') + '/' + encodeURIComponent(identifier)
}

export function contributionHref(locale: Locale, identifier: string) {
  return problemHref(locale, identifier) + contributionSuffix
}

export function contributionPrompt(problem: ProblemDetail, copy: Record<string, string>): ResearchTask {
  const { problemId, repository, target } = problem
  const values: Record<string, string> = {
    problemId, repository: repository.url, targetId: target.id, baselineSha: target.baselineSha,
    sourceUrl: repository.sourceUrl, sourcePath: target.sourcePath, proofPath: target.proofPath,
  }
  const fields = copy.promptFields.replace(/\{(\w+)\}/g, (placeholder, key: string) => values[key] ?? placeholder)
  const accepted = problem.acceptedSolution
  const update = accepted && copy.updatePrompt.replace('{author}', '@' + accepted.login).replace('{mergeUrl}', accepted.mergeUrl)
  return {
    skill: 'lean4human-prove', goal: accepted ? 'update' : 'target',
    argument: accepted ? 'mode=update' : 'mode=auto',
    details: [fields, update].filter(Boolean).join('\n\n'),
  }
}

export class CatalogError extends Error {
  readonly status: number

  constructor(status: number) {
    super('Catalog API returned HTTP ' + status)
    this.status = status
  }
}

async function get<T>(url: string, signal: AbortSignal, request: typeof fetch): Promise<T> {
  const response = await request(url, { signal, headers: { Accept: 'application/json' } })
  if (!response.ok) throw new CatalogError(response.status)
  return response.json() as Promise<T>
}

function validateProofStatus(status: unknown) {
  if (!proofStatuses.some(supported => supported === status)) {
    throw new Error('Catalog API returned an unsupported proof status')
  }
}

export async function browseProblems(locale: Locale, filters: ProblemFilters, signal: AbortSignal, request = fetch) {
  const page = await get<ProblemPage>(endpoint + filterQuery(filters, locale), signal, request)
  for (const problem of page.problems) {
    validateProofStatus(problem?.status)
    if (!validLiterature(problem.literature)) throw new Error('Invalid literature record')
    if (!validInscription(problem.inscription, problem.status)) throw new Error('Invalid proof inscription')
    if (!validTags(problem.tags)) throw new Error('Invalid catalog tags')
  }
  return page
}

export async function readVerifiedExample(
  locale: Locale, status: 'proved' | 'disproved', signal: AbortSignal, request = fetch,
) {
  const query = new URLSearchParams({ locale, 'tag.status': status, limit: '1' })
  const page = await get<ProblemPage>(endpoint + '?' + query, signal, request)
  const example = page.problems[0]
  if (!example) return null
  if (example.status !== status || !validProblemId(example.problemId) ||
    typeof example.title !== 'string' || !validTags(example.tags) || !validLiterature(example.literature) ||
    !validInscription(example.inscription, example.status)) {
    throw new Error('Catalog API returned an invalid verified example')
  }
  return example
}

export async function readProblem(
  locale: Locale, identifier: string, signal: AbortSignal, cursors?: { proofBefore: string } | { disproofBefore: string }, request = fetch,
) {
  const query = new URLSearchParams({ locale, ...cursors })
  const problem = await get<ProblemDetail>(endpoint + '/' + encodeURIComponent(identifier) + '?' + query, signal, request)
  validateProofStatus(problem?.status)
  if (!validLiterature(problem.literature)) throw new Error('Invalid literature record')
  if (!validInscription(problem.inscription, problem.status)) throw new Error('Invalid proof inscription')
  if (!validTags(problem.tags)) throw new Error('Invalid catalog tags')
  // Replicas serving older builds omit the list; keep the field absent then.
  if (problem.chartedWorks !== undefined) problem.chartedWorks = chartedWorkList(problem.chartedWorks)
  const accepted = problem.acceptedSolution
  if (accepted != null) {
    const root = problem.repository.url.replace(/\/$/, '')
    const positiveId = /^[1-9][0-9]{0,19}$/
    if (!/^https:\/\/github\.com\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+$/.test(root)
      || typeof accepted.githubId !== 'string' || !positiveId.test(accepted.githubId)
      || typeof accepted.login !== 'string' || !accepted.login.trim()
      || typeof accepted.pullRequestNumber !== 'string' || !positiveId.test(accepted.pullRequestNumber)
      || typeof accepted.mergeSha !== 'string' || !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(accepted.mergeSha)
      || accepted.pullRequestUrl !== root + '/pull/' + accepted.pullRequestNumber
      || accepted.mergeUrl !== root + '/commit/' + accepted.mergeSha) {
      throw new Error('Invalid accepted solution evidence')
    }
  }
  return problem
}

const overviewCounts = ['totalProblems', 'unprovedProblems', 'provedProblems', 'disprovedProblems', 'inscribedDiscoverers'] as const

export async function readCatalogOverview(signal: AbortSignal, request = fetch): Promise<CatalogOverview> {
  const response = await requestOverview(signal, request)
  if (!response.ok) throw new CatalogError(response.status)
  return parseOverviewSnapshot(await response.json())
}

function requestOverview(signal: AbortSignal, request: typeof fetch) {
  return request(endpoint + '/overview', {
    credentials: 'omit', headers: { Accept: 'application/json' }, signal,
  })
}

function parseOverviewSnapshot(value: unknown): CatalogOverview {
  const overview = value as Partial<Record<keyof CatalogOverview, unknown>> | null
  if (!overview || typeof overview !== 'object') throw new Error('Invalid catalog overview')
  const counts = overviewCounts.map(key => overview[key])
  if (!counts.every(count => typeof count === 'number' && Number.isSafeInteger(count) && count >= 0)) {
    throw new Error('Invalid catalog overview')
  }
  const [totalProblems, unprovedProblems, provedProblems, disprovedProblems, inscribedDiscoverers] = counts as number[]
  if (unprovedProblems + provedProblems + disprovedProblems !== totalProblems) throw new Error('Inconsistent catalog overview')
  const updatedAt = overview.updatedAt
  if (updatedAt !== undefined && (typeof updatedAt !== 'string' || !Number.isFinite(Date.parse(updatedAt)))) {
    throw new Error('Invalid catalog overview timestamp')
  }
  return {
    totalProblems, unprovedProblems, provedProblems, disprovedProblems, inscribedDiscoverers,
    ...(updatedAt === undefined ? {} : { updatedAt }),
  }
}

export type CatalogOverviewState = SnapshotState<CatalogOverview>

export function watchCatalogOverview(publish: (state: CatalogOverviewState) => void, request = fetch, open?: OpenSocket) {
  return watchPublicSnapshot(endpoint + '/overview', parseOverviewSnapshot, publish, request, open)
}

// Look up the display label of a historical selection. Keep its literal key
// in the URL: the old bookmark may describe a narrower set of problems.
export function selectedTag(options: TagOption[], key: string, category?: TagCategory) {
  const matches = options.filter(tag => (!category || tag.category === category)
    && (tag.key === key || tag.aliases?.includes(key)))
  return matches.length === 1 ? matches[0] : undefined
}

export async function readTags(locale: Locale, filters: Pick<ProblemFilters, 'tags'>, signal: AbortSignal, request = fetch) {
  const query = new URLSearchParams({ locale })
  appendTagParams(query, filters.tags)
  const { tags } = await get<{ tags: TagOption[] }>(endpoint + '/tags?' + query, signal, request)
  if (!validTags(tags) || tags.some(tag => tag.aliases !== undefined &&
    (!Array.isArray(tag.aliases) || tag.aliases.some(alias => typeof alias !== 'string')))) {
    throw new Error('Invalid catalog tags')
  }
  return tags.map(tag => {
    const value = tag.problemCount
    return { ...tag, problemCount: typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : undefined }
  })
}
