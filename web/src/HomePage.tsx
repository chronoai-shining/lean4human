import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { ArrowRight, Award, BookOpen, EyeOff, FileSearch, Pickaxe, ScanLine, ScrollText, TrendingUp, Trophy } from 'lucide-react'
import { agentQuickstartId, pageHref } from './locale'
import type { Locale } from './locale'
import { OriginByline, ProblemContext, ProblemTags, TagIcon } from './ProblemContext'
import { messages } from './messages'
import { VoteButton, VoteCount } from './ProblemVote'
import {
  allProblems, catalogHref, problemHref, proofStatuses, readVerifiedExample, watchCatalogOverview,
} from './problems'
import type { CatalogOverviewState, ProblemSummary } from './problems'
import { ProblemVoteError, watchHotProblems, voteForProblem } from './hotProblems'
import type { HotProblem } from './hotProblems'
import { InlineInscriptionBadge } from './DiscoveryInscription'
import { AgentQuickstart } from './AgentQuickstart'
import { FrontierMosaic, statusHref } from './FrontierMosaic'
import { MathObservatory3D } from './MathObservatory3D'
import type { BrowserAccount } from './useBrowserAccount'
import './home.css'

type FeedRequest = { locale: Locale; subject: string | null }
type Settled = 'proved' | 'disproved'
// undefined while loading, null when the catalog has no example with this result.
type Example = ProblemSummary | null | undefined | 'error'

function useVerifiedExample(locale: Locale, status: Settled) {
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<{ locale: Locale; attempt: number; example: Exclude<Example, undefined> }>()
  useEffect(() => {
    const request = new AbortController()
    void readVerifiedExample(locale, status, request.signal).then(
      example => { if (!request.signal.aborted) setLoaded({ locale, attempt, example }) },
      () => { if (!request.signal.aborted) setLoaded({ locale, attempt, example: 'error' }) },
    )
    return () => request.abort()
  }, [locale, status, attempt])
  const example: Example = loaded?.locale === locale && loaded.attempt === attempt ? loaded.example : undefined
  return { example, retry: () => setAttempt(value => value + 1) }
}

function VerifiedExample({ locale, status, example, retry }: { locale: Locale; status: Settled; example: Example; retry: () => void }) {
  const copy = messages(locale, 'home')
  const statusText = messages(locale, 'problems')[status]
  if (example === null) return null
  if (example === undefined) return <li role="status">{copy.loadingExample.replace('{status}', statusText)}</li>
  if (example === 'error') return <li role="alert">
    {copy.exampleError.replace('{status}', statusText)}{' '}
    <button type="button" className="home-retry" onClick={retry}>{copy.retry}</button>
  </li>

  return <li className="home-example">
    <a className="home-problem-title" href={problemHref(locale, example.problemId)}>{example.title}</a>
    <OriginByline locale={locale} origin={example.literature?.origin} articleHref={problemHref(locale, example.problemId)} />
    <InlineInscriptionBadge locale={locale} status={example.status} inscription={example.inscription} />
    <ProblemContext literature={example.literature} locale={locale} status={example.status} />
    <ProblemTags locale={locale} tags={example.tags} literature={example.literature} />
  </li>
}

function VerifiedExamples({ locale, proved, disproved }: {
  locale: Locale; proved: ReturnType<typeof useVerifiedExample>; disproved: ReturnType<typeof useVerifiedExample>
}) {
  const copy = messages(locale, 'home')
  const problemCopy = messages(locale, 'problems')
  return <section className="home-examples" aria-labelledby="examples-heading">
    <div className="home-section-title"><Award size={18} aria-hidden="true" /><h2 id="examples-heading">{copy.examples}</h2></div>
    <p className="home-section-note">{copy.examplesIntro}</p>
    <ul className="home-example-list">
      <VerifiedExample locale={locale} status="proved" example={proved.example} retry={proved.retry} />
      <VerifiedExample locale={locale} status="disproved" example={disproved.example} retry={disproved.retry} />
    </ul>
    <p className="home-no-examples">{copy.noExamples}</p>
    <nav className="home-collections" aria-label={copy.browseStatus}>
      <a href={catalogHref(locale, allProblems)}><BookOpen size={15} aria-hidden="true" />{problemCopy.all}</a>
      {proofStatuses.map(status => <a key={status} href={statusHref(locale, status)}>
        <TagIcon category="status" tagKey={status} />{problemCopy[status]}
      </a>)}
    </nav>
  </section>
}

