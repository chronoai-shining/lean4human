import { z } from 'zod'

const count = z.number().int().nonnegative()
const time = z.iso.datetime({ offset: true })
const roundId = z.string().regex(/^[0-9a-f]{24}$/)
export const overviewSchema = z.object({
  subject: z.string(), observedAt: time, submittedWorks: count, totalRounds: count, statusCounts: z.record(z.string(), count),
  papers: z.array(z.object({
    id: roundId, title: z.string(), status: z.string(), pointCount: count,
    receiptCount: count.nullable(), submittedAt: time, publicDetail: z.boolean(),
    blockedReason: z.string().nullable(), blockedLocator: z.string().nullable(),
  })),
  nextCursor: roundId.nullable(),
})
export const presenceSchema = z.object({ activeAccounts: count, windowSeconds: z.number().int().positive(), observedAt: time })

const actorLoad = z.object({
  queuedAccounts: count, blockedAccounts: count, uncertainAccounts: count,
  busyWorkers: count, totalWorkers: count, pendingAccounts: count, accountLimit: count,
})
export const dispatchSchema = z.object({
  subject: z.string(), observedAt: time, page: z.number().int().positive(), pageSize: z.number().int().positive(),
  activeAgents: count, activeTasks: count, legacyInvitations: count, expiredTickets: count,
  actor: z.discriminatedUnion('state', [
    z.object({ state: z.literal('available'), leaseUntil: time, load: actorLoad }),
    z.object({ state: z.enum(['expired', 'unassigned', 'unreachable']), leaseUntil: time.nullable(), load: z.null() }),
  ]),
  tasks: z.array(z.object({
    roundId, title: z.string(), status: z.enum(['pending', 'adjudicating']), issuedAt: time.nullable(), expiresAt: time,
  })),
})

export const researchTasks = ['review', 'revision', 'discovery', 'proof'] as const
export const researchStates = ['waiting', 'offered', 'received', 'accepted', 'lost', 'unknown'] as const
export const deliveryEvents = ['offered', 'received', 'accepted', 'completed', 'skipped', 'expired'] as const
const deliveryTimes = z.record(z.enum(deliveryEvents), time.nullable())
const task = z.enum(researchTasks)
const state = z.enum(researchStates)
const totals = z.object({ events: count, accounts: count })
const claimResults = ['ticket', 'empty', 'restricted', 'unconfirmed', 'unclassified'] as const
const reason = z.enum(['active', 'no_candidates', 'not_subscribed', 'ineligible', 'recent', 'daily_limit',
  'unavailable', 'disconnected', 'heartbeat_timeout', 'released', 'unknown'])
export const researchSchema = z.object({
  subject: z.string(), observedAt: time, page: z.int().positive(), pageSize: z.int().positive(),
  presence: z.object({ online: count, working: count, waiting: count, observedAt: time }).nullable(),
  redispatchEnabled: z.boolean(),
  subscriptions: z.object({
    observedAt: time, online: count, lost: count, total: count,
    intake: z.enum(['online', 'unknown', 'lost', 'none']).optional(),
    stateCounts: z.record(state, count).optional(),
    waitingReasons: z.partialRecord(reason, count).optional(),
    rows: z.array(z.object({
      alias: z.string(), tasks: z.array(task), state, reason,
      heartbeatAt: time.nullable(), decidedAt: time.nullable(), expiresAt: time.nullable(), task: task.nullable(),
    })),
  }).nullable(),
  candidates: z.record(task, count).nullable(),
  subscribers: z.record(task, count).nullable(),
  deliveries: z.record(task, z.object({ offered: count, received: count, accepted: count })).nullable(),
  scheduler: z.object({ state: z.enum(['unassigned', 'leased', 'expired']), leaseUntil: time.nullable() }).nullable(),
  reviewActor: dispatchSchema.shape.actor.nullable(),
  review: z.object({ activeAgents: count, activeTasks: count, observedAt: time }).nullable(),
  history: z.object({
    observedAt: time, since: time.nullable(), complete: z.boolean(), windowSeconds: z.literal(86400),
    windowStart: time.optional(),
    coverage: z.object({ warmup: z.boolean(), gap: z.boolean(), truncated: z.boolean() }).optional(),
    claimReplies: z.record(z.enum(claimResults), totals.extend({ lastAt: time.nullable() })).optional(),
    lastReviewAt: z.object({
      requests: time.nullable(), empty: time.nullable(), issued: time.nullable(),
      resumed: time.nullable(), reports: time.nullable(),
      expired: time.nullable().optional(), cancelled: time.nullable().optional(),
    }).optional(),
    tasks: z.array(z.object({
      task, offered: totals, received: totals, accepted: totals, completed: totals, skipped: totals, expired: totals,
      acceptedOffers: count, acceptanceRate: z.number().min(0).max(1).nullable(),
      lastEventAt: deliveryTimes.optional(),
    })),
    review: z.object({
      requests: totals, empty: totals, issued: totals, resumed: totals, reports: totals, expired: totals, cancelled: totals,
    }),
  }).nullable(),
})

export function claimReplyRows({ claimReplies, review, lastReviewAt }: NonNullable<z.infer<typeof researchSchema>['history']>) {
  // Empty is the only reply that older servers identified separately.
  if (!claimReplies) return [{ key: 'empty' as const, ...review.empty, lastAt: lastReviewAt?.empty }]
  return claimResults.map(key => ({ key, ...claimReplies[key] }))
}

// A timestamp can cover several deliveries. Keep ties without inventing an order.
export function latestDelivery(times?: z.infer<typeof deliveryTimes>) {
  if (!times) return undefined
  const latest = Math.max(...deliveryEvents.map(key => Date.parse(times[key] ?? '')).filter(Number.isFinite))
  const events = deliveryEvents.filter(key => Date.parse(times[key] ?? '') === latest)
  return events.length ? { at: times[events[0]], events } : null
}

export type ResearchFilters = { page: number; task: string; state: string }
export function researchPath({ page, task, state }: ResearchFilters) {
  const query = new URLSearchParams({ page: String(page) })
  if (task) query.set('task', task)
  if (state) query.set('state', state)
  return '/api/v1/admin/research/dispatch?' + query
}

export function overviewQuery(status: string | null, before: string | null) {
  const query = new URLSearchParams()
  if (status) query.set('status', status)
  if (before) query.set('before', before)
  return query.size ? '?' + query : ''
}
