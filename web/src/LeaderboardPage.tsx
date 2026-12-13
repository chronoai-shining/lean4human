import { useEffect, useRef, useState } from 'react'
import { ArrowRight, ScrollText, ShieldCheck, Sparkles } from 'lucide-react'
import {
  outsideBoardCounts, representativeTitle, watchLeaderboard,
  type Leaderboard, type LeaderboardState, type LeaderboardTotals, type RecentHighlight, type RepresentativeSolution,
} from './leaderboard'
import { defaultLocale, formatEventTime, pageHref, type Locale } from './locale'
import { FirstAuthorLogin, HonorCategoryPill, VerdictBadge, fillTemplate, stampOf } from './DiscoveryInscription'
import { EdgeBreakdown } from './EdgeBreakdown'
import { PaperParticipation } from './AccountHonors'
import { FrontierMosaic } from './FrontierMosaic'
import { countText, shownEdges } from './knowledgeEdges'
import type { paperList, paperProgress } from './papers'
import { paperHref } from './paperRoutes'
import { problemHref, shortSha } from './problems'
import { messages } from './messages'
import { shortPseudonym } from './trophyCard'
import './leaderboard.css'

type Copy = Record<string, string>
type PaperRound = ReturnType<typeof paperList.parse>['papers'][number] & { progress: ReturnType<typeof paperProgress> }

// The paper module and its copy stay out of the eager bundle; load them with the public rounds.
const paperCopies = import.meta.glob<Copy>('./messages/*/papers.json', { import: 'default' })
function loadPublicRounds(locale: Locale, signal: AbortSignal) {
  const copy = paperCopies['./messages/' + locale + '/papers.json'] ?? paperCopies['./messages/' + defaultLocale + '/papers.json']
  return Promise.all([
    // A null subject sends the request with credentials: 'omit'.
    import('./papers').then(({ paperList, paperProgress, paperRequest }) => paperRequest('/api/v1/papers', null, { signal })
      .then(data => paperList.parse(data).papers.slice(0, 4).map(round => ({ ...round, progress: paperProgress(round.status) })))),
    copy(),
  ])
}

function historyHref(locale: Locale, problemId: string, verdict: RepresentativeSolution['verdict']) {
  return problemHref(locale, problemId) + (verdict === 'proved' ? '#proofs' : '#disproofs')
}

function EventTime({ locale, value }: { locale: Locale; value?: string }) {
  const formatted = formatEventTime(locale, value)
  return formatted && value ? <time dateTime={value}>{formatted}</time> : null
}

// A board row's featured work: its readable title, verdict, stamp and verification time.
function RepresentativeWork({ locale, work, copy }: { locale: Locale; work: RepresentativeSolution; copy: Copy }) {
  const title = representativeTitle(work, locale)
  return <a className="leaderboard-evidence" href={problemHref(locale, work.problemId)} data-verdict={work.verdict}>
    <span className="leaderboard-work-title">{title}</span>
    <span className="leaderboard-work-meta">
      <span className="leaderboard-work-verdict">{work.verdict === 'proved' ? copy.acceptedProof : copy.acceptedDisproof}</span>
      {title !== work.problemId && <span className="leaderboard-work-id" title={work.problemId} translate="no">{stampOf(work.problemId)}</span>}
      <EventTime locale={locale} value={work.verifiedAt} />
    </span>
  </a>
}

function TotalsStrip({ totals, locale, copy }: { totals: LeaderboardTotals; locale: Locale; copy: Copy }) {
  const number = new Intl.NumberFormat(locale)
  const items = [
    ['totalDiscoverers', totals.discoverers],
    ['totalAccepted', totals.acceptedSolutions],
    ['formalizations', totals.formalizations],
    ['openResolutions', totals.openResolutions],
    ...outsideBoardCounts(totals),
  ] as const
  return <section className="honors-totals" aria-labelledby="honors-totals-heading">
    <h2 id="honors-totals-heading" className="visually-hidden">{copy.totalsTitle}</h2>
    <dl>{items.map(([key, value]) => <div key={key} data-key={key}><dt>{copy[key]}</dt><dd>{number.format(value)}</dd></div>)}</dl>
    <p>{copy.totalsNote}</p>
  </section>
}

