import { useEffect, useRef, useState } from 'react'
import { Activity, ArrowRight, BookOpen } from 'lucide-react'
import { FirstAuthorLogin } from './DiscoveryInscription'
import { buildFrontierMosaic, FRONTIER_MOSAIC_CELLS, type FrontierCellTone, type FrontierMosaicModel } from './frontierMosaicModel.ts'
import { representativeTitle, type RecentHighlight } from './leaderboard'
import { formatEventTime, type Locale } from './locale'
import { messages } from './messages'
import { TagIcon } from './ProblemContext'
import { allProblems, catalogHref, problemHref, watchCatalogOverview } from './problems'
import type { CatalogOverview, CatalogOverviewState, ProofStatus } from './problems'
import './frontierMosaic.css'

export function statusHref(locale: Locale, ...statuses: ProofStatus[]) {
  return catalogHref(locale, { ...allProblems, tags: statuses.map(key => ({ category: 'status' as const, key })) })
}

// Display order matches the cells: settled ground first, then the open veins.
const tones = [
  { tone: 'proved', count: 'provedProblems', label: 'verdictProved' },
  { tone: 'disproved', count: 'disprovedProblems', label: 'verdictDisproved' },
  { tone: 'unproved', count: 'unprovedProblems', label: 'unproved' },
] as const satisfies readonly { tone: FrontierCellTone; count: keyof CatalogOverview; label: string }[]

// Owns a catalog overview subscription only when the parent passes none.
function useOwnOverview(owned: boolean) {
  const [state, setState] = useState<CatalogOverviewState>({ snapshot: null, status: 'loading' })
  const watcher = useRef<ReturnType<typeof watchCatalogOverview> | null>(null)
  useEffect(() => {
    if (!owned) return
    const view = watchCatalogOverview(setState)
    watcher.current = view
    return () => {
      view.stop()
      watcher.current = null
    }
  }, [owned])
  return { state, refresh: () => void watcher.current?.refresh() }
}

function mosaicModel(overview: CatalogOverview | null): FrontierMosaicModel | 'invalid' | null {
  if (!overview) return null
  try {
    return buildFrontierMosaic(overview)
  } catch {
    return 'invalid'
  }
}

function fill(template: string, values: Record<string, string>) {
  return template.replace(/\{(\w+)\}/g, (match, key: string) => values[key] ?? match)
}

function Cells({ cells, label }: { cells: readonly (FrontierCellTone | 'pending')[]; label?: string }) {
  return <div className="frontier-grid" role={label ? 'img' : undefined} aria-label={label} aria-hidden={label ? undefined : true}>
    {cells.map((tone, index) => <span key={index} className="frontier-cell" data-tone={tone} />)}
  </div>
}

const pendingCells = Array<'pending'>(FRONTIER_MOSAIC_CELLS).fill('pending')

function LatestPulse({ locale, highlight }: { locale: Locale; highlight: RecentHighlight }) {
  const copy = messages(locale, 'home')
  const problemCopy = messages(locale, 'problems')
  const time = formatEventTime(locale, highlight.verifiedAt)
  return <p className="frontier-pulse">
    <span className="frontier-pulse-label"><Activity size={14} aria-hidden="true" />{copy.frontierPulse}</span>
    <a href={problemHref(locale, highlight.problemId)}>{representativeTitle(highlight, locale)}</a>
    <span className="frontier-pulse-meta">
      <span>{problemCopy[highlight.verdict === 'proved' ? 'verdictProved' : 'verdictDisproved']}</span>
      <FirstAuthorLogin locale={locale} author={highlight.author} />
      {time && <time dateTime={highlight.verifiedAt}>{time}</time>}
    </span>
  </p>
}

