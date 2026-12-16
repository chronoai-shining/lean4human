import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Activity, ArrowLeft, ArrowRight, ArrowUpRight, BookOpenText, Bot, ChevronRight, FilePenLine, RefreshCw, Search } from 'lucide-react'
import type { ZodType, infer as Infer } from 'zod'
import { EdgeBreakdown } from './EdgeBreakdown'
import { countText, edgeTotal, shownEdges } from './knowledgeEdges'
import { messages } from './messages'
import { contributionTermsHref, dispositions, paperHref, roundStatuses, treePath, workProblemStatuses, workStatusHref, type PaperDirectoryRoute, type PaperTreeRoute } from './paperRoutes'
import { countedPaperList, paperRequest, paperWorkDetail, paperWorks, reviewActivity, treePage, type EdgeCounts, type PaperWorkDetail, type TreePage } from './papers'
import { MathText } from './MathText'
import { PaperReading } from './PaperReading'
import { archiveReading, catalogUrl } from './paperLocations'
import { PublicAlias } from './PaperHistory'
import { PaperStatus } from './PaperProgress'
import { problemHref } from './problems'
import type { Locale } from './locale'
import { ShareHonorBar } from './ShareHonorBar'
import { buildPaperWorkTrophySubject } from './trophyCard'
import { WorkKnowledgeGraph } from './WorkKnowledgeGraph'
import { workGraph } from './workKnowledgeGraphModel'
import { usePaperRefresh } from './usePaperRefresh'
import { PaperUpdates } from './PaperUpdates'
import { BibliographicRecord, DiscoverySearch, DiscoverySources, FacetBrowser, ProblemSources } from './PaperDiscovery'
import { discoveredDetail, discoveredWorks, discoveryError, discoveryUrl, type DiscoveryList, type DiscoveryDetail } from './paperDiscoveryModel'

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
  const errorId = useId()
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
  if ('error' in result) return <p role="alert">
    <span id={errorId}>{result.error === 'not_found' ? copy.workUnavailable
      : result.error === 'missing_data' ? copy.dataIncomplete : intervalMs ? copy.progressUnavailable : discoveryError(result.error,copy)}</span>{' '}
    <button className="secondary-button" aria-describedby={errorId} onClick={retry}>
      <RefreshCw size={16} aria-hidden="true" />{copy.retry}
    </button>
  </p>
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
  const { work } = data
  const { items, counts, roundId, contributor, corrections } = workGraph(data)
  const roundTitle = roundId ? data.rounds.find(round => round.id === roundId)?.title : undefined
  const roundHref = roundId ? paperHref(locale, { id: roundId, from: route }) : undefined
  const share = buildPaperWorkTrophySubject({
    locale, workId: work.id, title: work.title, identityConfirmed: work.identityConfirmed, sourceUrl: work.sourceUrl,
    edgeCounts: counts, problemCounts: work.problemCounts, contributor, addressedCommentCount: corrections,
    canonicalPath: paperHref(locale, { directory: { view: 'work', workId: work.id } }),
    publicWork: true, includesPrivateReview: false,
  })
  const total = edgeTotal(counts)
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
      sourceNote={roundId ? copy.graphFromTopology.replace('{round}', roundTitle ?? roundId) : copy.graphFromProblems} />}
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

