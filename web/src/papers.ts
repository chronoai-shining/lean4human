import { reading } from './paperLocations.ts'
import { z } from 'zod'
import { expectedSubjectHeader } from './account.ts'
import { dispositions, roundStatuses, workProblemStatuses } from './paperRoutes.ts'

const text = z.string()
const count = z.number().int().nonnegative()
const optionalText = text.optional()
const jsonObject = z.record(text, z.unknown())
const pointForm = z.enum(['proved-in-source', 'conjecture', 'open-question', 'definition', 'other'])
const externalFields = {
  externalEvidence: z.enum(['lean', 'legacy-lean', 'reference']).optional(),
  leanDeclaration: optionalText,
}
const disposition = z.object({
  kind: z.enum(dispositions), reason: text, searchEvidence: text, target: optionalText,
  ...externalFields,
  publication: jsonObject.optional(), proposal: jsonObject.optional(),
})
const point = z.object({
  locator: text, locatorLabel: optionalText, unavailableTitles: z.array(text).optional(), quote: text, statement: text,
  form: pointForm,
  disposition: disposition.optional(),
  reviewMaterial: z.object({ manuscript: text, sourceDigest: text, lean: text, targetDigest: text }).optional(),
})
// Confirmed plan results by knowledge-edge kind. Older API replicas omit it.
const edgeCounts = z.object({ create: count, local: count, external: count, derived: count })

const alias = text.regex(/^[A-Za-z0-9_-]{43}$/)
const roundId = text.regex(/^[0-9a-f]{24}$/)
const contribution = z.strictObject({
  roundId, title: text.min(1), edgeCounts: edgeCounts.optional(),
  commentId: text.regex(/^[A-Za-z0-9_-]+$/).optional(), previousRoundId: roundId.optional(),
}).refine(row => Boolean(row.commentId) === Boolean(row.previousRoundId))
const paperTotals = z.strictObject({ contributor: alias, acceptedRounds: count, edgeCounts, adoptedCorrections: count })
const paperBoard = z.strictObject({
  sort: z.enum(['accepted', 'edges', 'corrections']), totalContributors: count, nextOffset: count.nullable(),
  entries: z.array(paperTotals.extend({ rank: count.positive(), representative: contribution })),
})
const paperProfile = paperTotals.extend({ contributions: z.array(contribution), nextOffset: count.nullable() })
export type PaperBoard = z.infer<typeof paperBoard>
export type PaperProfile = z.infer<typeof paperProfile>

export async function readPaperBoard(sort: PaperBoard['sort'], offset: number, signal: AbortSignal) {
  const path = '/api/v1/paper-contributors?sort=' + sort + '&offset=' + offset
  const page = paperBoard.parse(await paperRequest(path, null, { signal }))
  if (page.sort !== sort || (page.nextOffset !== null && page.nextOffset <= offset)) throw new Error('Invalid ranking page')
  return page
}

export async function readPaperProfile(id: string, offset: number, signal: AbortSignal) {
  if (!alias.safeParse(id).success) return null
  const path = '/api/v1/paper-contributors/' + encodeURIComponent(id) + '?offset=' + offset
  try {
    const page = paperProfile.parse(await paperRequest(path, null, { signal }))
    if (page.contributor !== id || (page.nextOffset !== null && page.nextOffset <= offset)) throw new Error('Invalid profile page')
    return page
  } catch (error) {
    if (error && typeof error === 'object' && 'status' in error && error.status === 404) return null
    throw error
  }
}