// The catalog actor publishes a snapshot every 10 minutes. Keep the last good
// counts on screen while a newer snapshot is pending or a refresh fails.
export function LedgerTelemetry({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'home')
  const problemCopy = messages(locale, 'problems')
  const shellCopy = messages(locale, 'shell')
  const [{ snapshot, status }, setState] = useState<CatalogOverviewState>({ snapshot: null, status: 'loading' })
  const watcher = useRef<ReturnType<typeof watchCatalogOverview> | null>(null)
  useEffect(() => {
    const view = watchCatalogOverview(setState)
    watcher.current = view
    return () => {
      view.stop()
      watcher.current = null
    }
  }, [])

  const number = new Intl.NumberFormat(locale)
  const date = new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'short' })
  // An API that predates updatedAt still returns valid counts without a time.
  const updatedAt = snapshot?.updatedAt
  const total = snapshot ? (new Intl.PluralRules(locale).select(snapshot.totalProblems) === 'one' ? copy.ledgerTotalOne : copy.ledgerTotalOther)
    .replace('{count}', number.format(snapshot.totalProblems)) : copy.ledgerAll
  const stats = [
    { key: 'unprovedProblems', status: 'unproved', label: problemCopy.unproved },
    { key: 'provedProblems', status: 'proved', label: problemCopy.verdictProved },
    { key: 'disprovedProblems', status: 'disproved', label: problemCopy.verdictDisproved },
  ] as const
  const value = (icon: ReactNode, count?: number) => <span className="home-stat-value" data-pending={count === undefined || undefined}>
    {icon}{count === undefined ? '—' : number.format(count)}
  </span>
  const retry = <button type="button" className="home-retry" onClick={() => void watcher.current?.refresh()}>{copy.retry}</button>

  return <section className="home-ledger" aria-labelledby="ledger-heading" aria-busy={status === 'loading'}>
    <header className="home-ledger-header">
      <div className="home-ledger-title">
        <h2 id="ledger-heading">{copy.ledgerTitle}</h2>
        <a className="home-ledger-total" href={catalogHref(locale, allProblems)}>{total}<ArrowRight size={14} aria-hidden="true" /></a>
      </div>
      <p className="home-ledger-time">
        <span>{copy.ledgerSchedule}</span>
        {updatedAt && <span>{copy.ledgerUpdated} <time dateTime={updatedAt}>{date.format(new Date(updatedAt))}</time></span>}
        {!snapshot && status === 'loading' && <span role="status">{copy.ledgerLoading}</span>}
      </p>
    </header>
    {/* Reuses this ledger's snapshot; an unavailable ledger shows its own notice instead. */}
    {(snapshot || status !== 'error') && <FrontierMosaic locale={locale} overview={snapshot} variant="inline" />}
    {snapshot && status === 'delayed' && <p className="home-ledger-notice" role="status">{copy.ledgerDelayed}</p>}
    {snapshot && status === 'error' && <p className="home-ledger-notice"><span role="status">{copy.ledgerStale}</span> {retry}</p>}
    {!snapshot && status === 'error'
      ? <p className="home-ledger-unavailable"><span role="status">{copy.ledgerUnavailable}</span> {retry}</p>
      : <div className="home-ledger-body">
        <ul className="home-ledger-stats" aria-label={copy.browseStatus}>
          {stats.map(stat => <li key={stat.key}>
            <a href={statusHref(locale, stat.status)}>
              {value(<TagIcon category="status" tagKey={stat.status} />, snapshot?.[stat.key])}
              <span className="home-stat-label">{stat.label}</span>
            </a>
          </li>)}
        </ul>
        <a className="home-ledger-discoverers" href={pageHref(locale, 'leaderboard')}>
          {value(<Award size={15} aria-hidden="true" />, snapshot?.inscribedDiscoverers)}
          <span className="home-stat-label">{copy.statDiscoverers}</span>
          <span className="home-ledger-cue">{shellCopy.leaderboard}<ArrowRight size={14} aria-hidden="true" /></span>
        </a>
      </div>}
  </section>
}

