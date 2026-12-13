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

export function overviewQuery(status: string | null, before: string | null) {
  const query = new URLSearchParams()
  if (status) query.set('status', status)
  if (before) query.set('before', before)
  return query.size ? '?' + query : ''
}