const summary = z.object({
  id: text, title: text, status: text, pointCount: count,
  edgeCounts: edgeCounts.optional(), contributor: optionalText, addressedCommentCount: count.optional(),
})
const planResult = z.object({
  locator: text, kind: z.enum(dispositions), draftId: optionalText, problemId: optionalText,
  target: optionalText, publicationStage: optionalText,
})
const reviewCounts = z.object({ supports: count, objections: count })
const history = z.object({
  submittedAt: text,
  review: reviewCounts.extend({
    days: z.array(reviewCounts.extend({ date: z.iso.date() })),
  }).nullable(),
  milestones: z.array(z.object({ status: text, at: text })),
})
const finding = z.object({ locator: text, locatorLabel: optionalText, evidence: text })
const findingResult = finding.extend({
  claim: text, status: z.enum(['pending', 'confirmed', 'dismissed']), resolutionEvidence: text.nullish(),
})
const personalFinding = findingResult.extend({ role: z.enum(['raised', 'reviewed']) })
const feedbackCheck = finding.extend({ faithful: z.boolean(), disposition: disposition.optional() })
export const paperDetail = summary.extend({
  contentLicense: text.nullish(),
  sourceSha256: text, sourceUrl: optionalText, points: z.array(point), history: history.optional(),
  treeScope: z.object({ node: text.min(1), public: z.boolean().optional() }).optional(),
  canWithdraw: z.boolean().optional(), canProposeRevision: z.boolean().optional(), canComment: z.boolean().optional(),
  isOwner: z.boolean().optional(), canReportConcern: z.boolean().optional(), approvalThreshold: count.optional(),
  contributor: optionalText, paperIdentity: optionalText, supersedes: optionalText,
  blockedReason: optionalText, blockedLocator: text.nullish(), moderationReason: text.nullish(),
  planResults: z.array(planResult).optional(), addressedComments: z.array(text).optional(),
  findingResults: z.array(findingResult).optional(),
  returnedForMaterials: z.boolean().optional(),
  revisionFindings: z.array(z.object({
    coverage: text, checks: z.array(finding), objectionResponse: text.nullish(),
  })).optional(),
  feedback: z.array(z.object({ coverage: text, checks: z.array(feedbackCheck) })).optional(),
}).refine(round => round.sourceUrl !== undefined || round.treeScope !== undefined)
export const paperList = z.object({ papers: z.array(summary), nextCursor: text.nullable() })
export const countedPaperList = paperList.extend({ statusCounts: z.record(z.enum(roundStatuses), count) })
const observation = z.strictObject({ agents: count, observedAt: z.iso.datetime({ offset: true }) })
export const reviewActivity = z.strictObject({
  windowSeconds: z.number().int().positive(),
  recent: observation.nullable(),
  workload: observation.extend({ tasks: count, initial: count, adjudicating: count })
    .refine(data => data.tasks === data.initial + data.adjudicating && data.agents <= data.tasks).nullable(),
}).refine(data => data.recent !== null || data.workload !== null)
const sourceLink = z.url({ protocol: /^https?$/ }).nullable()
const work = z.object({
  id: text, title: text, identityConfirmed: z.boolean(), sourceUrl: sourceLink, roundCount: count,
  problemCounts: z.record(z.enum(workProblemStatuses), count),
  edgeCounts: edgeCounts.optional(), latestRoundId: optionalText, contributor: optionalText,
  addressedCommentCount: count.optional(),
})
export const paperWorks = z.object({ works: z.array(work), total: count, nextCursor: text.nullable() })
// One edge of the latest public round that has plan results. problemId and
// problemStatus are present only for a public problem.
const topologyEdge = z.object({
  locator: text, locatorLabel: optionalText, form: pointForm,
  kind: z.enum(['create', 'local', 'external', 'derived']),
  target: optionalText, problemId: optionalText, problemTitle: optionalText,
  ...externalFields,
  problemStatus: z.enum(workProblemStatuses).optional(), publicationStage: optionalText,
})
const workTopology = z.object({
  roundId: text, status: text, contributor: optionalText, supersedes: optionalText,
  addressedCommentCount: count.optional(), edges: z.array(topologyEdge),
})
const versionRef = z.object({ treeId: z.string().regex(/^[a-f0-9]{24}$/), revision: count.positive() })
const treeKey = text.regex(/^[A-Za-z0-9_-]{1,96}$/)
const pointTarget = z.union([treeKey, text.regex(/^[A-Za-z0-9_-]{1,96}:[a-f0-9]{24}:[1-9][0-9]*:[A-Za-z0-9_-]{1,96}:[A-Za-z0-9_-]{1,96}$/)])
const pages = z.tuple([count, count])
export const treePage = versionRef.extend({
  readingUnavailable: z.boolean().optional(),
  reading: reading.nullish(),
  rootStatus: text, node: treeKey, text: text.nullish(),
  revisionLocations: z.array(text).optional(),
  source: z.object({ sourceUrl: sourceLink, sourceSha256: text, edition: text.nullish() }).nullish(),
  nodes: z.array(z.object({
    key: treeKey, title: text, children: z.array(treeKey), pages: pages.nullish(), status: text, pointCount: count,
    revision: count, roundId: text.nullish(),
  })),
  points: z.array(z.object({
    key: treeKey, node: treeKey, locator: text, form: pointForm,
    statement: z.object({ zh: text, en: text }), assumptions: text.nullish(), reason: text,
    disposition: z.enum(dispositions), pending: z.boolean(),
    problemId: text.nullish(), problemStatus: z.enum(workProblemStatuses).nullish(),
    evidence: z.object({ target: z.url({ protocol: /^https$/ }), leanDeclaration: text }).nullish(),
    derive: z.array(pointTarget), cite: z.array(pointTarget), usedBy: z.array(treeKey), citedBy: z.array(treeKey),
  })),
  nextCursor: count.nullish(),
  metrics: z.object({
    coverage: z.object({ checked: count, total: count.nullable(), missing: z.array(pages) }),
    points: z.object({ verified: count, total: count }),
    problems: z.record(z.enum(workProblemStatuses), count),
  }),
}).refine(page => {
  const all = new Map(page.nodes.map(n => [n.key, n]))
  if (!all.has(page.node) || all.size !== page.nodes.length) return false
  const seen = new Set(['root'])
  for (const key of seen) {
    const n = all.get(key)
    if (!n) return false
    for (const child of n.children) {
      if (seen.has(child)) return false
      seen.add(child)
    }
  }
  return seen.size === all.size && page.points.every(p => p.node === page.node)
})
export type TreePage = z.infer<typeof treePage>
export const paperWorkDetail = z.object({
  work,
  paperCdn: z.string().optional(),
  trees: z.array(versionRef.extend({ title: text, status: text })).optional(), nextTreeCursor: text.nullish(),
  problems: z.array(z.object({ problemId: text, title: text, status: z.enum(workProblemStatuses), locator: text.nullable(), sourceUrl: sourceLink })),
  rounds: z.array(summary), nextProblemCursor: text.nullable(), nextRoundCursor: text.nullable(),
  topology: workTopology.optional(),
})
export const personalPaperList = paperList.extend({
  credits: z.number().int(), pendingLimit: count,
  governance: z.object({
    restriction: text,
    cases: z.array(z.object({
      id: text, paperId: text, reason: text, evidence: text, restriction: text, appealStatus: text, decisionReason: optionalText,
    })),
  }),
})
const version = summary.extend({ contributor: optionalText, submittedAt: optionalText, supersedes: optionalText })
export const versionList = paperList.extend({ papers: z.array(version) })
export const paperComment = z.object({
  id: text, message: text, locator: text.nullish(), locatorLabel: optionalText, createdAt: text, contributor: text,
  contentLicense: text.nullish(),
})
export const commentList = z.object({ comments: z.array(paperComment), nextCursor: text.nullable() })

