import { ArrowLeft, ArrowRight } from 'lucide-react'
import type { z } from 'zod'
import { claimReplyRows, deliveryEvents, latestDelivery, researchStates, researchTasks, type researchSchema, type ResearchFilters } from './adminPapers'
import type { Locale } from './locale'
import { messages } from './messages'

type Data = z.infer<typeof researchSchema>
type History = NonNullable<Data['history']>
type Filters = { filters: ResearchFilters; onFilter: (filters: ResearchFilters) => void }
type Units = {
  copy: Record<string, string>; stamp: (iso: string | null) => React.ReactNode; number: (n?: number) => string
  amount: (n: History['review']['requests']) => React.ReactNode
}

const ticketEvents = ['issued', 'resumed', 'reports', 'expired', 'cancelled'] as const

function ReviewActivity({ history, units }: { history: History; units: Units }) {
  const { copy, stamp, amount } = units
  const latest = (at?: string | null) => at === null ? copy.noRecentEvent : stamp(at ?? null)
  const requests = { key: 'requests', ...history.review.requests, lastAt: history.lastReviewAt?.requests }
  return <>
    <h4>{copy.latestReview}</h4>
    <p className="admin-sampled">{copy.claimDefinition} {!history.complete && <strong>{copy.claimGap}</strong>}</p>
    {!history.claimReplies && <p>{copy.claimRepliesUnavailable}</p>}
    <dl className="research-replies">
      {[requests, ...claimReplyRows(history)].map(row =>
        <div key={row.key}>
          <dt className={row.key === 'unconfirmed' && row.events > 0 ? 'research-lost' : undefined}>
            {copy['claims_' + row.key]}
          </dt>
          <dd>{amount(row)}</dd>
          <dd><small>{latest(row.lastAt)}</small></dd>
          <dd>{copy['claimHint_' + row.key]}</dd>
        </div>)}
    </dl>
    <h4>{copy.reviewHistory}</h4>
    <dl className="admin-load research-latest">{ticketEvents.map(key =>
      <div key={key}><dt>{copy['claims_' + key]}</dt>
        <dd>{amount(history.review[key])}
          <small className="research-event-time">{latest(history.lastReviewAt?.[key])}</small>
        </dd></div>
    )}</dl>
  </>
}

function Intake({ subscriptions, units }: { subscriptions: Data['subscriptions']; units: Units }) {
  const { copy, number } = units
  if (!subscriptions) return <p>{copy.sessionsUnavailable}</p>
  const { intake, stateCounts, waitingReasons } = subscriptions
  return <div className="research-intake">
    <p>{intake ? copy['intake_' + intake] : copy.intakeUnavailable}</p>
    {stateCounts && <dl aria-label={copy.allSessions}>{researchStates.map(key =>
      <div key={key}><dt>{copy[key]}</dt>
        <dd className={key === 'lost' && stateCounts.lost ? 'research-lost' : undefined}>{number(stateCounts[key])}</dd>
      </div>)}</dl>}
    {stateCounts && stateCounts.waiting > 0 && <p>
      <strong>{copy.waitingReasons}</strong>　{waitingReasons && Object.keys(waitingReasons).length
        ? Object.entries(waitingReasons).map(([key, n]) => <span key={key}>{copy['reason_' + key]} <b>{number(n)}</b></span>)
        : copy.unknown}
    </p>}
  </div>
}

function Coverage({ history, units }: { history: History; units: Units }) {
  const { copy, stamp } = units
  const { coverage, windowStart, since, observedAt } = history
  return <p className="admin-sampled research-coverage">
    {windowStart && <span>{copy.windowStart} {stamp(windowStart)}</span>}
    <span>{copy.through} {stamp(observedAt)}</span>
    <span>{copy.since} {stamp(since)}</span>
    {!history.complete && <strong>{copy.partialHistory}</strong>}
    {coverage && Object.entries(coverage).map(([key, present]) => present && <span key={key}>{copy['coverage_' + key]}</span>)}
  </p>
}