function Spotlight({ highlights, locale, copy }: { highlights: RecentHighlight[]; locale: Locale; copy: Copy }) {
  return <section className="honors-spotlight" aria-labelledby="honors-spotlight-heading">
    <h2 id="honors-spotlight-heading"><Sparkles size={17} aria-hidden="true" />{copy.spotlightTitle}</h2>
    <p className="honors-section-note">{copy.spotlightIntro}</p>
    <ol className="honors-spotlight-list">
      {highlights.slice(0, 3).map(item => {
        const pr = copy.spotlightPr.replace('{number}', item.pullRequestNumber)
        return <li key={item.problemId + ':' + item.proofSha}>
          <article className="honors-spotlight-card" data-verdict={item.verdict}>
            <div className="honors-spotlight-bar">
              <HonorCategoryPill locale={locale} category={item.category} otherSourceForm={item.otherSourceForm} />
              <VerdictBadge locale={locale} verdict={item.verdict} />
            </div>
            <a className="honors-spotlight-title" href={problemHref(locale, item.problemId)}>{representativeTitle(item, locale)}</a>
            <span className="honors-spotlight-id" title={item.problemId} translate="no">{stampOf(item.problemId)}</span>
            <p className="honors-spotlight-author">
              {fillTemplate(copy.spotlightBy, 'author', <FirstAuthorLogin locale={locale} author={item.author} />)}
            </p>
            <p className="honors-spotlight-meta">
              <EventTime locale={locale} value={item.verifiedAt} />
              <code title={item.proofSha}>{shortSha(item.proofSha)}</code>
              <a href={historyHref(locale, item.problemId, item.verdict)} aria-label={copy.spotlightPrLabel.replace('{number}', item.pullRequestNumber)}>{pr}</a>
            </p>
          </article>
        </li>
      })}
    </ol>
  </section>
}

function CategoryBoards({ snapshot, locale, copy }: { snapshot: Leaderboard; locale: Locale; copy: Copy }) {
  const number = new Intl.NumberFormat(locale)
  return <div className="leaderboard-rankings">
    {(['formalizations', 'openResolutions'] as const).map(category => {
      const rows = snapshot[category]
      const heading = 'ranking-' + category
      return <section key={category} aria-labelledby={heading}>
        <h2 id={heading}>{copy[category]}</h2>
        {rows.length === 0 ? <p className="leaderboard-empty">{copy.empty}</p> : <table aria-labelledby={heading}>
          <thead><tr>
            <th scope="col">{copy.rank}</th>
            <th scope="col">{copy.contributor}</th>
            <th scope="col">{copy.count}</th>
          </tr></thead>
          <tbody>{rows.map((entry, index) => <tr key={entry.githubId}>
            <td>{number.format(index + 1)}</td>
            <th scope="row">
              <FirstAuthorLogin locale={locale} author={entry} />
              {entry.representative && <RepresentativeWork locale={locale} work={entry.representative} copy={copy} />}
            </th>
            <td>{number.format(entry.count)}</td>
          </tr>)}</tbody>
        </table>}
      </section>
    })}
  </div>
}

// Every discoverer, including those whose only first solutions have no source-form category.
function DiscovererLedger({ snapshot, locale, copy }: { snapshot: Leaderboard; locale: Locale; copy: Copy }) {
  const entries = snapshot.entries ?? []
  const number = new Intl.NumberFormat(locale)
  const total = snapshot.totals?.discoverers
  const split = entries.every(entry => entry.otherSourceForms !== undefined)
  return <section className="honors-ledger" aria-labelledby="honors-ledger-heading">
    <h2 id="honors-ledger-heading"><ScrollText size={17} aria-hidden="true" />{copy.ledgerTitle}</h2>
    <p className="honors-section-note">{copy.ledgerNote}</p>
    {total !== undefined && total > entries.length && <p className="honors-section-note">
      {copy.ledgerTruncated.replace('{shown}', number.format(entries.length)).replace('{total}', number.format(total))}
    </p>}
    {entries.length === 0 ? <p className="leaderboard-empty">{copy.ledgerEmpty}</p> : <table aria-labelledby="honors-ledger-heading">
      <thead><tr>
        <th scope="col">{copy.rank}</th>
        <th scope="col">{copy.contributor}</th>
        <th scope="col" className="ledger-breakdown-col">{copy.ledgerFormalizations}</th>
        <th scope="col" className="ledger-breakdown-col">{copy.ledgerOpen}</th>
        {split && <th scope="col" className="ledger-breakdown-col">{copy.otherSourceForms}</th>}
        <th scope="col" className="ledger-breakdown-col">{split ? copy.ledgerUncategorized : copy.outsideBoards}</th>
        <th scope="col">{copy.ledgerTotal}</th>
      </tr></thead>
      <tbody>{entries.map((entry, index) => {
        const remainder = entry.acceptedSolutions - entry.formalizations - entry.openResolutions
        const outside = outsideBoardCounts({ uncategorized: remainder, otherSourceForms: split ? entry.otherSourceForms : undefined })
        return <tr key={entry.githubId}>
          <td>{number.format(index + 1)}</td>
          <th scope="row">
            <FirstAuthorLogin locale={locale} author={entry} />
            <span className="ledger-breakdown-inline">{[
              copy.ledgerFormalizations + ' ' + number.format(entry.formalizations),
              copy.ledgerOpen + ' ' + number.format(entry.openResolutions),
              ...outside.map(([label, value]) => copy[label] + ' ' + number.format(value)),
            ].join(' · ')}</span>
            {entry.representative && <RepresentativeWork locale={locale} work={entry.representative} copy={copy} />}
          </th>
          <td className="ledger-breakdown-col">{number.format(entry.formalizations)}</td>
          <td className="ledger-breakdown-col">{number.format(entry.openResolutions)}</td>
          {outside.map(([label, value]) => <td key={label} className="ledger-breakdown-col" data-outside-board={value > 0 || undefined}>{number.format(value)}</td>)}
          <td>{number.format(entry.acceptedSolutions)}</td>
        </tr>
      })}</tbody>
    </table>}
  </section>
}

