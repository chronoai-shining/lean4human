import { useCallback, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Activity, ArrowRight, ArrowUpRight, BookOpenText, Bot, ChevronRight, RefreshCw, Search } from 'lucide-react'
import type { ZodType } from 'zod'
import { EdgeBreakdown } from './EdgeBreakdown'
import { countText, edgeTotal, shownEdges } from './knowledgeEdges'
import { messages } from './messages'
import { contributionTermsHref, paperHref, roundStatuses, workProblemStatuses, type PaperDirectoryRoute } from './paperRoutes'
import { countedPaperList, paperRequest, paperWorkDetail, paperWorks, reviewActivity, type EdgeCounts, type PaperWorkDetail } from './papers'
import { PublicAlias } from './PaperHistory'
import { PaperStatus } from './PaperProgress'
import { problemHref } from './problems'
import type { Locale } from './locale'
import { ShareHonorBar } from './ShareHonorBar'
import { buildPaperWorkTrophySubject } from './trophyCard'
import { WorkKnowledgeGraph } from './WorkKnowledgeGraph'
import { countGraphItems, itemsFromTopology, itemsFromWorkProblems } from './workKnowledgeGraphModel'
import { usePaperRefresh } from './usePaperRefresh'

type Props = { locale: Locale; copy: Record<string, string> }
type Round = { id: string; title: string; status: string; pointCount: number; edgeCounts?: EdgeCounts }
type Route<V extends PaperDirectoryRoute['view']> = Extract<PaperDirectoryRoute, { view: V }>

function directoryHref(locale: Locale, directory: PaperDirectoryRoute) {
  return paperHref(locale, { directory })
}

// The portal scrolls to the top on navigation. Restore a row only after its page has loaded.
function rememberRow(id: string) {
  history.replaceState({ ...history.state, paperAnchor: id }, '')
}

function PublicPage<T>({ path, schema, copy, children, intervalMs = 0, restore = true }: {
  path: string; schema: ZodType<T>; copy: Props['copy']; children: (data: T, received: Date) => ReactNode
  intervalMs?: number; restore?: boolean
}) {
  const [result, setResult] = useState<{ data: T; received: Date } | { error: string }>()
  const restored = useRef(false)
  const read = useCallback(async (signal: AbortSignal) => {
    try {
      const body = await paperRequest(path, null, { signal })
      if (signal.aborted) return
      const parsed = schema.safeParse(body)
      if (!parsed.success) throw new Error('missing_data')
      setResult({ data: parsed.data, received: new Date() })
    } catch (error) {
      if (signal.aborted) return
      setResult({ error: error instanceof Error ? error.message : '' })
      throw error
    }
  }, [path, schema])
  const retry = usePaperRefresh(read, true, intervalMs)
  useLayoutEffect(() => {
    if (!restore || restored.current || !result || !('data' in result)) return
    const id = history.state?.paperAnchor || location.hash.slice(1)
    if (id && /^(work-|paper-title-)/.test(id)) {
      const block = id === 'work-problems' || id === 'work-rounds' ? 'start' : 'center'
      document.getElementById(id)?.scrollIntoView({ block })
    }
    restored.current = true
  }, [result, restore])
  if (!result) return <p role="status">{intervalMs ? copy.progressLoading : copy.loading}</p>
  if ('error' in result) return <p role="alert">{result.error === 'not_found' ? copy.workUnavailable
    : result.error === 'missing_data' ? copy.dataIncomplete : intervalMs ? copy.progressUnavailable : copy.unavailable}{' '}
    <button className="secondary-button" onClick={retry}><RefreshCw size={16} aria-hidden="true" />{copy.retry}</button></p>
  return children(result.data, result.received)
}