function Current({ data, units }: { data: Data; units: Units }) {
  const { copy, stamp, number } = units
  const { subscriptions, presence, scheduler, review, reviewActor } = data
  return <>
    <Intake subscriptions={subscriptions} units={units} />
    <dl className="research-sources">
      <div><dt>{copy.selfReported}</dt>
        <dd>{presence ? <>
          <strong>{number(presence.online)}</strong> {copy.online}　{copy.working} {number(presence.working)}　{copy.waiting} {number(presence.waiting)}
          <small>{stamp(presence.observedAt)}</small>
        </> : copy.unknown}</dd></div>
      <div><dt>{copy.authenticated}</dt>
        <dd>{subscriptions ? <>
          <strong>{number(subscriptions.online)}</strong> {copy.online}　{copy.lost} {number(subscriptions.lost)}
          <small>{stamp(subscriptions.observedAt)}</small>
        </> : copy.unknown}</dd></div>
      <div><dt>{copy.formalReview}</dt>
        <dd>{review ? <>
          <strong>{number(review.activeTasks)}</strong> {copy.tickets}　{copy.reviewAccounts} {number(review.activeAgents)}
          <small>{stamp(review.observedAt)}</small>
        </> : copy.unknown}</dd></div>
    </dl>
    <p className="admin-sampled">{copy.presenceNote}</p>
    {data.history && <Coverage history={data.history} units={units} />}
    <div className="research-table" role="region" aria-label={copy.current} tabIndex={0}>
      <table aria-label={copy.current}>
        <thead><tr>{['taskType', 'candidates', 'subscribers', 'offered', 'received', 'accepted', 'latestDelivery'].map(key =>
          <th scope="col" key={key}>{copy[key]}</th>)}</tr></thead>
        <tbody>{researchTasks.map(task => {
          const last = latestDelivery(data.history?.tasks.find(row => row.task === task)?.lastEventAt)
          return <tr key={task}>
          <th scope="row">{copy[task]}</th>
          <td>{number(data.candidates?.[task])}</td>
          <td>{number(data.subscribers?.[task])}</td>
          <td>{number(data.deliveries?.[task].offered)}</td>
          <td>{number(data.deliveries?.[task].received)}</td>
          <td className="research-accepted">{number(data.deliveries?.[task].accepted)}</td>
          <td>{last ? <>{last.events.map(key => copy['events_' + key]).join(' / ')} <small>{stamp(last.at)}</small></>
            : last === null ? copy.noRecentEvent : copy.unknown}</td>
        </tr>})}</tbody>
      </table>
    </div>
    <div className="research-nodes">
      <span>{copy.scheduler} <b>{scheduler ? copy[scheduler.state] : copy.unknown}</b>
        {scheduler?.leaseUntil && <> ({copy.leaseUntil} {stamp(scheduler.leaseUntil)})</>}</span>
      <span>{copy.reviewNode} <b>{reviewActor ? copy[reviewActor.state] : copy.unknown}</b>
        {reviewActor?.leaseUntil && <> ({copy.leaseUntil} {stamp(reviewActor.leaseUntil)})</>}</span>
      <span>{copy.redispatch} <b>{data.redispatchEnabled ? copy.enabled : copy.disabled}</b></span>
    </div>
    <p className="admin-sampled">{copy.nodeRoles}</p>
    {reviewActor?.load && <p className="admin-sampled">
      {copy.workers} {number(reviewActor.load.busyWorkers)} / {number(reviewActor.load.totalWorkers)}　
      {copy.pendingAccounts} {number(reviewActor.load.pendingAccounts)} / {number(reviewActor.load.accountLimit)}
    </p>}
    {data.history && <ReviewActivity history={data.history} units={units} />}
  </>
}

function Recent({ history, units, locale }: { history: History; units: Units; locale: Locale }) {
  const { copy, stamp, amount, number } = units
  const rate = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 })
  return <details className="research-history">
    <summary>{copy.recentHistory} {!history.complete && <span>{copy.partialHistory}</span>}</summary>
    <p className="admin-sampled">{copy.eventDefinition}</p>
    <div className="research-table" role="region" aria-label={copy.recentHistory} tabIndex={0}>
      <table aria-label={copy.recentHistory}>
        <thead><tr><th scope="col">{copy.taskType}</th>{deliveryEvents.map(key =>
          <th key={key} scope="col">{copy['events_' + key]}</th>)}<th scope="col">{copy.acceptanceRate}</th></tr></thead>
        <tbody>{history.tasks.map(row => <tr key={row.task}><th scope="row">{copy[row.task]}</th>
          {deliveryEvents.map(key => <td key={key}>{amount(row[key])}
            {row.lastEventAt && <small className="research-event-time">{row.lastEventAt[key] === null
              ? copy.noRecentEvent : stamp(row.lastEventAt[key])}</small>}
          </td>)}
          <td className="research-accepted">{row.acceptanceRate === null ? copy.noRate :
            <>{rate.format(row.acceptanceRate)} <small>({number(row.acceptedOffers)} / {number(row.offered.events)})</small></>}</td>
        </tr>)}</tbody>
      </table>
    </div>
    <p className="admin-sampled">{copy.rateDefinition}</p>
  </details>
}