// Four acts from a charted paper to an inscribed name. Items that reuse a
// result or follow from a main item stop at a link receipt, as the note says.
function DiscoveryJourney({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'home')
  const shellCopy = messages(locale, 'shell')
  const number = new Intl.NumberFormat(locale, { minimumIntegerDigits: 2 })
  const steps = [
    { icon: FileSearch, title: copy.stepChart, text: copy.stepChartText },
    { icon: EyeOff, title: copy.stepReview, text: copy.stepReviewText },
    { icon: ScanLine, title: copy.stepAssay, text: copy.stepAssayText },
    { icon: Award, title: copy.stepInscribe, text: copy.stepInscribeText },
  ]
  const links = [
    { icon: FileSearch, label: shellCopy.papers, href: pageHref(locale, 'papers') },
    { icon: Pickaxe, label: shellCopy.problems, href: pageHref(locale, 'problems') },
    { icon: Trophy, label: shellCopy.leaderboard, href: pageHref(locale, 'leaderboard') },
    { icon: ScrollText, label: copy.storyLink, href: pageHref(locale, 'story') },
  ]
  return <section className="home-journey" aria-labelledby="journey-heading">
    <h2 id="journey-heading" className="engraved-label">{copy.journeyTitle}</h2>
    <ol className="home-steps">
      {steps.map(({ icon: Icon, title, text }, index) => <li className="home-step" key={index}>
        <span className="home-step-number" aria-hidden="true">{number.format(index + 1)}</span>
        <Icon className="home-step-icon" size={20} strokeWidth={1.75} aria-hidden="true" />
        <h3>{title}</h3>
        <p>{text}</p>
      </li>)}
    </ol>
    <div className="home-journey-footer">
      <p className="home-journey-branch">{copy.journeyBranch}</p>
      <nav className="home-journey-links" aria-label={copy.journeyLinks}>
        {links.map(({ icon: Icon, label, href }) => <a key={href} href={href}>
          <Icon size={15} aria-hidden="true" />{label}<ArrowRight size={14} aria-hidden="true" />
        </a>)}
      </nav>
    </div>
  </section>
}

