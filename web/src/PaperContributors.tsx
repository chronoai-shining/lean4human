import { useCallback, useEffect, useState } from 'react'
import { ArrowLeft, ArrowRight, BookOpen, ListOrdered } from 'lucide-react'
import { EdgeBreakdown } from './EdgeBreakdown'
import { edgeTotal } from './knowledgeEdges'
import { pageHref, paperContributorHref, type Locale } from './locale'
import { messages } from './messages'
import { paperHref } from './paperRoutes'
import type { PaperBoard, PaperProfile } from './papers'
import { shortPseudonym } from './trophyCard'

type Copy = Record<string, string>
type Sort = PaperBoard['sort']
type Result<T> = { status: 'loading' } | { status: 'error' } | { status: 'ready'; data: T }

// A round can become restricted. Drop previous results on navigation, retry and page restoration.
export function usePublicPaperPage<T>(read: (signal: AbortSignal) => Promise<T>) {
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<{ read: typeof read; attempt: number; state: Result<T> } | null>(null)
  const retry = useCallback(() => setAttempt(value => value + 1), [])
  useEffect(() => {
    const request = new AbortController()
    const publish = (state: Result<T>) => { if (!request.signal.aborted) setLoaded({ read, attempt, state }) }
    void read(request.signal).then(data => publish({ status: 'ready', data }), () => publish({ status: 'error' }))
    return () => request.abort()
  }, [read, attempt])
  useEffect(() => {
    const visible = () => { if (document.visibilityState === 'visible') retry() }
    const restored = (event: PageTransitionEvent) => { if (event.persisted) retry() }
    document.addEventListener('visibilitychange', visible)
    window.addEventListener('pageshow', restored)
    return () => {
      document.removeEventListener('visibilitychange', visible)
      window.removeEventListener('pageshow', restored)
    }
  }, [retry])
  const state: Result<T> = loaded?.read === read && loaded.attempt === attempt ? loaded.state : { status: 'loading' }
  return { state, retry }
}

function PageStatus({ loading, copy, retry }: { loading: boolean; copy: Copy; retry: () => void }) {
  return loading ? <p className="leaderboard-status" role="status">{copy.paperRanksLoading}</p>
    : <div className="leaderboard-status">
      <p role="alert">{copy.paperRanksError}</p>
      <button type="button" className="secondary-button" onClick={retry}>{copy.retry}</button>
    </div>
}

function PageControls({ offset, next, go, heading, copy }: {
  offset: number; next: number | null; go: (offset: number) => void; heading: string; copy: Copy
}) {
  if (!offset && next === null) return null
  function move(to: number) {
    go(to)
    const target = document.getElementById(heading)
    target?.focus({ preventScroll: true })
    target?.scrollIntoView({ block: 'start' })
  }
  return <nav className="paper-rank-pages" aria-label={copy.paperPages}>
    {offset > 0 && <button type="button" className="secondary-button" onClick={() => move(Math.max(0, offset - 20))}>
      <ArrowLeft size={15} aria-hidden="true" />{copy.paperPrev}
    </button>}
    {next !== null && <button type="button" className="secondary-button" onClick={() => move(next)}>
      {copy.paperNext}<ArrowRight size={15} aria-hidden="true" />
    </button>}
  </nav>
}

function Evidence({ work, copy, locale }: {
  work: PaperProfile['contributions'][number]; copy: Copy; locale: Locale
}) {
  const correction = work.previousRoundId && work.commentId
  return <div className="paper-rank-evidence">
    <a href={paperHref(locale, { id: work.roundId })}>
      {correction && <span>{copy.paperAdoptingVersion} </span>}{work.title}
    </a>
    {correction && <a href={paperHref(locale, { id: work.previousRoundId, commentId: work.commentId })}>
      {copy.paperOriginalComment}
    </a>}
  </div>
}