type RoundsState = { status: 'loading' } | { status: 'error' } | { status: 'ready'; rounds: PaperRound[]; statusCopy: Copy }

// Public paper rounds are read live and anonymously, never from the leaderboard
// snapshot, so a returned or restricted round leaves this page at once. A tab that
// becomes visible again or returns from the back-forward cache reads them anew.
function PublicPaperRounds({ locale, copy }: { locale: Locale; copy: Copy }) {
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<{ locale: Locale; attempt: number; state: RoundsState } | null>(null)
  useEffect(() => {
    const request = new AbortController()
    void loadPublicRounds(locale, request.signal).then(
      ([rounds, statusCopy]) => {
        if (!request.signal.aborted) setLoaded({ locale, attempt, state: { status: 'ready', rounds, statusCopy } })
      },
      () => { if (!request.signal.aborted) setLoaded({ locale, attempt, state: { status: 'error' } }) },
    )
    return () => request.abort()
  }, [locale, attempt])
  useEffect(() => {
    const visible = () => { if (document.visibilityState === 'visible') setAttempt(value => value + 1) }
    const restored = (event: PageTransitionEvent) => { if (event.persisted) setAttempt(value => value + 1) }
    document.addEventListener('visibilitychange', visible)
    window.addEventListener('pageshow', restored)
    return () => {
      document.removeEventListener('visibilitychange', visible)
      window.removeEventListener('pageshow', restored)
    }
  }, [])
  const state: RoundsState = loaded?.locale === locale && loaded.attempt === attempt ? loaded.state : { status: 'loading' }
  const number = new Intl.NumberFormat(locale)
  const plural = new Intl.PluralRules(locale)
  const edgeCopy = messages(locale, 'knowledgeEdges')

  return <section className="honors-papers" aria-labelledby="honors-papers-heading" aria-busy={state.status === 'loading'}>
    <h2 id="honors-papers-heading"><ScrollText size={17} aria-hidden="true" />{copy.papersTitle}</h2>
    <p className="honors-section-note">{copy.papersIntro}</p>
    {state.status === 'loading' ? <p className="leaderboard-status" role="status">{copy.papersLoading}</p>
      : state.status === 'error' ? <div className="leaderboard-status">
        <p role="alert">{copy.papersError}</p>
        <button type="button" className="secondary-button" onClick={() => setAttempt(value => value + 1)}>{copy.retry}</button>
      </div>
      : state.rounds.length === 0 ? <p className="leaderboard-empty">{copy.papersEmpty}</p>
      : <ul className="honors-paper-list">{state.rounds.map(round => {
        const { progress } = round
        const points = plural.select(round.pointCount) === 'one' ? copy.papersPointsOne : copy.papersPointsOther
        const edges = shownEdges(round.edgeCounts)
        const corrections = round.addressedCommentCount ?? 0
        return <li key={round.id}>
          <article className="honors-paper-card" aria-labelledby={'honors-paper-' + round.id}>
            <a className="honors-paper-title" id={'honors-paper-' + round.id} href={paperHref(locale, { id: round.id })}>{round.title}</a>
            <span className="honors-paper-meta">
              <span className="honors-paper-status" data-tone={progress.tone}>{state.statusCopy[progress.status] ?? progress.status}</span>
              {!edges && <span>{points.replace('{count}', number.format(round.pointCount))}</span>}
            </span>
            {edges && <EdgeBreakdown counts={edges} locale={locale} />}
            {(round.contributor || corrections > 0) && <p className="honors-paper-credit">
              {round.contributor && <span className="honors-paper-curator">{edgeCopy.curatorAlias}{' '}
                <code title={round.contributor} translate="no">{shortPseudonym(round.contributor)}</code></span>}
              {corrections > 0 && <span className="honors-paper-corrections">{countText(edgeCopy, 'addressedComments', locale, corrections)}</span>}
            </p>}
            <a className="honors-paper-open" href={paperHref(locale, { id: round.id })}
              aria-describedby={'honors-paper-' + round.id}>{copy.papersOpenRound}<ArrowRight size={14} aria-hidden="true" /></a>
          </article>
        </li>
      })}</ul>}
    <p className="honors-privacy"><ShieldCheck size={15} aria-hidden="true" />{copy.papersPrivacy}</p>
    <a className="honors-cta" href={pageHref(locale, 'papers')}>{copy.papersAll}<ArrowRight size={15} aria-hidden="true" /></a>
  </section>
}