// The proportion of settled and open propositions as 60 engraved cells. The
// inline variant reuses the home ledger's snapshot; the hall variant reads its own
// when the parent passes no overview, and adds the filters and latest first solution.
export function FrontierMosaic({ locale, overview, variant, recentHighlights }: {
  locale: Locale; overview?: CatalogOverview | null; variant: 'inline' | 'hall'; recentHighlights?: RecentHighlight[]
}) {
  const copy = messages(locale, 'home')
  const problemCopy = messages(locale, 'problems')
  const owned = overview === undefined
  const own = useOwnOverview(owned)
  const snapshot = owned ? own.state.snapshot : overview
  const status = owned ? own.state.status : snapshot ? 'ready' : 'loading'
  const model = mosaicModel(snapshot)
  const number = new Intl.NumberFormat(locale)

  const label = model && model !== 'invalid' && model.totalProblems > 0 ? fill(copy.frontierAria, {
    total: number.format(model.totalProblems),
    settled: number.format(model.settledProblems),
    settledPercent: model.settledPercent,
    proved: number.format(model.provedProblems),
    disproved: number.format(model.disprovedProblems),
    unproved: number.format(model.unprovedProblems),
    unprovedPercent: model.unprovedPercent,
    cells: number.format(FRONTIER_MOSAIC_CELLS),
  }) : undefined

  const retry = owned && <button type="button" className="home-retry" onClick={own.refresh}>{copy.retry}</button>
  const body = model === 'invalid' ? <p className="frontier-note" role="status">{copy.frontierInvalid}</p>
    : model && model.totalProblems === 0 ? <p className="frontier-note">{copy.frontierEmpty}</p>
    : !model && owned && status === 'error' ? <p className="frontier-note"><span role="status">{copy.frontierUnavailable}</span> {retry}</p>
    : <div className="frontier-chart">
      <Cells cells={model ? model.cells : pendingCells} label={label} />
      <div className="frontier-scale">
        <p className="frontier-readout">
          <span>{copy.frontierSettled} <strong>{model ? model.settledPercent : '—'}</strong></span>
          <span>{copy.frontierOpen} <strong>{model ? model.unprovedPercent : '—'}</strong></span>
        </p>
        <ul className="frontier-legend" aria-label={copy.frontierLegend}>
          {tones.map(({ tone, count, label }) => <li key={tone}>
            <span className="frontier-cell" data-tone={tone} aria-hidden="true" />
            {problemCopy[label]}
            {variant === 'hall' && model && <span className="frontier-legend-count">{number.format(model[count])}</span>}
          </li>)}
        </ul>
      </div>
    </div>
  // A notice only for the snapshot this component reads; the home ledger shows its own.
  const notice = owned && snapshot && (status === 'delayed'
    ? <p className="frontier-note" role="status">{copy.ledgerDelayed}</p>
    : status === 'error' ? <p className="frontier-note"><span role="status">{copy.ledgerStale}</span> {retry}</p> : null)

  if (variant === 'inline') return <section className="frontier-mosaic" data-variant="inline" aria-labelledby="frontier-heading">
    <h3 id="frontier-heading">{copy.frontierTitle}</h3>
    {body}
  </section>

  const latest = recentHighlights?.[0]
  const links = [
    { tone: 'unproved', label: copy.frontierOpenLink, count: snapshot?.unprovedProblems },
    { tone: 'proved', label: problemCopy.verdictProved, count: snapshot?.provedProblems },
    { tone: 'disproved', label: problemCopy.verdictDisproved, count: snapshot?.disprovedProblems },
  ] as const
  return <section className="frontier-mosaic" data-variant="hall" aria-labelledby="frontier-heading" aria-busy={!snapshot && status === 'loading'}>
    <header className="frontier-header">
      <div className="frontier-heading">
        <p className="frontier-eyebrow engraved-label">{copy.frontierEyebrow}</p>
        <h2 id="frontier-heading">{copy.frontierTitle}</h2>
        <p className="frontier-intro">{copy.frontierIntro}</p>
      </div>
      {/* The ledger size from this snapshot. Discoverer counts come only from the
          leaderboard totals below, so the page never shows two of them. */}
      <a className="frontier-total" href={catalogHref(locale, allProblems)}>
        <BookOpen size={16} aria-hidden="true" />
        <strong data-pending={snapshot ? undefined : true}>{snapshot ? number.format(snapshot.totalProblems) : '—'}</strong>
        <span>{copy.frontierTotal}</span>
      </a>
    </header>
    {!snapshot && status === 'loading' && <p className="frontier-note" role="status">{copy.frontierLoading}</p>}
    {notice}
    {body}
    <nav className="frontier-links" aria-label={copy.browseStatus}>
      {links.map(link => <a key={link.tone} href={statusHref(locale, link.tone)}>
        <TagIcon category="status" tagKey={link.tone} />
        <span>{link.label}</span>
        {link.count !== undefined && <span className="frontier-link-count">{number.format(link.count)}</span>}
        <ArrowRight size={14} aria-hidden="true" />
      </a>)}
    </nav>
    {latest && <LatestPulse locale={locale} highlight={latest} />}
  </section>
}