const credit = z.object({
  id: text, earnedCredit: z.boolean().optional(), creditedCorrection: z.boolean().optional(), missedAssignments: count.optional(),
})
const activity = summary.extend({
  ...credit.shape, balanceOnly: z.literal(false).optional(),
  createdAt: text, canReadPaper: z.boolean(),
  submission: z.object({ attribution: z.enum(['proxy', 'browser', 'account']) }).nullable(),
  assignment: z.object({
    at: text.nullable(), expiresAt: text, claimed: z.boolean(), timeoutPenalty: z.union([z.literal(0), z.literal(1)]),
  }).nullable(),
  review: z.object({
    approved: z.boolean().nullable(), coverage: text, objectionResponse: text.nullable(), at: text.nullable(),
    confirmedObjection: z.boolean().optional(), materialOnly: z.boolean().optional(), findings: z.array(personalFinding).optional(),
  }).nullable(),
  receipts: z.array(planResult),
})
const balanceOnly = credit.extend({ balanceOnly: z.literal(true) })
export const activityList = paperList.extend({ papers: z.array(z.union([balanceOnly, activity])) })
// The activity viewer also displays the original report, including fields outside its formatted excerpt.
const report = z.looseObject({ checks: z.array(z.looseObject({
  locator: optionalText, evidence: optionalText, faithful: z.boolean().optional(),
  disposition: z.looseObject({ kind: optionalText, reason: optionalText }).optional(),
})).optional() })
export const activityReport = z.object({ report })

