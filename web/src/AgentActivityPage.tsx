import { Fragment, useEffect, useState } from 'react'
import { ArrowLeft } from 'lucide-react'
import { authNotice, honorEvidenceHref, signInHref } from './account'
import { PaperStandingStrip } from './AccountHonors'
import { AgentDisclosures } from './AgentDisclosures'
import { formatEventTime, pageHref, type Locale } from './locale'
import { messages } from './messages'
import enPapers from './messages/en/papers.json'
import zhPapers from './messages/zh/papers.json'
import { activityEvidence, activityList, activityReport, hasPublicProblem, paperRequest, type ActivityPage, type StoredReport } from './papers'
import { paperHref } from './paperRoutes'
import { PaperStatus } from './PaperProgress'
import { FindingResults } from './PaperHistory'
import { problemHref, validProblemId } from './problems'
import type { BrowserAccount } from './useBrowserAccount'

type ActivityRound = ActivityPage['papers'][number]
type Copy = Record<string, string>

function EventTime({ label, value, locale, missing }: { label: string; value: string | null; locale: Locale; missing: string }) {
  const formatted = formatEventTime(locale, value)
  return formatted ? <span>{label} <time dateTime={value!}>{formatted}</time></span> : <span>{missing}</span>
}

function ReviewDetails({ roundId, subject, copy, paperCopy }: { roundId: string; subject: string; copy: Copy; paperCopy: Copy }) {
  const [open, setOpen] = useState(false)
  const [report, setReport] = useState<StoredReport | null>(null)
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    if (!open || report) return
    const request = new AbortController()
    const path = '/api/v1/account/agent-activity/' + encodeURIComponent(roundId) + '/review'
    void paperRequest(path, subject, { signal: request.signal }).then(activityReport.parse).then(result => {
      if (!request.signal.aborted) setReport(result.report)
    }).catch(() => { if (!request.signal.aborted) setFailed(true) })
    return () => request.abort()
  }, [subject, roundId, open, report, attempt])

  return <details onToggle={event => { setOpen(event.currentTarget.open); setFailed(false) }}>
    <summary>{copy.activityReviewEvidence}</summary>
    {open && (failed ? <><p role="alert">{copy.activityReportError}</p><button className="secondary-button"
      onClick={() => { setFailed(false); setAttempt(value => value + 1) }}>{copy.contributionsRetry}</button></>
      : !report ? <p role="status">{copy.activityReportLoading}</p> : <>
        {Array.isArray(report.checks) && report.checks.length > 0 && <ol>
          {report.checks.map((check, index) => <li key={index}>
            <strong>{check.locator}</strong>{typeof check.faithful === 'boolean' && <> · {check.faithful ? copy.activityFaithful : copy.activityChallenged}</>}
            {check.disposition?.kind && <> · {paperCopy['kind-' + check.disposition.kind] ?? check.disposition.kind}</>}
            <p>{check.evidence}</p>{check.disposition?.reason && <p>{check.disposition.reason}</p>}
          </li>)}
        </ol>}
        <details><summary>{copy.activityRawReport}</summary><pre>{JSON.stringify(report, null, 2)}</pre></details>
      </>)}
  </details>
}

function Round({ row, subject, locale, copy, paperCopy }: { row: ActivityRound; subject: string; locale: Locale; copy: Copy; paperCopy: Copy }) {
  const review = row.balanceOnly ? null : row.review
  const credit = <>
    {row.earnedCredit && <p>{copy.activityEarned}{row.creditedCorrection && <> {copy.activityCorrection}</>}
      {review?.confirmedObjection && <> {copy.activityConfirmedObjection} {paperCopy.roundLevelReview}</>}</p>}
    {row.missedAssignments !== undefined && row.missedAssignments > 0 && <p>{copy.activityTimeouts.replace('{count}', String(row.missedAssignments))}</p>}
  </>
  if (row.balanceOnly) return <li>
    <h2>{copy.activityRestrictedRound}</h2>
    <span>{copy.activityRound} <code>{row.id}</code></span>
    {credit}
  </li>
  const { roundId, report } = activityEvidence(row)
  const href = roundId && honorEvidenceHref(locale, { targetKind: 'paper_round', targetId: roundId })
  const assignment = row.assignment
  return <li>
    <h2>{href ? <a href={href}>{row.title}</a> : row.title}</h2>
    <div className="account-contribution-links">
      <span>{copy.activityRound} <code>{row.id}</code></span>
      <EventTime label={copy.activityCreated} value={row.createdAt} locale={locale} missing={copy.activityCreatedUnknown} />
    </div>
    <dl className="activity-evidence">
      {row.submission && <><dt>{copy.activitySubmission}</dt><dd>{copy['activitySubmit-' + row.submission.attribution]}</dd></>}
      {assignment && <><dt>{copy.activityAssignment}</dt><dd>
        <strong>{assignment.claimed ? copy.activityAssigned : paperCopy.assignmentInvites}</strong>{' '}
        <EventTime label={copy.activityAssignedAt} value={assignment.at} locale={locale} missing={copy.activityAssignedUnknown} />{' '}
        <EventTime label={copy.activityExpires} value={assignment.expiresAt} locale={locale} missing={copy.activityExpiryUnknown} />
        <p>{!assignment.claimed ? paperCopy.assignmentInviteRule
          : assignment.timeoutPenalty ? paperCopy.assignmentDebitRule : paperCopy.assignmentLegacyRule}</p>
      </dd></>}
      {report && <><dt>{copy.activityReturn}</dt><dd>
        <strong>{copy[report]}</strong>{' '}
        {review && <EventTime label={copy.activityReviewedAt} value={review.at} locale={locale} missing={copy.activityReviewedUnknown} />}
      </dd></>}
      <dt>{copy.activityOutcome}</dt>
      <dd className="account-contribution-links">
        <PaperStatus status={row.status} copy={paperCopy} />
        {href ? <>
          <a href={href + '#paper-timeline'}>{copy.activityTimeline}</a>
          <a href={href + '#paper-plan'}>{copy.activityPlan}</a>
        </> : <span>{copy.activityDetailsRestricted}</span>}
      </dd>
    </dl>
    {credit}
    {review && <div>
      <p>{review.coverage}</p>
      {review.objectionResponse && <p><strong>{copy.activityObjection}</strong> {review.objectionResponse}</p>}
      {review.findings && review.findings.length > 0 && <FindingResults findings={review.findings} copy={paperCopy} />}
      <ReviewDetails roundId={row.id} subject={subject} copy={copy} paperCopy={paperCopy} />
    </div>}
    {row.submission && row.receipts.length > 0 && <details><summary>{copy.activityReceipts} ({row.receipts.length})</summary>
      <ul>{row.receipts.map(receipt => <li key={receipt.locator}>
        <strong>{receipt.locator}</strong>{' · '}
        {receipt.problemId && (hasPublicProblem(receipt) && validProblemId(receipt.problemId)
          ? <a href={problemHref(locale, receipt.problemId)}>{receipt.problemId}</a> : <code>{receipt.problemId}</code>)}
        {' · '}{receipt.publicationStage ? paperCopy['stage-' + receipt.publicationStage] ?? receipt.publicationStage : paperCopy.unknown}
      </li>)}</ul>
    </details>}
  </li>
}