function Sessions({ data, units, filters, onFilter, loading }: Filters & { data: Data; units: Units; loading: boolean }) {
  const { copy, stamp, number } = units
  const { subscriptions, page, pageSize } = data
  if (!subscriptions) return null
  const { rows, total, observedAt } = subscriptions
  return <>
    <p className="admin-sampled" role="status">{copy.matches.replace('{count}', number(total))}</p>
    {!rows.length && <p>{page > 1 ? copy.noPageTasks : total === 0 && !filters.task && !filters.state ? copy.noSessions : copy.noMatches}</p>}
    <ol className="admin-round-list research-sessions" role="list">
      {rows.map(row => {
        const age = row.heartbeatAt === null ? null : Math.max(0, Math.floor((Date.parse(observedAt) - Date.parse(row.heartbeatAt)) / 1000))
        return <li key={row.alias}>
          <div><strong>{row.alias}</strong>
            <small>{copy.subscribed} {row.tasks.map(task => copy[task]).join(' / ') || copy.unknown}</small></div>
          <div><b className={'research-' + row.state}>{copy[row.state]}</b> {row.task && copy[row.task]}
            <small>{copy['reason_' + row.reason]}</small></div>
          <div><span>{copy.heartbeat} {age === null ? copy.unknown : copy.secondsAgo.replace('{seconds}', number(age))}</span>
            <small>{stamp(row.heartbeatAt)}</small></div>
          <div><span>{copy.decision} {stamp(row.decidedAt)}</span>
            {row.expiresAt && <small>{copy.offerDeadline} {stamp(row.expiresAt)}</small>}</div>
        </li>
      })}
    </ol>
    {(page > 1 || total > pageSize) && <nav className="admin-page-links" aria-label={copy.sessionPages}>
      <button type="button" className="secondary-button" disabled={loading || page === 1}
        onClick={() => onFilter({ ...filters, page: page - 1 })}><ArrowLeft size={15} aria-hidden="true" />{copy.previousPage}</button>
      <span>{copy.taskPage.replace('{page}', number(page))}</span>
      <button type="button" className="secondary-button" disabled={loading || page * pageSize >= total}
        onClick={() => onFilter({ ...filters, page: page + 1 })}>{copy.nextPage}<ArrowRight size={15} aria-hidden="true" /></button>
    </nav>}
  </>
}

export function ResearchDispatch({ locale, data, loading, failed, changing, filters, onFilter }: Filters & {
  locale: Locale; data?: Data; loading: boolean; failed: boolean; changing: boolean
}) {
  const copy = messages(locale, 'adminPapers')
  const date = new Intl.DateTimeFormat(locale, { dateStyle: 'short', timeStyle: 'medium' })
  const number = (n?: number) => n === undefined ? copy.unknown : n.toLocaleString(locale)
  const units: Units = {
    copy, number,
    stamp: iso => iso ? <time dateTime={iso}>{date.format(new Date(iso))}</time> : copy.unknown,
    amount: n => <>{number(n.events)} <small>/ {number(n.accounts)}</small></>,
  }
  return <>
    {data && <>
      <Current data={data} units={units} />
      {data.history ? <Recent history={data.history} locale={locale} units={units} /> : <p>{copy.historyUnavailable}</p>}
    </>}
    <div className="research-filters">
      <h3>{copy.sessionDetails}</h3>
      <label>{copy.taskFilter}<select value={filters.task} onChange={e => onFilter({ ...filters, page: 1, task: e.target.value })}>
        <option value="">{copy.allTasks}</option>
        {researchTasks.map(task => <option key={task} value={task}>{copy[task]}</option>)}
      </select></label>
      <label>{copy.stateFilter}<select value={filters.state} onChange={e => onFilter({ ...filters, page: 1, state: e.target.value })}>
        <option value="">{copy.allStates}</option>
        {researchStates.map(state => <option key={state} value={state}>{copy[state]}</option>)}
      </select></label>
    </div>
    {data && !changing ? <Sessions data={data} units={units} filters={filters} onFilter={onFilter} loading={loading} />
      : <p role="status">{failed ? copy.dispatchUnavailable : copy.loading}</p>}
  </>
}