export function PaperRankings({ locale, copy }: { locale: Locale; copy: Copy }) {
  const [sort, setSort] = useState<Sort>('accepted')
  const [offset, setOffset] = useState(0)
  const read = useCallback((signal: AbortSignal) => import('./papers')
    .then(({ readPaperBoard }) => readPaperBoard(sort, offset, signal)), [sort, offset])
  const { state, retry } = usePublicPaperPage(read)
  const number = new Intl.NumberFormat(locale)
  const metric = copy['paperMetric-' + sort]
  return <section className="paper-rankings" aria-labelledby="paper-contributors">
    <h3 id="paper-contributors" tabIndex={-1}><ListOrdered size={18} aria-hidden="true" />{copy.paperRankings}</h3>
    <div role="group" aria-label={copy.paperSort} className="paper-rank-sort">
      {(['accepted', 'edges', 'corrections'] as const).map(value =>
        <button type="button" key={value} aria-pressed={sort === value} aria-controls="paper-rank-results"
          onClick={() => { setSort(value); setOffset(0) }}>{copy['paperMetric-' + value]}</button>)}
    </div>
    <p className="honors-section-note">{copy['paperSortNote-' + sort]}</p>
    <div id="paper-rank-results" aria-busy={state.status === 'loading'}>
      {state.status !== 'ready' ? <PageStatus loading={state.status === 'loading'} copy={copy} retry={retry} /> : <>
        {!state.data.entries.length ? <p role="status" className="leaderboard-empty">{copy.paperRanksEmpty}</p> : <>
          <p className="paper-rank-range" role="status">{copy.paperRange.replace('{from}', number.format(offset + 1))
            .replace('{to}', number.format(offset + state.data.entries.length))
            .replace('{total}', number.format(state.data.totalContributors))}</p>
          <table aria-label={copy.paperRankings + ' · ' + metric}>
            <thead><tr><th scope="col">{copy.rank}</th><th scope="col">{copy.paperAliasWork}</th><th scope="col" aria-label={metric}>{copy.ledgerTotal}</th></tr></thead>
            <tbody>{state.data.entries.map(row => <tr key={row.contributor}>
              <td>{number.format(row.rank)}</td>
              <th scope="row">
                <a className="paper-rank-profile" href={paperContributorHref(locale, row.contributor)} title={row.contributor}>
                  <code translate="no">{shortPseudonym(row.contributor)}</code><ArrowRight size={14} aria-hidden="true" />
                </a>
                <Evidence work={row.representative} locale={locale} copy={copy} />
                {sort === 'edges' && <EdgeBreakdown locale={locale} counts={row.edgeCounts} variant="pills" />}
              </th>
              <td>{number.format(sort === 'accepted' ? row.acceptedRounds
                : sort === 'edges' ? edgeTotal(row.edgeCounts) : row.adoptedCorrections)}</td>
            </tr>)}</tbody>
          </table>
        </>}
        <PageControls offset={offset} next={state.data.nextOffset} go={setOffset} heading="paper-contributors" copy={copy} />
      </>}
    </div>
  </section>
}

export function PaperContributorPage({ locale, alias }: { locale: Locale; alias: string }) {
  const copy = messages(locale, 'leaderboard')
  const [offset, setOffset] = useState(0)
  const read = useCallback((signal: AbortSignal) => import('./papers')
    .then(({ readPaperProfile }) => readPaperProfile(alias, offset, signal)), [alias, offset])
  const { state, retry } = usePublicPaperPage(read)
  const number = new Intl.NumberFormat(locale)
  return <main className="shell leaderboard paper-profile" aria-labelledby="paper-contributor-heading">
    <a href={pageHref(locale, 'leaderboard') + '#paper-contributors'} className="honors-cta">
      <ArrowLeft size={15} aria-hidden="true" />{copy.paperRankings}
    </a>
    <header className="leaderboard-heading">
      <h1 id="paper-contributor-heading" tabIndex={-1}>{copy.paperProfile}</h1>
      <p>{copy.papersPrivacy}</p>
    </header>
    {state.status !== 'ready' ? <PageStatus loading={state.status === 'loading'} copy={copy} retry={retry} />
      : !state.data ? <p className="leaderboard-empty" role="status">{copy.paperProfileMissing}</p> : <>
        <code className="paper-profile-alias" translate="no">{state.data.contributor}</code>
        <dl className="honors-strip-counts">
          <div><dt>{copy['paperMetric-accepted']}</dt><dd>{number.format(state.data.acceptedRounds)}</dd></div>
          <div><dt>{copy['paperMetric-edges']}</dt><dd>{number.format(edgeTotal(state.data.edgeCounts))}</dd></div>
          <div><dt>{copy['paperMetric-corrections']}</dt><dd>{number.format(state.data.adoptedCorrections)}</dd></div>
        </dl>
        <EdgeBreakdown counts={state.data.edgeCounts} locale={locale} />
        <section aria-labelledby="paper-profile-works">
          <h2 id="paper-profile-works"><BookOpen size={18} aria-hidden="true" />{copy.paperWorks}</h2>
          {!state.data.contributions.length && <p className="leaderboard-empty">{copy.paperRanksEmpty}</p>}
          <ul>{state.data.contributions.map(work => <li key={work.roundId + ':' + (work.commentId ?? '')}>
            <span>{work.commentId ? copy.paperCorrection : copy.paperInventory}</span>
            <Evidence work={work} copy={copy} locale={locale} />
            {work.edgeCounts && <EdgeBreakdown counts={work.edgeCounts} locale={locale} />}
          </li>)}</ul>
        </section>
        <PageControls offset={offset} next={state.data.nextOffset} go={setOffset} heading="paper-contributor-heading" copy={copy} />
      </>}
  </main>
}
