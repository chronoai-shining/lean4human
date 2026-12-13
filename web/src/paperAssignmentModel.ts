import { z } from 'zod'
import { readAccountSample } from './account.ts'

const time = z.iso.datetime({ offset: true })
const observedRound = z.object({ roundId: z.string().regex(/^[0-9a-f]{24}$/), missedAssignments: z.number().int().nonnegative() })
const assignment = observedRound.extend({
  title: z.string(), status: z.enum(['pending', 'adjudicating']), issuedAt: time.nullable(), expiresAt: time,
  claimed: z.boolean(), timeoutPenalty: z.union([z.literal(0), z.literal(1)]),
})
const assignments = z.object({
  subject: z.string(), observedAt: time, tasks: z.array(assignment),
  watch: observedRound.extend({ reviewed: z.boolean(), materialOnly: z.boolean() }).nullable(),
})
export type Assignment = z.infer<typeof assignment>
export type Assignments = z.infer<typeof assignments>

export function readAssignments(subject: string, previous: Assignment | undefined, signal: AbortSignal, request: typeof fetch = fetch) {
  const path = '/api/v1/account/paper-assignments' + (previous ? '?watch=' + previous.roundId : '')
  return readAccountSample(path, assignments, subject, signal, request)
}

// A republished task for this round can have a new deadline. Only a recorded
// change in the caller's debit count confirms a penalty on the previous task.
export function assignmentOutcome(previous: Assignment, { tasks, watch }: Assignments) {
  if (!watch || watch.roundId !== previous.roundId ||
    tasks.some(task => task.roundId === previous.roundId && task.expiresAt === previous.expiresAt)) return null
  if (previous.timeoutPenalty && watch.missedAssignments > previous.missedAssignments) return 'assignmentMissed'
  if (watch.reviewed) return watch.materialOnly ? 'assignmentMaterialOnly' : 'assignmentAccepted'
  return previous.timeoutPenalty ? 'assignmentReleased' : 'assignmentExempt'
}

export function taskCountdown(observedAt: string, expiresAt: string, elapsedMs: number) {
  const seconds = Math.ceil((Date.parse(expiresAt) - Date.parse(observedAt) - elapsedMs) / 1000)
  if (seconds <= 0) return null
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map(value => String(value).padStart(2, '0')).join(':')
}