export type Paper = z.infer<typeof paperDetail>
export type PaperPoint = z.infer<typeof point>
export type FindingResult = z.infer<typeof findingResult> & { role?: z.infer<typeof personalFinding>['role'] }
export type PlanResult = z.infer<typeof planResult>
export type PaperListPage = z.infer<typeof paperList> & Partial<z.infer<typeof personalPaperList>>
export type PaperComment = z.infer<typeof paperComment>
export type PaperVersion = z.infer<typeof version>

// The first page of /versions is newest first, scoped to the original file digest.
export function publicRevision(paper: Paper, latest: PaperVersion | null | undefined) {
  if (paper.status !== 'changes-requested' || !paper.canProposeRevision || !paper.canComment) return
  if (latest === undefined) return 'loading'
  if (!latest?.id) return 'unknown'
  if (latest.id !== paper.id) return 'newer'
  return latest.status === paper.status ? 'current' : 'unknown'
}

export function unresolvedPoints(points: Paper['points']) {
  return points.flatMap(({ locator, locatorLabel, disposition }, index) =>
    disposition?.kind === 'uncertain'
      ? [{ number: index + 1, label: locatorLabel ?? locator, reason: disposition.reason }]
      : [])
}
export type ActivityPage = z.infer<typeof activityList>

// A round decision or past debit cannot stand in for the caller's report.
export function activityEvidence(row: ActivityPage['papers'][number]) {
  if (row.balanceOnly) return { roundId: null, report: null }
  const { review } = row
  const report = !review ? (row.assignment?.claimed ? 'activityAwaitingReport' : null)
    : review.materialOnly ? 'activityMaterialOnly'
    : review.approved === null ? 'activityReviewUnknown'
    : review.approved ? 'activitySupported' : 'activityObjected'
  return { roundId: row.canReadPaper ? row.id : null, report }
}

export type EdgeCounts = z.infer<typeof edgeCounts>
export type PaperSummary = z.infer<typeof summary>
export type PaperWork = z.infer<typeof work>
export type PaperWorkDetail = z.infer<typeof paperWorkDetail>
export type WorkTopology = z.infer<typeof workTopology>
export type TopologyEdge = z.infer<typeof topologyEdge>

// A receipt can use the proposal's evidence only when both point to the same source.
export function externalSource(item?: Pick<TopologyEdge, 'target' | 'externalEvidence' | 'leanDeclaration'>, target = item?.target) {
  if (target && item?.target === target) {
    const type = item.externalEvidence
    if (type === 'lean' && item.leanDeclaration?.trim()) return { type, declaration: item.leanDeclaration } as const
    if (type === 'legacy-lean' || type === 'reference') return { type } as const
  }
  return { type: 'unknown' } as const
}

export type StoredReport = z.infer<typeof report>
type ReviewCounts = z.infer<typeof reviewCounts>
type PaperHistoryRecord = z.infer<typeof history>

export function roundProblemItems(points: Pick<PaperPoint, 'locator'>[], results: ReadonlyMap<string, PlanResult>) {
  return points.flatMap(({ locator }, index) => {
    const result = results.get(locator)
    if (result?.kind !== 'create' && result?.kind !== 'local') return []
    return [{ number: index + 1, result }]
  })
}

export function hasPublicProblem(result: PlanResult) {
  return Boolean(result.problemId) && (result.kind === 'local' || (result.kind === 'create' && result.publicationStage === 'ready'))
}