export function RoundRows({ rounds, locale, copy, mine = false, from }: Props & { rounds: Round[]; mine?: boolean; from?: PaperDirectoryRoute }) {
  return <ul className="paper-list">{rounds.map(row => {
    const edges = shownEdges(row.edgeCounts)
    return <li key={row.id}>
      <a className="paper-record" href={paperHref(locale, { id: row.id, mine, from })} aria-labelledby={'paper-title-' + row.id}
        onClick={from ? () => rememberRow('paper-title-' + row.id) : undefined}
        aria-describedby={'paper-meta-' + row.id + (edges ? ' paper-edges-' + row.id : '')}>
        <BookOpenText className="paper-record-icon" aria-hidden="true" size={23} />
        <div className="paper-record-text">
          <span className="paper-record-title" id={'paper-title-' + row.id}>{row.title}</span>
          <span className="paper-record-meta" id={'paper-meta-' + row.id}><PaperStatus status={row.status} copy={copy} />
            <span>{row.pointCount} {row.pointCount === 1 ? copy.point : copy.points}</span>
            {!mine && row.status === 'changes-requested' && <span>{copy.revisionDirectory}</span>}
          </span>
          {edges && <EdgeBreakdown id={'paper-edges-' + row.id} counts={edges} locale={locale} variant="pills" />}
        </div>
        <ArrowUpRight size={19} aria-hidden="true" />
      </a>
    </li>
  })}</ul>
}

// The work's latest public charting: its edges by kind, the round they come
// from, the cartographer alias and adopted corrections, then the graph itself.
function WorkTopology({ data, locale, copy, route }: Props & { data: PaperWorkDetail; route: Route<'work'> }) {
  const edgeCopy = messages(locale, 'knowledgeEdges')
  const { work, topology } = data
  const items = topology ? itemsFromTopology(topology.edges) : itemsFromWorkProblems(data.problems)
  const counts = work.edgeCounts ?? (topology ? countGraphItems(items) : undefined)
  const roundId = topology?.roundId ?? work.latestRoundId
  const roundTitle = roundId ? data.rounds.find(round => round.id === roundId)?.title : undefined
  const roundHref = roundId ? paperHref(locale, { id: roundId, from: route }) : undefined
  const contributor = topology?.contributor ?? work.contributor
  const corrections = topology?.addressedCommentCount ?? work.addressedCommentCount ?? 0
  const share = buildPaperWorkTrophySubject({
    locale, workId: work.id, title: work.title, identityConfirmed: work.identityConfirmed, sourceUrl: work.sourceUrl,
    edgeCounts: counts, problemCounts: work.problemCounts, contributor, addressedCommentCount: corrections,
    canonicalPath: paperHref(locale, { directory: { view: 'work', workId: work.id } }),
    publicWork: true, includesPrivateReview: false,
  })
  const total = edgeTotal(counts)
  if (!total && !items.length) return null
  return <>
    {(total > 0 || roundHref || contributor) && <section className="work-topology" aria-labelledby="work-topology-title">
      <h2 id="work-topology-title">{copy.topologyTitle}</h2>
      {counts && <EdgeBreakdown counts={counts} locale={locale} />}
      <dl className="work-topology-facts">
        {roundHref && <div><dt>{copy.topologyRound}</dt><dd><a href={roundHref}>{roundTitle ?? copy.graphOpenRound}</a></dd></div>}
        {contributor && <div><dt>{edgeCopy.curatorAlias}</dt><dd><PublicAlias id={contributor} copy={{ showAlias: copy.showAlias }} /></dd></div>}
      </dl>
      {corrections > 0 && <p className="work-corrections">{countText(edgeCopy, 'addressedComments', locale, corrections)}</p>}
      {counts && total > 0 && counts.create === 0 && <p className="work-zero-new">{copy.zeroNewCharted}</p>}
    </section>}
    {items.length > 0 && <WorkKnowledgeGraph items={items} title={work.title} locale={locale} copy={copy} roundHref={roundHref}
      sourceNote={topology ? copy.graphFromTopology.replace('{round}', roundTitle ?? topology.roundId) : copy.graphFromProblems} />}
    {share && <ShareHonorBar variant="featured" subject={share} />}
  </>
}

function PageLinks({ first, next, copy }: { first?: string; next?: string; copy: Props['copy'] }) {
  return <div className="directory-pager">{first && <a href={first}>{copy.firstPage}</a>}
    {next && <a href={next}>{copy.nextPage} <ArrowRight size={16} aria-hidden="true" /></a>}
  </div>
}