export function LeaderboardPage({ locale, subject }: { locale: Locale; subject: string | undefined }) {
  const copy = messages(locale, 'leaderboard')
  const [{ snapshot, status }, setState] = useState<LeaderboardState>({ snapshot: null, status: 'loading' })
  const [pillar, setPillar] = useState<'all' | 'nodes' | 'papers'>('all')
  const board = useRef<ReturnType<typeof watchLeaderboard> | null>(null)
  useEffect(() => {
    const view = watchLeaderboard(setState)
    board.current = view
    return () => {
      view.stop()
      board.current = null
    }
  }, [])

  const date = new Intl.DateTimeFormat(locale, {
    year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'short',
  })
  const highlights = snapshot?.recentHighlights ?? []
  const pillars = [['all', copy.pillarAll], ['nodes', copy.pillarNodes], ['papers', copy.pillarPapers]] as const
  return <main className="shell leaderboard" aria-labelledby="leaderboard-heading">
    <header className="leaderboard-heading">
      <h1 id="leaderboard-heading" tabIndex={-1}>{copy.title}</h1>
      <p>{copy.scoring}</p>
      <nav className="leaderboard-participate" aria-label={copy.participate}>
        <a href={pageHref(locale, 'problems')}>{copy.solve}</a>
        <a href={pageHref(locale, 'papers')}>{copy.review}</a>
      </nav>
    </header>
    <div className="leaderboard-time">
      <span>{copy.schedule}</span>
      {snapshot && <span>{copy.updated} <time dateTime={snapshot.updatedAt}>{date.format(new Date(snapshot.updatedAt))}</time></span>}
    </div>
    {status === 'delayed' && <p className="leaderboard-status" role="status">{copy.delayed}</p>}
    {status === 'error' && <div className="leaderboard-status">
      <p role="status">{snapshot ? copy.stale : copy.unavailable}</p>
      <button className="secondary-button" onClick={() => void board.current?.refresh()}>{copy.retry}</button>
    </div>}
    <FrontierMosaic locale={locale} variant="hall" recentHighlights={highlights} />
    {snapshot?.totals && <TotalsStrip totals={snapshot.totals} locale={locale} copy={copy} />}
    <div className="honors-pillar-filter" role="group" aria-label={copy.pillarsLabel}>
      {pillars.map(([value, label]) => <button key={value} type="button" aria-pressed={pillar === value}
        aria-controls={subject ? 'honors-pillar-nodes honors-pillar-papers my-paper-participation' : 'honors-pillar-nodes honors-pillar-papers'}
        onClick={() => setPillar(value)}>{label}</button>)}
    </div>
    {subject && <PaperParticipation key={subject} locale={locale} subject={subject} hidden={pillar === 'nodes'} />}
    <div className="honors-pillars" data-pillar={pillar}>
      {/* hidden keeps each pillar mounted, so switching back never refetches or loses its state. */}
      <section id="honors-pillar-nodes" className="honors-pillar" aria-labelledby="honors-pillar-nodes-title" hidden={pillar === 'papers'}>
        <header className="honors-pillar-head">
          <h2 id="honors-pillar-nodes-title">{copy.pillarNodes}</h2>
          <p>{copy.pillarNodesNote}</p>
        </header>
        {highlights.length > 0 && <Spotlight highlights={highlights} locale={locale} copy={copy} />}
        {snapshot && <CategoryBoards snapshot={snapshot} locale={locale} copy={copy} />}
        {snapshot?.entries && <DiscovererLedger snapshot={snapshot} locale={locale} copy={copy} />}
        {!snapshot && status === 'loading' && <p className="leaderboard-status" role="status">{copy.loading}</p>}
      </section>
      <section id="honors-pillar-papers" className="honors-pillar" aria-labelledby="honors-pillar-papers-title" hidden={pillar === 'nodes'}>
        <header className="honors-pillar-head">
          <h2 id="honors-pillar-papers-title">{copy.pillarPapers}</h2>
          <p>{copy.pillarPapersNote}</p>
        </header>
        <PublicPaperRounds locale={locale} copy={copy} />
      </section>
    </div>
  </main>
}
