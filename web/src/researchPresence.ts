import { z } from 'zod'

const family = z.enum(['gpt', 'claude', 'gemini', 'deepseek', 'other'])
const count = z.int().nonnegative()
const timestamp = z.iso.datetime({ offset: true })
const presence = z.strictObject({
  online: count,
  working: count,
  waiting: count,
  observedAt: timestamp,
  // Families use the first sample of the minute, independently of the current totals.
  familiesObservedAt: timestamp,
  families: z.array(z.strictObject({ family, sessions: count.min(5).multipleOf(5) }))
    .max(family.options.length)
    .refine(rows => new Set(rows.map(row => row.family)).size === rows.length),
}).refine(row => row.online === row.working + row.waiting)

export type ResearchPresence = z.infer<typeof presence>

export async function readResearchPresence(signal: AbortSignal, request = fetch): Promise<ResearchPresence> {
  const response = await request('/api/v1/research/presence', { signal, credentials: 'omit', cache: 'no-store' })
  if (!response.ok) throw new Error('research_presence_unavailable')
  return presence.parse(await response.json())
}