function Observation({ received, locale, copy }: Props & { received: Date }) {
  return <span className="paper-observation">{copy.progressReceived}{' '}
    <time dateTime={received.toISOString()}>{received.toLocaleTimeString(locale)}</time>
  </span>
}

function ReviewActivity({ locale, copy }: Props) {
  function metric(label: string, value?: number) {
    return <div><dt>{label}</dt><dd>{value === undefined ? <small>{copy.reviewMissing}</small> : value.toLocaleString(locale)}</dd></div>
  }
  function observed(label: string, at: string) {
    return <span>{label} <time dateTime={at}>{new Date(at).toLocaleTimeString(locale)}</time></span>
  }
  return <section className="paper-review-activity" aria-labelledby="review-activity-heading">
    <div className="review-heading">
      <h2 id="review-activity-heading"><Bot size={19} aria-hidden="true" />{copy.reviewActivity}</h2>
      <span>{copy.reviewUnique}</span>
    </div>
    <PublicPage intervalMs={15_000} restore={false} path="/api/v1/papers/review-activity" schema={reviewActivity} copy={copy}>
      {({ windowSeconds, recent, workload }) => <>
        <dl>
          {metric(copy.reviewRecent.replace('{seconds}', String(windowSeconds)), recent?.agents)}
          {metric(copy.reviewHolding, workload?.agents)}
          {metric(copy.reviewTasks, workload?.tasks)}
          {metric(copy.reviewInitial, workload?.initial)}
          {metric(copy.reviewObjections, workload?.adjudicating)}
        </dl>
        <div className="review-observed">
          {recent && observed(copy.reviewActivityTime, recent.observedAt)}
          {workload && observed(copy.reviewTasksTime, workload.observedAt)}
        </div>
      </>}
    </PublicPage>
    <details><summary>{copy.reviewActivityHelp}</summary><p>{copy.reviewActivityRule}</p></details>
  </section>
}

function ProgressStrip({ locale, copy }: Props) {
  return <PublicPage intervalMs={30_000} restore={false} path="/api/v1/papers?includeCounts=true" schema={countedPaperList} copy={copy}>{({ statusCounts }, received) => {
    const reviewing = statusCounts.pending + statusCounts.adjudicating
    const live = roundStatuses.filter(key => key !== 'completed' && statusCounts[key] > 0)
    return <div className="paper-progress-strip">
      <a href={directoryHref(locale, { view: 'rounds' })}><Activity aria-hidden="true" size={17} />{copy.roundsTab}</a>
      {!reviewing && <span>{copy.noPublicReview}</span>}
      {live.map(status => <a key={status} href={directoryHref(locale, { view: 'rounds', status })}>
        {copy[status]} <b>{statusCounts[status].toLocaleString(locale)}</b>
      </a>)}
      {!reviewing && statusCounts.completed > 0 && <a href={directoryHref(locale, { view: 'rounds', status: 'completed' })}>
        {copy.completedRounds} <ArrowRight aria-hidden="true" size={15} />
      </a>}
      <Observation received={received} locale={locale} copy={copy} />
    </div>
  }}</PublicPage>
}

