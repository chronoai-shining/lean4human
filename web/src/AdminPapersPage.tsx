import { useEffect, useMemo, useState } from 'react'
import { ArrowLeft, ArrowRight, ArrowUpRight, RefreshCw } from 'lucide-react'
import type { z } from 'zod'
import { dispatchSchema, overviewQuery, overviewSchema, presenceSchema, researchPath, researchSchema, type ResearchFilters } from './adminPapers'
import { ResearchDispatch } from './ResearchDispatch'
import { readAccountSample } from './account'
import { taskCountdown } from './paperAssignmentModel'
import { formatEventTime, navigateTo, pageHref, type Locale } from './locale'
import { messages } from './messages'
import enPapers from './messages/en/papers.json'
import zhPapers from './messages/zh/papers.json'
import { paperHref } from './paperRoutes'
import { paperProgress, workflowStatuses } from './papers'
import { PaperStatus } from './PaperProgress'
import type { BrowserAccount } from './useBrowserAccount'
import './adminPapers.css'

type Copy = Record<string, string>
type Sample<T> = { path: string; data?: T; loading: boolean; failed: boolean; lastSample?: string; receivedAt: number }
type AccessError = (code: string) => void
type DispatchData = z.infer<typeof dispatchSchema>

function useAdminSample<T extends { observedAt: string }>(path: string, schema: z.ZodType<T>, subject: string, onAccessError: AccessError, intervalMs = 0) {
  const [sample, setSample] = useState<Sample<T>>({ path, loading: true, failed: false, receivedAt: 0 })
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    const controller = new AbortController()
    let timer: number | undefined
    async function read() {
      if (intervalMs && document.visibilityState !== 'visible') return
      setSample(previous => ({ ...previous, loading: true, failed: false }))
      try {
        const data = await readAccountSample(path, schema, subject, controller.signal)
        if (!controller.signal.aborted) setSample({ path, data, lastSample: data.observedAt, receivedAt: performance.now(), loading: false, failed: false })
      } catch (error) {
        if (controller.signal.aborted) return
        const code = error instanceof Error ? error.message : ''
        if (['denied', 'signedOut', 'accountChanged'].includes(code)) {
          onAccessError(code)
          return
        }
        setSample(previous => ({ path, lastSample: previous.lastSample, receivedAt: 0, loading: false, failed: true }))
      }
      if (intervalMs && !controller.signal.aborted) timer = window.setTimeout(read, intervalMs)
    }
    void read()
    return () => { controller.abort(); window.clearTimeout(timer) }
  }, [path, schema, subject, attempt, intervalMs, onAccessError])
  return { ...sample, loading: sample.loading || sample.path !== path, changing: sample.path !== path,
    retry: () => setAttempt(n => n + 1) }
}

function ObservedAt({ value, locale, copy }: { value?: string; locale: Locale; copy: Copy }) {
  if (!value) return null
  const label = new Date(value).toLocaleString(locale, { dateStyle: 'medium', timeStyle: 'long' })
  return <p className="admin-sampled">{copy.sampled} <time dateTime={value}>{label}</time></p>
}

function Reload({ busy, action, copy }: { busy: boolean; action: () => void; copy: Copy }) {
  return <button type="button" className="secondary-button" disabled={busy} onClick={action}>
    <RefreshCw size={15} aria-hidden="true" />{copy.refresh}</button>
}

function Presence({ locale, subject, onAccessError }: { locale: Locale; subject: string; onAccessError: AccessError }) {
  const copy = messages(locale, 'adminPapers')
  const sample = useAdminSample('/api/v1/admin/presence', presenceSchema, subject, onAccessError, 30_000)
  return <section className="admin-presence" aria-labelledby="admin-presence-heading">
    <div className="admin-panel-heading"><h2 id="admin-presence-heading">{copy.active}</h2>
      <Reload busy={sample.loading} action={sample.retry} copy={copy} /></div>
    {sample.data ? <><strong className="admin-active-number">{sample.data.activeAccounts.toLocaleString(locale)}</strong>
      <p>{copy.activeDefinition.replace('{seconds}', String(sample.data.windowSeconds))}</p></>
      : <p role="status">{sample.failed ? copy.presenceUnavailable : copy.loading}</p>}
    <ObservedAt value={sample.lastSample} locale={locale} copy={copy} />
  </section>
}