export function WorkCatalog({ route, locale, copy, subject }: Props & { route: Route<'works'>; subject:string|null }) {
  const params = new URLSearchParams({ locale })
  if (route.q) params.set('q', route.q)
  if (route.cursor) params.set('cursor', route.cursor)
  const advanced = route.discovery !== undefined
  const fields = new URLSearchParams(route.discovery)
  const panel = fields.get('panel')
  const author = fields.get('authorId')
  const updates = advanced && <PaperUpdates route={route} locale={locale} copy={copy} subject={subject}/>
  if(panel==='updates' || panel==='following') return updates
  const path = advanced ? discoveryUrl(route,locale) : '/api/v1/paper-works?' + params
  return <>
    {advanced ? <>
      <DiscoverySearch route={route} locale={locale} copy={copy}/>
      {author ? <h2>{copy.discoverById} · <a href={'https://orcid.org/'+encodeURIComponent(author)} rel="noreferrer" target="_blank">{author}</a></h2>
        : fields.has('author') && <h2>{copy.discoverByName} · {fields.getAll('author').join(', ')}</h2>}
      {updates}
    </> : <>
    <form className="work-search" role="search" action={paperHref(locale, {})}>
      <label htmlFor="work-query">{copy.searchWorks}</label>
      <div className="work-search-field"><Search aria-hidden="true" size={19} />
        <input key={route.q} type="search" id="work-query" name="q" defaultValue={route.q} placeholder={copy.searchHint} />
        <button type="submit" className="primary-button">{copy.searchButton}</button>
      </div>
    </form>
    <a className="discovery-entry" href={directoryHref(locale,{view:'works',q:route.q,discovery:''})}>{copy.discoverTitle} <ArrowRight size={16}/></a>
    <ReviewActivity locale={locale} copy={copy} />
    <ProgressStrip locale={locale} copy={copy} />
    </>}
    <PublicPage<Infer<typeof paperWorks> | DiscoveryList> key={path} path={path} schema={advanced?discoveredWorks:paperWorks} copy={copy}>{data => <>
      {'facets' in data && <FacetBrowser data={data} route={route} locale={locale} copy={copy}/>}
      <div className="work-results-heading">
        <p role="status">{copy.workTotal.replace('{count}', data.total.toLocaleString(locale))}</p>
        {route.q && !advanced && <a href={paperHref(locale, {})}>{copy.clearSearch}</a>}
      </div>
      {!data.works.length && <p className="work-empty">{author ? copy.discoverUnconfirmed : route.q ? copy.noWorks : copy.empty}</p>}
      <ul className="work-list">{data.works.map(work => {
        const directory = { view: 'work', workId: work.id, q: route.q, cursor: route.cursor, discovery:route.discovery } as const
        const count = Object.values(work.problemCounts).reduce((sum, n) => sum + n, 0)
        return <li key={work.id}>
          <div className="work-citation">
            <a className="work-title" id={'work-' + work.id} href={directoryHref(locale, directory)}
              onClick={() => rememberRow('work-' + work.id)}>{'metadata' in work && work.metadata.title || work.title}</a>
            {'metadata' in work && <>
              <BibliographicRecord work={work} metadata={work.metadata} locale={locale} copy={copy}/>
              <div className="discovery-byline">
                {work.matchKind==='primary' && copy.discoverExact}
                {work.matchKind==='related' && copy.discoverRelated}
                {work.matchKind==='citation' && copy.discoverMention}
                {work.matchedProblemCount>0 && <a href={directoryHref(locale,directory)+'#work-problems'}>
                  {copy.discoverMatch.replace('{count}',String(work.matchedProblemCount))}
                </a>}
              </div>
            </>}
            <div className="paper-record-meta">
              <span>{copy.problemTotal.replace('{count}', String(count))}</span>
              <span>{work.roundCount ? copy.roundTotal.replace('{count}', String(work.roundCount)) : copy.noInventory}</span>
              {!work.identityConfirmed && <span className="work-unconfirmed">{copy.sourceUnconfirmed}</span>}
            </div>
            {work.edgeCounts && <EdgeBreakdown counts={work.edgeCounts} locale={locale} variant="pills" />}
            {'metadata' in work && work.matchedProblemIds.length > 0 && <div className="discovery-problems">
              {work.matchedProblemIds.map(id =>
                <a key={id} href={problemHref(locale, id)} onClick={() => rememberRow('work-' + work.id)}>{id}</a>)}
            </div>}
          </div>
          {count > 0 && <div className="work-evidence">{workProblemStatuses.filter(status => work.problemCounts[status] > 0).map(status => {
            const labelId = work.id + '-' + status
            return <a key={status} data-proof={status} href={workStatusHref(locale, directory, status)}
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


export function TreeReader({ route, locale, copy }: Props & { route: PaperTreeRoute }) {
  const endpoint = treePath(route, true)
  const path = endpoint + (endpoint.includes('?') ? '&' : '?') + 'locale=' + locale
  const [attempt, retry] = useState(0)
  const work = route.from ?? { view: 'work', workId: route.workId }
  return <>
    <a className="back-link" href={directoryHref(locale, work) + '#work-trees'}>← {copy.treeVersions}</a>
    <PublicPage key={path + ':' + attempt} path={path} schema={treePage} copy={copy}>{data =>
      data.treeId === route.treeId && data.revision === route.revision && (!route.node || route.node === data.node)
        ? <>
          {data.readingUnavailable && <p role="alert">{copy.readingUnavailable} <button onClick={() => retry(attempt+1)}>{copy.retry}</button></p>}
          <TreeSection data={data} route={route} locale={locale} copy={copy} />
        </>
        : <p role="alert">{copy.workUnavailable}</p>}
    </PublicPage>
  </>
}

function TreeSection({ data, route, locale, copy }: Props & { data: TreePage; route: PaperTreeRoute }) {
  const index = new Map(data.nodes.map(n => [n.key, n]))
  const current = index.get(data.node)!
  const root = index.get('root')!
  const expanded = new Set([data.node])
  const parents = new Map(data.nodes.flatMap(n => n.children.map(k => [k, n.key] as const)))
  for (const key of expanded) {
    const parent = parents.get(key)
    if (parent) expanded.add(parent)
  }
  const link = (change: Partial<PaperTreeRoute>) => paperHref(locale, {
    tree: { ...route, node: data.node, point: undefined, after: undefined, ...change },
  })
  function targetLink(target: string) {
    if (!target.includes(':')) return link({ node: undefined, point: target, pending: undefined, disposition: undefined })
    const [workId, treeId, revision, node, point] = target.split(':')
    return paperHref(locale, { tree: { workId, treeId, revision: Number(revision), node, point } })
  }
  function entry(key: string, prefix = ''): ReactNode {
    const n = index.get(key)!
    const title = <a href={link({ node: key })} aria-current={key === data.node ? 'location' : undefined}>
      {prefix} {n.title}
    </a>
    return <li key={key}>{n.children.length ? <details open={expanded.has(key) || undefined}>
      <summary>{title}</summary>
      <ol>{n.children.map((child, i) => entry(child, prefix ? prefix + '.' + (i + 1) : String(i + 1)))}</ol>
    </details> : title}</li>
  }
  const { coverage, points, problems } = data.metrics
  const checked = ['verified', 'materializing', 'completed'].includes(current.status)
  const source = data.source
  const annotated = Boolean(data.reading?.locations.length || data.reading?.pdf)
  useLayoutEffect(() => {
    if (route.point) document.getElementById('tree-point-' + route.point)?.focus()
  }, [route.point])
  return <article className="paper-reader" data-annotated={annotated || undefined}>
    <header>
      <h1>{root.title}</h1>
      <p>{copy.draftPinned} {route.revision} · <PaperStatus status={data.rootStatus} copy={copy} /></p>
      {data.rootStatus === 'changes-requested' && Boolean(data.revisionLocations?.length) &&
        <details className="reader-gaps" open>
          <summary>{copy.revisionFindings}</summary>
          <ul>{data.revisionLocations?.map((location, i) => <li key={i}>{location}</li>)}</ul>
        </details>}
      <details className="reader-summary" open={annotated ? undefined : true}>
      <summary>{copy.treeTotals}</summary>
      <p>{copy.sourceUnconfirmed}</p>
      <dl className="reader-totals">
        <div><dt>{copy.treeCoverage}</dt><dd>{coverage.total
          ? coverage.checked + ' / ' + coverage.total : copy.treeUnknown}</dd></div>
        <div><dt>{copy.treeVerified}</dt><dd>{points.verified} / {points.total}</dd></div>
        <div><dt>{copy.treeProofs}</dt><dd>{workProblemStatuses.map(status =>
          <span key={status}>{copy['proof-' + status]} {problems[status]} </span>)}</dd></div>
      </dl>
      </details>
      {coverage.missing.length > 0 && <p className="reader-gaps">
        <a href={link({ node: 'root' }) + '#work-tree-coverage'}>{copy.treeGaps}</a>{' '}
        {coverage.missing.map(range => range.join('–')).join(', ')}
      </p>}
    </header>
    <div className="reader-body">
      {annotated ? data.nodes.length > 1 && <details className="reading-outline">
        <summary>{copy.draftOutline}</summary><nav aria-label={copy.draftOutline}><ol>{entry('root')}</ol></nav>
      </details> : <nav aria-label={copy.draftOutline}><h2>{copy.draftOutline}</h2><ol>{entry('root')}</ol></nav>}
      <div className="reader-section" id="work-tree-coverage">
        {(!annotated || current !== root) && <><h2>{current.title}</h2>
          <p>{copy.draftVersion} {current.revision} · <PaperStatus status={current.status} copy={copy} />
            {current.pages && ' · ' + copy.treePages + ' ' + current.pages.join('–')}</p></>}
        {source && <details className="reader-summary" open={annotated ? undefined : true}>
          <summary>{copy.originalDigest}</summary><p>{source.sourceUrl
          ? <a href={source.sourceUrl} target="_blank" rel="noreferrer">{copy.original} {source.edition} ↗</a>
          : copy.treeSourceUnavailable}{' '}<code>{source.sourceSha256}</code></p></details>}
        {annotated && data.reading ? <PaperReading text={data.text} data={data.reading} copy={copy} locale={locale}
          chapterLink={link({ disposition: undefined, pending: undefined })} />
          : data.text ? <MathText text={data.text} /> : <small>{copy.treeNoText}</small>}
        {current.children.length > 0 ? <>
          <h3>{copy.draftChildren}</h3>
          <ol>{current.children.map(key => {
            const n = index.get(key)!
            return <li key={key}>
              <a href={link({ node: key })}>{n.title}</a> · {copy.draftVersion} {n.revision}
              {n.pages && ' · ' + copy.treePages + ' ' + n.pages.join('–')}{' '}
              <PaperStatus status={n.status} copy={copy} />
            </li>
          })}</ol>
        </> : <>
          <h3>{copy.draftPoints} · {current.pointCount}</h3>
          <nav className="directory-filters" aria-label={copy.treeDisposition}>
            <a href={link({ disposition: undefined })} aria-current={!route.disposition ? 'page' : undefined}>{copy.treeAllEntries}</a>
            {dispositions.map(disposition => <a key={disposition} href={link({ disposition })}
              aria-current={route.disposition === disposition ? 'page' : undefined}>{copy['kind-' + disposition]}</a>)}
          </nav>
          <nav className="directory-filters" aria-label={copy.treeVerification}>
            <a href={link({ pending: undefined })} aria-current={!route.pending ? 'page' : undefined}>{copy.treeAllStates}</a>
            {(['true', 'false'] as const).map(pending => <a key={pending} href={link({ pending })}
              aria-current={route.pending === pending ? 'page' : undefined}>{pending === 'true' ? copy.treePending : copy.treeResolved}</a>)}
          </nav>
          {!data.points.length && <p>{current.pointCount ? copy.treeNoMatches : checked ? copy.treeCheckedEmpty : copy.treeUnchecked}</p>}
          {data.points.map(point => <section className="reader-point" key={point.key} tabIndex={-1} id={'tree-point-' + point.key}>
            <h3><a href={link({ point: point.key, node: undefined })}>{point.locator}</a> · {copy[point.form]}</h3>
            <p>{copy['kind-' + point.disposition]} · {point.pending ? copy.treePending : checked ? copy.treeApproved : copy.treeRecorded}</p>
            {point.assumptions && <MathText text={point.assumptions} />}
            <MathText text={locale === 'zh' ? point.statement.zh : point.statement.en} />
            <p>{point.reason}</p>
            {point.problemId && <p><a href={problemHref(locale, point.problemId)}>{point.problemId}</a>{' '}
              {copy['proof-' + (point.problemStatus ?? 'unknown')]}</p>}
            {point.evidence && <p><a href={point.evidence.target} target="_blank" rel="noreferrer">
              {point.evidence.leanDeclaration} ↗</a></p>}
            {(['derive', 'usedBy', 'cite', 'citedBy'] as const).map(kind => point[kind].length > 0 && <details key={kind}>
              <summary>{copy['tree-' + kind]} ({point[kind].length})</summary>
              <ul aria-label={copy['tree-' + kind]}>{point[kind].map(target =>
                <li key={target}><a href={targetLink(target)}>
                  {copy['tree-' + kind]} · {target.includes(':') ? target.split(':').slice(-2).join(' / ') : target}</a></li>)}</ul>
            </details>)}
          </section>)}
          <PageLinks first={route.after || route.point ? link({ after: undefined }) : undefined}
            next={data.nextCursor != null ? link({ after: data.nextCursor }) : undefined} copy={copy} />
        </>}
      </div>
    </div>
  </article>
}
function WorkPdf({work, paperCdn = '', problems, locale, copy}: PaperWorkDetail & Props) {
  const url = catalogUrl(paperCdn,work)
  const [catalog,setCatalog] = useState<{url:string;entries:unknown}>()
  const [selected,setSelected] = useState('')
  useEffect(() => {
    if (!url) return
    const controller = new AbortController()
    fetch(url,{signal:controller.signal,credentials:'omit',referrerPolicy:'no-referrer',redirect:'error'})
      .then(r => r.ok ? r.json() : null)
      .then(entries => { if (!controller.signal.aborted) setCatalog({url,entries}) })
      .catch(() => { if (!controller.signal.aborted) setCatalog(undefined) })
    return () => controller.abort()
  },[url])
  if (!catalog || catalog.url !== url) return null
  const urls = new Set([work.sourceUrl,...problems.map(p => p.sourceUrl)].map(url => url?.split('#')[0]))
  const files = [...urls].flatMap(sourceUrl => {
    const file = archiveReading(paperCdn,{id:work.id,sourceUrl},problems,catalog.entries)
    return file ? [file] : []
  })
  const source = files.find(f => f.sourceUrl === selected) ?? files[0]
  if (!source) return null
  return <>
    <div className="work-file">
      <p className="work-byline">
        <span>{source.authors}</span>
        <a href={source.license} target="_blank" rel="noreferrer">
          {source.license.replace('https://creativecommons.org/','CC ').replace('licenses/','').replace('publicdomain/','').replace(/\/$/,'').replace('/',' ').toUpperCase()}
          <ArrowUpRight size={14} aria-hidden="true" />
        </a>
      </p>
      <div className="work-file-links">
        {files.length > 1 && <select aria-label={copy.pdfVersion} title={source.sourceUrl} value={source.sourceUrl} onChange={event => setSelected(event.target.value)}>
          {files.map(f => <option key={f.sourceUrl} value={f.sourceUrl}>
            {f.sourceUrl.replace(/^https:\/\/arxiv\.org\/pdf\//, 'arXiv:')}
          </option>)}
        </select>}
        {source.sourceUrl !== work.sourceUrl && <a href={source.sourceUrl} target="_blank" rel="noreferrer">
          {copy.openPdf} <ArrowUpRight size={14} aria-hidden="true" />
        </a>}
      </div>
    </div>
    <PaperReading key={source.data.pdf.sha256} data={source.data} copy={copy} locale={locale}
      chapterLink={location.pathname + location.search} />
  </>
}

export function WorkDetail({ route, locale, copy, subject }: Props & { route: Route<'work'>; subject:string|null }) {
  const params = new URLSearchParams({ locale })
  if (route.treeCursor) params.set('treeCursor', route.treeCursor)
  if (route.status) params.set('status', route.status)
  if (route.problemCursor) params.set('problemCursor', route.problemCursor)
  if (route.roundCursor) params.set('roundCursor', route.roundCursor)
  const advanced = route.discovery!==undefined
  const path = advanced ? discoveryUrl(route,locale) : '/api/v1/paper-works/' + encodeURIComponent(route.workId) + '?' + params
  return <>
    <nav className="work-navigation" aria-label={copy.paperNavigation}>
      <a href={directoryHref(locale, { view: 'works', q: route.q, cursor: route.cursor, discovery:route.discovery }) + '#work-' + route.workId}>
        <ArrowLeft size={16} aria-hidden="true" /> {copy.worksTab}
      </a>
      <a href={directoryHref(locale,{view:'work',workId:route.workId,discovery:advanced?undefined:''})}>
        {advanced ? copy.discoverBasic : copy.discoverTitle} <ArrowRight size={16} aria-hidden="true" />
      </a>
    </nav>
    <PublicPage<PaperWorkDetail | DiscoveryDetail> key={path} path={path} schema={advanced?discoveredDetail:paperWorkDetail} copy={copy}>{data => <>
      <header className="work-heading">
        <h1>{data.work.title}</h1>
        {!data.work.identityConfirmed && <p className="work-unconfirmed">{copy.sourceUnconfirmed}</p>}
        <div className="work-actions">
          {data.work.sourceUrl && <a href={data.work.sourceUrl} target="_blank" rel="noopener noreferrer">
            {copy.original} <ArrowUpRight size={16} aria-hidden="true" />
          </a>}
          <a href={paperHref(locale, { draft: { treeId: 'new' } })}><FilePenLine size={16} aria-hidden="true" /> {copy.draftNew}</a>
        </div>
      </header>
      {advanced && <PaperUpdates route={route} subject={subject} locale={locale} copy={copy}/>}
      {'supplements' in data && <DiscoverySources data={data} locale={locale} copy={copy}/>}
      <WorkPdf {...data} locale={locale} copy={copy} />
      <p className="work-credit">{copy.workCredit}{' '}<a href={contributionTermsHref(locale)}>{copy.contributionTerms}</a></p>
      {Boolean(data.trees?.length || route.treeCursor) && <section className="paper-records" id="work-trees">
        <h2>{copy.treeVersions}</h2>
        <ul>{data.trees?.map(tree => <li key={tree.treeId + ':' + tree.revision}>
          <a href={paperHref(locale, { tree: { treeId: tree.treeId, revision: tree.revision, workId: route.workId, from: route } })}>
            {tree.title} · {copy.draftVersion} {tree.revision}</a>{' '}
          <PaperStatus status={tree.status} copy={copy} />
        </li>)}</ul>
        <PageLinks first={route.treeCursor && directoryHref(locale, { ...route, treeCursor: undefined }) + '#work-trees'}
          next={data.nextTreeCursor ? directoryHref(locale, { ...route, treeCursor: data.nextTreeCursor }) + '#work-trees' : undefined} copy={copy} />
      </section>}
      <WorkTopology data={data} locale={locale} copy={copy} route={route} />
      <section className="paper-records" id="work-problems"><h2>{copy.relatedProblems}</h2>
        {'supplements' in data ? <p>{copy.discoverMatch.replace('{count}', String(data.work.matchedProblemCount))} · <a href={directoryHref(locale,{view:'work',workId:route.workId})+'#work-problems'}>{copy.allProblems}</a></p> : <nav className="directory-filters" aria-label={copy.relatedProblems}>
          <a aria-current={!route.status ? 'page' : undefined} href={directoryHref(locale, { ...route, status: undefined, problemCursor: undefined }) + '#work-problems'}>{copy.allProblems} <b>{Object.values(data.work.problemCounts).reduce((sum, n) => sum + n, 0)}</b></a>
          {workProblemStatuses.map(status => <a key={status} aria-current={route.status === status ? 'page' : undefined}
            href={directoryHref(locale, { ...route, status, problemCursor: undefined }) + '#work-problems'}>{copy['proof-' + status]} <b>{data.work.problemCounts[status]}</b></a>)}
        </nav>}
        {data.problems.length ? <ul>{data.problems.map((problem,index) => <li key={problem.problemId}>
          <a id={'work-problem-' + problem.problemId} href={problemHref(locale, problem.problemId)}
            onClick={() => rememberRow('work-problem-' + problem.problemId)}>{problem.title}</a> · {copy['proof-' + problem.status]}
          <div className="work-problem-id">{copy.problemIdentifier} <code>{problem.problemId}</code></div>
          {'supplements' in data && <ProblemSources data={data} index={index} locale={locale} copy={copy}/>}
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