export function WorkCatalog({ route, locale, copy }: Props & { route: Route<'works'> }) {
  const params = new URLSearchParams({ locale })
  if (route.q) params.set('q', route.q)
  if (route.cursor) params.set('cursor', route.cursor)
  return <>
    <form className="work-search" role="search" action={paperHref(locale, {})}>
      <label htmlFor="work-query">{copy.searchWorks}</label>
      <div className="work-search-field"><Search aria-hidden="true" size={19} />
        <input key={route.q} type="search" id="work-query" name="q" defaultValue={route.q} placeholder={copy.searchHint} />
        <button type="submit" className="primary-button">{copy.searchButton}</button>
      </div>
    </form>
    <ReviewActivity locale={locale} copy={copy} />
    <ProgressStrip locale={locale} copy={copy} />
    <PublicPage key={params.toString()} path={'/api/v1/paper-works?' + params} schema={paperWorks} copy={copy}>{data => <>
      <div className="work-results-heading">
        <p role="status">{copy.workTotal.replace('{count}', data.total.toLocaleString(locale))}</p>
        {route.q && <a href={paperHref(locale, {})}>{copy.clearSearch}</a>}
      </div>
      {!data.works.length && <p className="work-empty">{route.q ? copy.noWorks : copy.empty}</p>}
      <ul className="work-list">{data.works.map(work => {
        const directory = { view: 'work', workId: work.id, q: route.q, cursor: route.cursor } as const
        const count = Object.values(work.problemCounts).reduce((sum, n) => sum + n, 0)
        return <li key={work.id}>
          <div className="work-citation">
            <a className="work-title" id={'work-' + work.id} href={directoryHref(locale, directory)}
              onClick={() => rememberRow('work-' + work.id)}>{work.title}</a>
            <div className="paper-record-meta">
              <span>{copy.problemTotal.replace('{count}', String(count))}</span>
              <span>{work.roundCount ? copy.roundTotal.replace('{count}', String(work.roundCount)) : copy.noInventory}</span>
              {!work.identityConfirmed && <span className="work-unconfirmed">{copy.sourceUnconfirmed}</span>}
            </div>
            {work.edgeCounts && <EdgeBreakdown counts={work.edgeCounts} locale={locale} variant="pills" />}
          </div>
          {count > 0 && <div className="work-evidence">{workProblemStatuses.filter(status => work.problemCounts[status] > 0).map(status => {
            const labelId = work.id + '-' + status
            return <a key={status} href={directoryHref(locale, { ...directory, status }) + '#work-problems'}
              onClick={() => rememberRow('work-' + work.id)}
              aria-labelledby={labelId + ' work-' + work.id}>
              <span id={labelId}><strong>{work.problemCounts[status]}</strong> {copy['proof-' + status]}</span>
              <ChevronRight size={15} aria-hidden="true" />
            </a>
          })}</div>}
        </li>
      })}</ul>
      <PageLinks first={route.cursor && directoryHref(locale, { ...route, cursor: undefined })}
        next={data.nextCursor ? directoryHref(locale, { ...route, cursor: data.nextCursor }) : undefined} copy={copy} />
    </>}</PublicPage>
  </>
}

export function RoundCatalog({ route, locale, copy }: Props & { route: Route<'rounds'> }) {
  const params = new URLSearchParams({ includeCounts: 'true' })
  if (route.status) params.set('status', route.status)
  if (route.before) params.set('before', route.before)
  return <>
    <ReviewActivity locale={locale} copy={copy} />
    <PublicPage key={params.toString()} intervalMs={30_000} path={'/api/v1/papers?' + params} schema={countedPaperList} copy={copy}>{(data, received) => <>
      <div className="paper-progress-strip">
        <strong><Activity size={17} aria-hidden="true" />{copy.publicRounds}</strong>
        <Observation received={received} locale={locale} copy={copy} />
      </div>
      <nav className="directory-filters" aria-label={copy.roundStatusFilter}>
        <a aria-current={!route.status ? 'page' : undefined} href={directoryHref(locale, { view: 'rounds' })}>{copy.allRounds} <b>{Object.values(data.statusCounts).reduce((sum, n) => sum + n, 0)}</b></a>
        {roundStatuses.map(status => <a key={status} aria-current={route.status === status ? 'page' : undefined}
          href={directoryHref(locale, { view: 'rounds', status })}>{copy[status]} <b>{data.statusCounts[status]}</b></a>)}
      </nav>
      {data.papers.length ? <LiveRoundRows rounds={data.papers} locale={locale} copy={copy} route={route} /> : <p>{copy.noRounds}</p>}
      <PageLinks first={route.before && directoryHref(locale, { ...route, before: undefined })}
        next={data.nextCursor ? directoryHref(locale, { ...route, before: data.nextCursor }) : undefined} copy={copy} />
    </>}</PublicPage>
  </>
}

function LiveRoundRows({ rounds, locale, copy, route }: Props & { rounds: Round[]; route: Route<'rounds'> }) {
  // Keep a reader's place while new rounds arrive. Never keep rows no longer in the public response.
  const [shown, setShown] = useState(() => new Set(rounds.map(row => row.id)))
  const retained = rounds.filter(row => shown.has(row.id))
  if (!retained.length) return <RoundRows rounds={rounds} locale={locale} copy={copy} from={route} />
  return <>
    {retained.length < rounds.length && <button className="secondary-button" onClick={() => setShown(new Set(rounds.map(row => row.id)))}>
      <RefreshCw aria-hidden="true" size={16} />{copy.showNewRounds}
    </button>}
    <RoundRows rounds={retained} locale={locale} copy={copy} from={route} />
  </>
}