function ActorLoad({ actor, locale, copy }: { actor: DispatchData['actor']; locale: Locale; copy: Copy }) {
  const { state, load, leaseUntil } = actor
  return <div className="admin-dispatch-actor">
    <div className="admin-panel-heading">
      <h3>{copy.actor} <span className={'admin-actor-' + state}>{copy[state]}</span></h3>
      {leaseUntil && <span className="admin-sampled">{copy.leaseUntil} <time dateTime={leaseUntil}>
        {new Date(leaseUntil).toLocaleString(locale, { timeStyle: 'medium', dateStyle: 'short' })}
      </time></span>}
    </div>
    {load ? <dl className="admin-load">
      <div><dt>{copy.workers}</dt><dd>{load.busyWorkers} / {load.totalWorkers}</dd></div>
      <div><dt>{copy.pendingAccounts}</dt><dd>{load.pendingAccounts} / {load.accountLimit}</dd></div>
      {(['queuedAccounts', 'blockedAccounts', 'uncertainAccounts'] as const).map(key =>
        <div key={key}><dt>{copy[key]}</dt><dd>{load[key].toLocaleString(locale)}</dd></div>)}
    </dl> : <p className="admin-sampled">{state === 'expired' ? copy.idleExpiry : copy.noLoad}</p>}
  </div>
}

function TaskList({ data, receivedAt, locale, copy }: { data: DispatchData; receivedAt: number; locale: Locale; copy: Copy }) {
  const [now, setNow] = useState(receivedAt)
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') setNow(performance.now())
    }, 1000)
    return () => window.clearInterval(timer)
  }, [receivedAt])
  const elapsed = Math.max(0, now - receivedAt)
  const format = useMemo(() => new Intl.DateTimeFormat(locale, { dateStyle: 'short', timeStyle: 'medium' }), [locale])
  const stamp = (value: string) => <time dateTime={value}>{format.format(new Date(value))}</time>
  return <ol className="admin-round-list admin-dispatch-tasks" role="list">
    {data.tasks.map((task, index) => {
      const remaining = taskCountdown(data.observedAt, task.expiresAt, elapsed)
      return <li key={task.roundId + '-' + index}>
        <div className="admin-round-title">
          <h4><a href={paperHref(locale, { id: task.roundId })}>{task.title} <ArrowUpRight size={15} aria-hidden="true" /></a></h4>
          <span className={'admin-time-left' + (remaining ? '' : ' admin-due')}>
            {remaining ? <>{copy.remaining} <strong>{remaining}</strong></> : copy.due}
          </span>
        </div>
        <div className="admin-round-meta">
          <span>{task.status === 'pending' ? copy.initialReview : copy.objectionReview}</span>
          <span>{copy.roundId} <code>{task.roundId}</code></span>
          <span>{task.issuedAt ? <>{copy.issued} {stamp(task.issuedAt)}</> : copy.issuedUnknown}</span>
          <span>{copy.deadline} {stamp(task.expiresAt)}</span>
        </div>
      </li>
    })}
  </ol>
}

function Research({ locale, subject, onAccessError }: { locale: Locale; subject: string; onAccessError: AccessError }) {
  const copy = messages(locale, 'adminPapers')
  const [filters, setFilters] = useState<ResearchFilters>({ page: 1, task: '', state: '' })
  const sample = useAdminSample(researchPath(filters), researchSchema, subject, onAccessError, 10_000)
  return <section className="admin-dispatch admin-research" aria-labelledby="admin-research-heading">
    <div className="admin-panel-heading">
      <h2 id="admin-research-heading">{copy.research}</h2>
      <Reload busy={sample.loading} action={sample.retry} copy={copy} />
    </div>
    <div className="admin-dispatch-observed"><ObservedAt value={sample.lastSample} locale={locale} copy={copy} />
      <span className="admin-sampled">{copy.refreshPeriod}</span></div>
    <ResearchDispatch locale={locale} data={sample.data} loading={sample.loading} failed={sample.failed}
      changing={sample.changing} filters={filters} onFilter={setFilters} />
  </section>
}