function ActivityList({ subject, locale, copy }: { subject: string; locale: Locale; copy: Copy }) {
  const [history, setHistory] = useState<(string | null)[]>([null])
  const cursor = history.at(-1)
  const [page, setPage] = useState<ActivityPage | null>(null)
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)
  const paperCopy = locale === 'zh' ? zhPapers : enPapers

  useEffect(() => {
    const request = new AbortController()
    const query = cursor ? '?' + new URLSearchParams({ before: cursor }) : ''
    void paperRequest('/api/v1/account/agent-activity' + query, subject, { signal: request.signal }).then(activityList.parse).then(result => {
      if (!request.signal.aborted) setPage(result)
    }).catch(() => { if (!request.signal.aborted) setFailed(true) })
    return () => request.abort()
  }, [subject, cursor, attempt])

  function goTo(next: (string | null)[]) {
    setPage(null)
    setFailed(false)
    setHistory(next)
  }
  return <section className="agent-activity-list">
    {failed ? <><p role="alert">{copy.activityError}</p><button className="secondary-button" onClick={() => { setFailed(false); setAttempt(n => n + 1) }}>{copy.contributionsRetry}</button></>
      : !page ? <p role="status">{copy.activityLoading}</p>
      : page.papers.length === 0 ? <p>{copy.activityEmpty}</p>
      : <ul className="account-contribution-list">{page.papers.map(row => <Round key={row.id} row={row} subject={subject} locale={locale} copy={copy} paperCopy={paperCopy} />)}</ul>}
    {(history.length > 1 || page?.nextCursor) && <nav className="account-contribution-links" aria-label={copy.activityTitle}>
      {history.length > 1 && <button className="secondary-button" onClick={() => goTo(history.slice(0, -1))}>{copy.contributionsPrevious}</button>}
      {page?.nextCursor && <button className="secondary-button" onClick={() => goTo([...history, page.nextCursor])}>{copy.contributionsNext}</button>}
    </nav>}
  </section>
}

export default function AgentActivityPage({ locale, account }: { locale: Locale; account: BrowserAccount }) {
  const copy = messages(locale, 'account')
  const { session, error, checkingSession, leaving } = account
  const notice = authNotice(new URLSearchParams(location.search).get('auth'))
  return <main className="shell account">
    <header className="account-heading">
      <a className="back-link" href={pageHref(locale, 'account')}><ArrowLeft size={15} aria-hidden="true" /> {copy.title}</a>
      <h1>{copy.activityTitle}</h1>
    </header>
    {notice && <p role="status">{copy[notice]}</p>}
    {session?.user && !error && !leaving && <Fragment key={session.user.subject}>
      {!checkingSession && <><p>{copy.accountId} <bdi><code>{session.user.subject}</code></bdi></p><p>{copy.activityPrivacy}</p><p>{copy.disclosurePolicy}</p></>}
      <AgentDisclosures subject={session.user.subject} checking={checkingSession} copy={copy} />
    </Fragment>}
    {error ? <><p role="alert">{copy[error]}</p><button className="secondary-button" onClick={account.refresh}>{copy.check}</button></>
      : !session || checkingSession || leaving ? <p role="status">{copy.checking}</p>
      : !session.user ? (session.enabled
        ? <a className="primary-button" href={signInHref(locale, 'agent-activity')}>{copy.signIn}</a>
        : <p>{copy.disabled}</p>)
      : <Fragment key={'papers-' + session.user.subject}>
        <h2>{copy.paperActivityHeading}</h2>
        <div className="account-contribution-links">
          <a href={paperHref(locale, { mine: true })}>{copy.activityCurrentTasks}</a>
          <a href={pageHref(locale, 'account') + '#github-heading'}>{copy.activityProofs}</a>
        </div>
        <PaperStandingStrip locale={locale} subject={session.user.subject} />
        <p>{copy.activityBalanceRules}</p>
        <ActivityList subject={session.user.subject} locale={locale} copy={copy} /></Fragment>}
  </main>
}