export function WorkDetail({ route, locale, copy }: Props & { route: Route<'work'> }) {
  const params = new URLSearchParams({ locale })
  if (route.status) params.set('status', route.status)
  if (route.problemCursor) params.set('problemCursor', route.problemCursor)
  if (route.roundCursor) params.set('roundCursor', route.roundCursor)
  const path = '/api/v1/paper-works/' + encodeURIComponent(route.workId) + '?' + params
  return <>
    <a className="back-link" href={directoryHref(locale, { view: 'works', q: route.q, cursor: route.cursor }) + '#work-' + route.workId}>← {copy.worksTab}</a>
    <PublicPage key={path} path={path} schema={paperWorkDetail} copy={copy}>{data => <>
      <h1>{data.work.title}</h1>
      {!data.work.identityConfirmed && <p>{copy.sourceUnconfirmed}</p>}
      {data.work.sourceUrl && <a href={data.work.sourceUrl} target="_blank" rel="noopener noreferrer">{copy.original} ↗</a>}
      <p>{copy.workCredit}{' '}<a href={contributionTermsHref(locale)}>{copy.contributionTerms}</a></p>
      <WorkTopology data={data} locale={locale} copy={copy} route={route} />
      <section className="paper-records" id="work-problems"><h2>{copy.relatedProblems}</h2>
        <nav className="directory-filters" aria-label={copy.relatedProblems}>
          <a aria-current={!route.status ? 'page' : undefined} href={directoryHref(locale, { ...route, status: undefined, problemCursor: undefined }) + '#work-problems'}>{copy.allProblems} <b>{Object.values(data.work.problemCounts).reduce((sum, n) => sum + n, 0)}</b></a>
          {workProblemStatuses.map(status => <a key={status} aria-current={route.status === status ? 'page' : undefined}
            href={directoryHref(locale, { ...route, status, problemCursor: undefined }) + '#work-problems'}>{copy['proof-' + status]} <b>{data.work.problemCounts[status]}</b></a>)}
        </nav>
        {data.problems.length ? <ul>{data.problems.map(problem => <li key={problem.problemId}>
          <a id={'work-problem-' + problem.problemId} href={problemHref(locale, problem.problemId)}
            onClick={() => rememberRow('work-problem-' + problem.problemId)}>{problem.title}</a> · {copy['proof-' + problem.status]}
          <div className="work-problem-id">{copy.problemIdentifier} <code>{problem.problemId}</code></div>
          <p>{problem.sourceUrl ? <a href={problem.sourceUrl} target="_blank" rel="noopener noreferrer">{problem.locator || copy.original} ↗</a> : problem.locator}</p>
        </li>)}</ul> : <p>{copy.noProblems}</p>}
        <PageLinks first={route.problemCursor && directoryHref(locale, { ...route, problemCursor: undefined }) + '#work-problems'}
          next={data.nextProblemCursor ? directoryHref(locale, { ...route, problemCursor: data.nextProblemCursor }) + '#work-problems' : undefined} copy={copy} />
      </section>
      <section id="work-rounds"><h2>{copy.publicRounds} · {data.work.roundCount.toLocaleString(locale)}</h2>
        {data.work.roundCount > 0 && <p className="paper-record-note">{copy.roundOutcome}</p>}
        {data.rounds.length ? <RoundRows rounds={data.rounds} locale={locale} copy={copy} from={route} /> : <p>{copy.noInventory}</p>}
        <PageLinks first={route.roundCursor && directoryHref(locale, { ...route, roundCursor: undefined }) + '#work-rounds'}
          next={data.nextRoundCursor ? directoryHref(locale, { ...route, roundCursor: data.nextRoundCursor }) + '#work-rounds' : undefined} copy={copy} />
      </section>
    </>}</PublicPage>
  </>
}