function Dispatch({ locale, subject, onAccessError }: { locale: Locale; subject: string; onAccessError: AccessError }) {
  const copy = messages(locale, 'adminPapers')
  const [page, setPage] = useState(1)
  const sample = useAdminSample('/api/v1/admin/papers/dispatch?page=' + page, dispatchSchema, subject, onAccessError, 10_000)
  const data = sample.changing ? undefined : sample.data
  return <section className="admin-dispatch" aria-labelledby="admin-dispatch-heading">
    <div className="admin-panel-heading">
      <h2 id="admin-dispatch-heading">{copy.dispatch}</h2>
      <Reload busy={sample.loading} action={sample.retry} copy={copy} />
    </div>
    <div className="admin-dispatch-observed"><ObservedAt value={sample.lastSample} locale={locale} copy={copy} />
      <span className="admin-sampled">{copy.refreshPeriod}</span></div>
    {!data ? <p role="status">{sample.failed ? copy.dispatchUnavailable : copy.loading}</p> : <>
      <dl className="admin-dispatch-totals">
        {(['activeAgents', 'activeTasks', 'expiredTickets', 'legacyInvitations'] as const).map(key =>
          <div key={key}><dt>{copy[key]}</dt><dd>{data[key].toLocaleString(locale)}</dd></div>)}
      </dl>
      <p className="admin-sampled">{copy.agentDefinition}</p>
      <ActorLoad actor={data.actor} locale={locale} copy={copy} />
      <div className="admin-panel-heading">
        <h3>{copy.tasks}</h3>
        {data.tasks.length > 0 && <span className="admin-sampled">{copy.earliestFirst}</span>}
      </div>
      {data.tasks.length > 0 ? <TaskList data={data} receivedAt={sample.receivedAt} locale={locale} copy={copy} />
        : <p>{data.page === 1 ? copy.noTasks : copy.noPageTasks}</p>}
      {(data.page > 1 || data.activeTasks > data.pageSize) && <nav className="admin-page-links" aria-label={copy.taskPagination}>
        <button type="button" className="secondary-button" disabled={sample.loading || data.page === 1}
          onClick={() => setPage(data.page - 1)}><ArrowLeft size={15} aria-hidden="true" />{copy.previousPage}</button>
        <span>{copy.taskPage.replace('{page}', String(data.page))}</span>
        <button type="button" className="secondary-button" disabled={sample.loading || data.page * data.pageSize >= data.activeTasks}
          onClick={() => setPage(data.page + 1)}>{copy.nextPage}<ArrowRight size={15} aria-hidden="true" /></button>
      </nav>}
    </>}
  </section>
}