export function HomePage({ locale, account }: { locale: Locale; account: BrowserAccount }) {
  const copy = messages(locale, 'home')
  const proved = useVerifiedExample(locale, 'proved')
  const disproved = useVerifiedExample(locale, 'disproved')
  const examples = <VerifiedExamples key={locale} locale={locale} proved={proved} disproved={disproved} />
  const number = new Intl.NumberFormat(locale)
  const subject = account.session?.user?.subject ?? null
  const feedWatcher = useRef<ReturnType<typeof watchHotProblems> | null>(null)
  const [loadedFeed, setFeed] = useState<(FeedRequest & { problems: HotProblem[]; requiresSignIn: boolean }) | null>(null)
  const [failed, setFailed] = useState<FeedRequest | null>(null)
  const [submitting, setSubmitting] = useState<string | null>(null)
  const [notice, setNotice] = useState<{ subject: string; message: string } | null>(null)
  const voteRequest = useRef<AbortController | null>(null)
  const feed = loadedFeed?.locale === locale && loadedFeed.subject === subject ? loadedFeed : null
  const loadFailed = failed?.locale === locale && failed.subject === subject
  const currentFeed = feed !== null && !loadFailed
  const refreshing = !feed && !loadFailed
  const requiresSignIn = currentFeed && feed.requiresSignIn

  useEffect(() => {
    const watcher = watchHotProblems(locale, subject, result => {
      setFailed(null)
      setFeed({ locale, subject, ...result })
    }, () => setFailed({ locale, subject }))
    feedWatcher.current = watcher
    return () => {
      watcher.stop()
      feedWatcher.current = null
    }
  }, [locale, subject])

  useEffect(() => {
    setSubmitting(null)
    setNotice(null)
    return () => {
      voteRequest.current?.abort()
      voteRequest.current = null
    }
  }, [subject])

  const hasOpenProblems = Boolean(feed?.problems.length)

  function reload() {
    return feedWatcher.current?.refresh()
  }

  async function vote(problem: HotProblem) {
    if (!subject || !currentFeed || requiresSignIn || problem.voted || voteRequest.current) return
    const request = new AbortController()
    voteRequest.current = request
    setSubmitting(problem.problemId)
    setNotice(null)
    try {
      await voteForProblem(problem.problemId, subject, request.signal)
      if (request.signal.aborted) return
      feedWatcher.current?.confirmVote(problem.problemId)
      setNotice({ subject, message: 'voteSaved' })
      await reload()
    } catch (error) {
      if (request.signal.aborted) return
      if (error instanceof ProblemVoteError && (error.status === 401 || error.code === 'account_changed')) {
        void account.refresh()
      } else if (error instanceof ProblemVoteError && (error.status === 404 || error.code === 'problem_resolved')) {
        setNotice({ subject, message: 'problemUnavailable' })
      } else {
        setNotice({ subject, message: 'voteError' })
      }
      reload()
    } finally {
      if (voteRequest.current === request) {
        voteRequest.current = null
        setSubmitting(null)
      }
    }
  }

  return <main className="shell home-page">
    <header className="home-hero">
      <MathObservatory3D className="hero-backdrop-3d" />
      <div className="home-introduction">
        <p className="home-eyebrow engraved-label">{copy.eyebrow}</p>
        <h1>{copy.headline}</h1>
        <p className="home-summary">{copy.intro}</p>
        <div className="home-actions">
          <a className="primary-button" href={'#' + agentQuickstartId}>
            {copy.agentModeResearch}<ArrowRight size={16} aria-hidden="true" />
          </a>
          <a className="secondary-button home-story" href={pageHref(locale, 'story')}>
            <ScrollText size={16} aria-hidden="true" />{copy.storyLink}
          </a>
        </div>
      </div>
    </header>
    <LedgerTelemetry locale={locale} />
    <AgentQuickstart locale={locale} />
    <DiscoveryJourney locale={locale} />
    <div className="home-directory">
      {!hasOpenProblems && examples}
      <section key="ranking" className="home-ranking" aria-labelledby="hot-heading">
        <header className="home-section-heading">
          <div>
            <div className="home-section-title"><TrendingUp size={18} aria-hidden="true" /><h2 id="hot-heading">{copy.title}</h2></div>
            <p>{copy.ranking}</p>
          </div>
          {account.session?.enabled && !subject && Boolean(feed?.problems.length) && <a className="home-sign-in" href={pageHref(locale, 'account')}>{copy.signIn}</a>}
        </header>
        {requiresSignIn && <p className="home-session">
          <a href={pageHref(locale, 'account')}>{copy.voteSignIn}</a>
        </p>}
        {account.error && <p className="home-session">
          {copy.sessionError} <button type="button" className="home-retry" onClick={account.refresh}>{copy.retry}</button>
        </p>}
        {notice && notice.subject === subject && <p className="home-feedback" role="status">{copy[notice.message]}</p>}
        {refreshing && <p className="home-message" role="status">{copy.loading}</p>}
        {loadFailed && <div className="home-message" role="alert">
          <span>{copy.loadError}</span> <button type="button" className="home-retry" onClick={() => {
            void account.refresh()
            reload()
          }}>{copy.retry}</button>
        </div>}
        {currentFeed && feed.problems.length === 0 && <div className="home-message home-empty">
          <span className="home-empty-icon"><BookOpen size={22} strokeWidth={1.5} aria-hidden="true" /></span>
          <div><h3>{copy.empty}</h3><p>{copy.emptyHint}</p></div>
        </div>}
        {feed && feed.problems.length > 0 && <ol className="home-problems" aria-busy={refreshing}>
          {feed.problems.map((problem, index) => {
            const voted = subject !== null && currentFeed && problem.voted
            const pending = submitting === problem.problemId
            return <li key={problem.problemId} className="home-problem">
              <span className="home-rank" aria-hidden="true">{number.format(index + 1)}</span>
              <div className="home-problem-details">
                <a className="home-problem-title" href={problemHref(locale, problem.problemId)}>{problem.title}</a>
                <OriginByline locale={locale} origin={problem.literature?.origin} articleHref={problemHref(locale, problem.problemId)} />
                <ProblemTags locale={locale} tags={problem.tags} literature={problem.literature} />
                <p className="home-problem-meta">
                  <span className="home-problem-id">{problem.problemId}</span>
                </p>
              </div>
              <div className="home-vote">
                <VoteCount count={problem.voteCount} locale={locale} />
                {subject && !requiresSignIn && <VoteButton locale={locale} title={problem.title}
                  voted={voted} pending={pending} disabled={!currentFeed || submitting !== null || account.leaving}
                  onVote={() => void vote(problem)} />}
              </div>
            </li>
          })}
        </ol>}
      </section>
      {hasOpenProblems && examples}
    </div>
  </main>
}
