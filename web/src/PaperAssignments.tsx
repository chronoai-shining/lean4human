import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ArrowUpRight, Clock3, RefreshCw } from 'lucide-react'
import { pageHref, type Locale } from './locale'
import { paperHref } from './paperRoutes'
import { assignmentOutcome, readAssignments, taskCountdown, type Assignment, type Assignments } from './paperAssignmentModel'
import { usePaperRefresh } from './usePaperRefresh'
import './paperAssignments.css'

type Props = { locale: Locale; subject: string; copy: Record<string, string>; onAccessChange: () => void }
type Sample = { data: Assignments; receivedAt: number; outcome: ReturnType<typeof assignmentOutcome> }

function Tasks({ sample, locale, copy }: Pick<Props, 'locale' | 'copy'> & { sample: Sample }) {
  const { data, receivedAt } = sample
  const [now, setNow] = useState(receivedAt)
  const format = useMemo(() => new Intl.DateTimeFormat(locale, {
    year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit', timeZoneName: 'short',
  }), [locale])
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') setNow(performance.now())
    }, 1000)
    return () => window.clearInterval(timer)
  }, [])
  const time = (value: string) => <time dateTime={value}>{format.format(new Date(value))}</time>
  const elapsed = Math.max(0, now - receivedAt)

  function row(task: Assignment) {
    const remaining = taskCountdown(data.observedAt, task.expiresAt, elapsed)
    return <li key={task.roundId}>
      <div>
        <span className="paper-record-meta">{copy[task.status]}</span>
        <h4><a href={paperHref(locale, { id: task.roundId })}>{task.title} <ArrowUpRight size={15} aria-hidden="true" /></a></h4>
        {task.issuedAt && <span className="paper-record-meta">{copy.assignmentIssued} {time(task.issuedAt)}</span>}
      </div>
      <div className="assignment-clock">
        {remaining
          ? <span><Clock3 size={17} aria-hidden="true" />{copy.assignmentRemaining} <strong>{remaining}</strong></span>
          : <span role="status">{copy.assignmentConfirming}</span>}
        <p>{copy.assignmentDue} {time(task.expiresAt)}</p>
      </div>
      {remaining && <p>{!task.claimed ? copy.assignmentInviteRule
        : task.timeoutPenalty ? copy.assignmentDebitRule : copy.assignmentLegacyRule}</p>}
    </li>
  }
  const active = data.tasks.filter(task => task.claimed)
  const invitations = data.tasks.filter(task => !task.claimed)
  return <>
    {active.length > 0 ? <ul className="assignment-tasks">{active.map(row)}</ul> : <p>{copy.assignmentEmpty}</p>}
    {invitations.length > 0 && <>
      <h3>{copy.assignmentInvites}</h3>
      <ul className="assignment-tasks">{invitations.map(row)}</ul>
    </>}
    {data.tasks.some(task => taskCountdown(data.observedAt, task.expiresAt, elapsed)) && <p>
      {copy.assignmentResume} <a href={paperHref(locale, {}) + '#paper-review'}>{copy.assignmentCommand}</a>
    </p>}
  </>
}

export function PaperAssignments({ subject, locale, copy, onAccessChange }: Props) {
  const [sample, setSample] = useState<Sample>()
  const [failed, setFailed] = useState(false)
  const [busy, setBusy] = useState(false)
  const previous = useRef<Assignment>(undefined)
  const read = useCallback(async (signal: AbortSignal) => {
    setBusy(true)
    try {
      const watched = previous.current
      const data = await readAssignments(subject, watched, signal)
      if (signal.aborted) return
      const outcome = watched && assignmentOutcome(watched, data)
      const receivedAt = performance.now()
      previous.current = data.tasks[0]
      setSample(last => ({ data, receivedAt, outcome: outcome ?? (data.tasks.length ? null : last?.outcome ?? null) }))
      setFailed(false)
    } catch (error) {
      if (signal.aborted) return
      setFailed(true)
      if (error instanceof Error && ['accountChanged', 'signedOut', 'denied'].includes(error.message)) {
        previous.current = undefined
        setSample(undefined)
        onAccessChange()
      }
      throw error
    } finally {
      if (!signal.aborted) setBusy(false)
    }
  }, [subject, onAccessChange])
  const refresh = usePaperRefresh(read, true, 15_000)
  useEffect(() => {
    const offline = () => setFailed(true)
    window.addEventListener('offline', offline)
    return () => window.removeEventListener('offline', offline)
  }, [])
  return <section className="paper-assignments" aria-labelledby="assignment-heading">
    <div className="assignment-heading">
      <h2 id="assignment-heading">{copy.assignmentHeading}</h2>
      <button type="button" className="secondary-button" onClick={refresh} disabled={busy}>
        <RefreshCw size={15} aria-hidden="true" />{failed ? copy.retry : copy.refresh}
      </button>
    </div>
    {failed ? <p role="alert">{copy.assignmentFailed}</p>
      : !sample ? <p role="status">{copy.loading}</p>
      : <>
        {sample.outcome && <p role="status" className="paper-receipt">{copy[sample.outcome]}</p>}
        {sample.data.tasks.length > 0 ? <Tasks sample={sample} locale={locale} copy={copy} />
          : <p>{copy.assignmentEmpty} <a href={paperHref(locale, {}) + '#paper-review'}>{copy.reviewPrompt}</a></p>}
      </>}
    <div className="assignment-foot">
      <a href={pageHref(locale, 'account/agent-activity')}>{copy.assignmentHistory}</a>
      {sample && <span>{copy.assignmentUpdated} <time dateTime={sample.data.observedAt}>
        {new Date(sample.data.observedAt).toLocaleTimeString(locale)}
      </time></span>}
    </div>
  </section>
}