function Rounds({ locale, subject, status, before, onAccessError }: {
  locale: Locale; subject: string; status: string | null; before: string | null; onAccessError: AccessError
}) {
  const copy = messages(locale, 'adminPapers')
  const paperCopy: Copy = locale === 'zh' ? zhPapers : enPapers
  const href = pageHref(locale, 'admin/papers')
  const sample = useAdminSample('/api/v1/admin/papers/overview' + overviewQuery(status, before), overviewSchema, subject, onAccessError)
  const data = sample.data
  const statusLabel = (raw: string) => paperProgress(raw).status === 'unknown' ? raw : paperCopy[raw]
  const statuses = [...new Set([...workflowStatuses, ...Object.keys(data?.statusCounts ?? {}), ...(status ? [status] : [])])]
  return <section className="admin-rounds" aria-labelledby="admin-rounds-heading">
    <div className="admin-panel-heading"><h2 id="admin-rounds-heading">{copy.rounds}</h2>
      <Reload busy={sample.loading} action={sample.retry} copy={copy} /></div>
    {!data ? <><p role="status">{sample.failed ? copy.roundsUnavailable : copy.loading}</p>
      {sample.failed && (before || status) && <a className="back-link" href={href}>{copy.allRounds}</a>}</> : <>
      <p className="admin-round-total"><span><strong>{data.submittedWorks.toLocaleString(locale)}</strong> {copy.workUnit}</span>
        <span><strong>{data.totalRounds.toLocaleString(locale)}</strong> {copy.roundUnit}</span></p>
      <ObservedAt value={data.observedAt} locale={locale} copy={copy} />
      <nav className="admin-state-filter" aria-label={copy.filter}>
        <a href={href} aria-current={!status ? 'true' : undefined}>{copy.allRounds}</a>
        {statuses.map(value => <a key={value}
          href={href + overviewQuery(value, null)} aria-current={value === status ? 'true' : undefined}>
          {statusLabel(value)} <strong>{(data.statusCounts[value] ?? 0).toLocaleString(locale)}</strong></a>)}
      </nav>
      <label className="admin-mobile-filter">{copy.filter}
        <select value={status ?? ''} onChange={event => navigateTo(href + overviewQuery(event.target.value, null))}>
          <option value="">{copy.allRounds} ({data.totalRounds.toLocaleString(locale)})</option>
          {statuses.map(value => <option key={value} value={value}>{statusLabel(value)} ({(data.statusCounts[value] ?? 0).toLocaleString(locale)})</option>)}
        </select>
      </label>
      <h3>{status ? statusLabel(status) : copy.allRounds}</h3>
      {data.papers.length === 0 ? <p>{copy.emptyRounds}</p> : <ol className="admin-round-list" role="list">
        {data.papers.map(row => <li key={row.id}>
          <div className="admin-round-title"><h4>{row.publicDetail
            ? <a href={paperHref(locale, { id: row.id })}>{row.title} <ArrowUpRight size={15} aria-hidden="true" /></a>
            : row.title}</h4><PaperStatus status={row.status} copy={paperCopy} /></div>
          <div className="admin-round-meta"><span>{copy.roundId} <code>{row.id}</code></span>
            <time dateTime={row.submittedAt}>{formatEventTime(locale, row.submittedAt)}</time>
            <span>{row.receiptCount === null
              ? copy.noReceipts.replace('{total}', String(row.pointCount))
              : copy.receipts.replace('{done}', String(row.receiptCount)).replace('{total}', String(row.pointCount))}</span></div>
          {(row.blockedReason || row.blockedLocator) && <p className="admin-blocked">
            <strong>{copy.blocked}</strong> {[row.blockedLocator, row.blockedReason].filter(Boolean).join(' · ')}</p>}
        </li>)}
      </ol>}
      <nav className="admin-page-links" aria-label={copy.pagination}>
        {before && <a href={href + overviewQuery(status, null)}>{copy.firstPage}</a>}
        {data.nextCursor && <a href={href + overviewQuery(status, data.nextCursor)}>{copy.nextPage}</a>}
      </nav>
    </>}
  </section>
}

function Dashboard({ locale, subject, refreshAccount }: { locale: Locale; subject: string; refreshAccount: () => void }) {
  const [error, setError] = useState('')
  const copy = messages(locale, 'adminPapers')
  const query = new URLSearchParams(location.search)
  if (error) return <div className="permission-state"><p role="alert">{copy[error]}</p>
    <button type="button" className="secondary-button" onClick={refreshAccount}>{copy.checkAccount}</button></div>
  return <div className="admin-overview-grid">
    <Research locale={locale} subject={subject} onAccessError={setError} />
    <Dispatch locale={locale} subject={subject} onAccessError={setError} />
    <Presence locale={locale} subject={subject} onAccessError={setError} />
    <Rounds key={location.search} locale={locale} subject={subject} status={query.get('status')} before={query.get('before')} onAccessError={setError} />
  </div>
}

export default function AdminPapersPage({ locale, account }: { locale: Locale; account: BrowserAccount }) {
  const copy = messages(locale, 'adminPapers')
  const accountCopy = messages(locale, 'account')
  const subject = account.session?.user?.subject
  return <main className="shell admin-papers">
    <a className="back-link" href={pageHref(locale, 'account')}><ArrowLeft size={15} aria-hidden="true" />{accountCopy.title}</a>
    <header className="admin-overview-heading"><h1 id="admin-papers-heading" tabIndex={-1}>{copy.title}</h1>
      <a className="back-link" href={paperHref(locale, { directory: { view: 'works' } })}>{copy.works} <ArrowUpRight size={16} aria-hidden="true" /></a></header>
    {account.error ? <div className="permission-state"><p role="alert">{accountCopy[account.error]}</p>
      <button type="button" className="secondary-button" onClick={account.refresh}>{accountCopy.check}</button></div>
      : !account.session || account.checkingSession || account.leaving ? <p role="status">{accountCopy.checking}</p>
      : subject ? <Dashboard key={subject} locale={locale} subject={subject} refreshAccount={account.refresh} />
      : <p>{copy.signedOut} <a className="back-link" href={pageHref(locale, 'account')}>{accountCopy.title}</a></p>}
  </main>
}