export const paperStages = ['review', 'execute', 'complete'] as const
type PhaseDisplay = {
  stage: typeof paperStages[number] | null
  tone: 'active' | 'attention' | 'success' | 'neutral'
}
const progressByStatus = {
  pending: { stage: 'review', tone: 'active' },
  adjudicating: { stage: 'review', tone: 'attention' },
  'changes-requested': { stage: 'review', tone: 'attention' },
  verified: { stage: 'execute', tone: 'active' },
  materializing: { stage: 'execute', tone: 'active' },
  blocked: { stage: 'execute', tone: 'attention' },
  completed: { stage: 'complete', tone: 'success' },
  returned: { stage: null, tone: 'attention' },
  withdrawn: { stage: null, tone: 'neutral' },
  superseded: { stage: null, tone: 'neutral' },
  accepted: { stage: null, tone: 'neutral' },
} as const satisfies Record<string, PhaseDisplay>

export const workflowStatuses = Object.keys(progressByStatus)

export function paperProgress(status: string) {
  if (!Object.hasOwn(progressByStatus, status)) {
    return { status: 'unknown', stage: null, tone: 'neutral' } as const
  }
  const known = status as keyof typeof progressByStatus
  return { status: known, ...progressByStatus[known] }
}

const progressSnapshot = z.object({
  status: text, isOwner: z.boolean(), history, receiptCount: count.nullable(),
})

export function progressChanged(paper: Paper, value: unknown) {
  const next = progressSnapshot.parse(value)
  return next.status !== paper.status || next.isOwner !== paper.isOwner ||
    next.receiptCount !== (paper.planResults?.length ?? null) ||
    JSON.stringify(next.history) !== JSON.stringify(paper.history)
}

export function submissionGroup(status: string) {
  if (['changes-requested', 'returned', 'blocked'].includes(status)) return 'authorAction'
  if (['pending', 'adjudicating', 'verified', 'materializing'].includes(status)) return 'awaiting'
  return 'pastRounds'
}

export function ownerActions(paper: Paper) {
  return {
    withdraw: Boolean(paper.isOwner && (paper.canWithdraw ?? ['pending', 'adjudicating', 'verified'].includes(paper.status))),
    revise: Boolean(paper.isOwner && ['changes-requested', 'returned', 'withdrawn', 'blocked'].includes(paper.status)),
  }
}

export async function paperRequest(path: string, subject: string | null, { receipt, ...options }: RequestInit & { receipt?: boolean } = {}): Promise<unknown> {
  const response = await fetch(path, {
    ...options, cache: 'no-store', credentials: subject ? 'same-origin' : 'omit',
    headers: { Accept: 'application/json', ...(subject ? expectedSubjectHeader(subject) : {}),
      ...(options.body ? { 'Content-Type': options.body instanceof Blob ? 'application/pdf' : 'application/json' } : {}) },
  })
  if (!response.ok) {
    const error = await response.json().catch(() => null)
    throw Object.assign(new Error(typeof error?.error === 'string' ? error.error : 'unavailable'), {
      status: response.status, path: typeof error?.path === 'string' ? error.path : undefined,
      diagnostic: typeof error?.diagnostic === 'string' ? error.diagnostic : undefined,
      missing: z.array(z.tuple([z.number(), z.number()])).safeParse(error?.missing).data,
    })
  }
  if (options.method === 'POST' && !receipt) return
  return response.json()
}

type HistoryDay = {
  date: string
  events: { status: string; at: string }[]
  review?: ReviewCounts
}

// A daily total has no position among the timestamped events on the same day.
export function paperHistoryDays(history: PaperHistoryRecord) {
  const byDate = new Map<string, HistoryDay>()
  function dayFor(date: string) {
    let day = byDate.get(date)
    if (!day) {
      day = { date, events: [] }
      byDate.set(date, day)
    }
    return day
  }
  const events = [{ status: 'submitted', at: history.submittedAt }, ...history.milestones]
  events.sort((left, right) => Date.parse(left.at) - Date.parse(right.at))
  for (const event of events) {
    const instant = Date.parse(event.at)
    if (Number.isFinite(instant)) dayFor(new Date(instant).toISOString().slice(0, 10)).events.push(event)
  }
  let undated = 0
  if (history.review) {
    undated = history.review.supports + history.review.objections
    for (const { date, supports, objections } of history.review.days) {
      dayFor(date).review = { supports, objections }
      undated -= supports + objections
    }
  }
  const days = [...byDate.values()].sort((left, right) => left.date.localeCompare(right.date))
  return { days, undated }
}
