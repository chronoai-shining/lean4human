import { useId, useMemo, useRef, useState } from 'react'
import { ArrowRight, Atom, Hash, Network, Orbit, Sigma, type LucideIcon } from 'lucide-react'
import { agentQuickstartId, pageHref, type Locale } from './locale'
import {
  logicSpectrumViewBox, nextDomainIndex, selectPopulatedRealms,
  type AssayVerdictMode, type LogicDomainKey, type LogicEdgeKind, type LogicSpectrumDomain,
} from './logicSpectrumModel'
import { messages } from './messages'
import { TagIcon } from './ProblemContext'
import { useCatalogRequest } from './ProblemsPage'
import {
  browseProblems, catalogHref, problemHref, subjectFilters, tagName, validProblemId, type ActiveSubject, type TagOption,
} from './problems'
import './logicSpectrum.css'

const icons: Record<LogicDomainKey, LucideIcon> = {
  'quantum-physics': Atom,
  'number-theory': Hash,
  'mathematical-physics': Orbit,
  'combinatorics-algebra': Network,
  'analysis-information': Sigma,
}

function LeanFrame({ target, code, locale }: { target?: boolean; code: string; locale: Locale }) {
  const parts = code.split(/(\b(?:def|theorem|by|intro|rintro|have|exact|decide|induction|omega|rw|rfl|simp|sorry|Prop|Nat|Int)\b|[∀∃¬∧∨→])/)
  return <div className="atlas-file" translate="no">
    <div>{target ? 'Target.lean' : 'Solution.lean'} <span>· {messages(locale, 'story')[target ? 'atlasFrozen' : 'atlasSolution']}</span></div>
    <pre><code>{parts.map((part, i) => i % 2 ? <b key={i}>{part}</b> : part)}</code></pre>
  </div>
}

// Plate bounds leave the incoming arrows clear and allow the two longest labels to wrap.
const plates = {
  work: [2, 137, 90], create: [133, 60, 108], local: [177, 123, 130],
  external: [118, 188, 144], derived: [242, 60, 116],
}
const { width, height } = logicSpectrumViewBox

function Constellation({ locale, domain, mode, verdict }: {
  locale: Locale; domain: LogicSpectrumDomain; mode: AssayVerdictMode; verdict: string
}) {
  const id = useId()
  const { nodes, edges } = domain.graph
  const copy = messages(locale, 'knowledgeEdges')
  const [hover, setHover] = useState<LogicEdgeKind>()
  const [focus, setFocus] = useState<LogicEdgeKind>()
  const [pinned, setPinned] = useState<LogicEdgeKind>()
  const active = hover ?? focus ?? pinned
  const labels = Object.fromEntries(nodes.map(node => [node.id, node.label]))
  const description = edges.map(({ kind, from, to }) => [labels[from], copy['edge-' + kind], labels[to]].join(' → '))

  return <>
    <svg className="atlas-chart" viewBox={'0 0 ' + width + ' ' + height} role="img"
      aria-label={[domain.title, verdict, ...description].join('. ')}>
      <g className="atlas-dial" transform="translate(178 110)">
        <circle r="104" />
        <circle r="98" pathLength="120" strokeDasharray=".16 .84" strokeWidth="5" />
        <circle r="95" pathLength="24" strokeDasharray=".05 .95" strokeWidth="11" />
        <circle r="89" />
        <circle r="68" strokeDasharray="2 4" />
        <ellipse rx="166" ry="64" transform="rotate(-18)" />
        <path d="M-170 0H170M0-108V108" />
      </g>
      {edges.map(({ kind, path }) => <g key={kind} data-edge={kind} data-lit={active === kind}>
        <marker id={id + kind} refX="22" refY="4" markerWidth="9" markerHeight="8"
          markerUnits="userSpaceOnUse" orient="auto">
          <path d="M0 0L9 4L0 8L2 4Z" fill="var(--edge)" />
        </marker>
        <path className="atlas-arc" d={path} markerEnd={'url(#' + id + kind + ')'} />
      </g>)}
      {nodes.map(({ id: key, x, y, label }) => {
        const [left, top, w] = plates[key]
        return <g key={key} data-edge={key} data-lit={active === key}>
          <g className="atlas-star" transform={'translate(' + x + ' ' + y + ')'}>
            {key === 'work' ? <>
              <path d="M-7-16H7L16-7V7L7 16H-7L-16 7V-7Z" />
              <path d="M0-10L3-3L10 0L3 3L0 10L-3 3L-10 0L-3-3Z" fill="currentColor" />
            </> : key === 'create' ? <>
              <circle r="11" strokeDasharray={mode === 'rejected' ? '4 3' : undefined} />
              {mode !== 'rejected' && <path d={mode === 'proved' ? 'M-5 0L-1 4L6-4' : 'M-5-2H5V4'} strokeWidth="2.5" />}
            </> : <>
              <circle r="7" />
              <circle r="3" fill="currentColor" />
            </>}
          </g>
          <foreignObject x={left} y={top} width={w} height={Math.min(40, height - top)}>
            <span>{label}</span>
          </foreignObject>
        </g>
      })}
    </svg>
    <div className="atlas-legend" role="group" aria-label={copy.edgesLabel}>
      {edges.map(({ kind }) => <button type="button" key={kind} data-edge={kind} data-lit={active === kind}
        aria-pressed={pinned === kind} onClick={() => setPinned(pinned === kind ? undefined : kind)}
        onMouseEnter={() => setHover(kind)} onMouseLeave={() => setHover(undefined)}
        onFocus={() => setFocus(kind)} onBlur={() => setFocus(undefined)}>
        {copy['edge-' + kind]}
      </button>)}
    </div>
  </>
}

function shortCode(id: string) {
  return 'L4H-' + id.split('-')[3]
}

function LivePropositions({ locale, subject }: { locale: Locale; subject: ActiveSubject }) {
  const copy = messages(locale, 'story')
  const labels = messages(locale, 'problems')
  const [load] = useState(() => (signal: AbortSignal) => browseProblems(locale, subjectFilters(subject.key), signal))
  const { result, retry } = useCatalogRequest(load)
  const problems = result && 'data' in result ? result.data.problems
    .filter(p => validProblemId(p.problemId) && typeof p.title === 'string' && p.title.trim()).slice(0, 3) : []
  return <section className="atlas-live" aria-label={copy.atlasLive}>
    <header>
      <h3>{copy.atlasLive}</h3>
      <a href={catalogHref(locale, subjectFilters(subject.key))}>
        {copy.atlasCatalog}<ArrowRight size={16} aria-hidden="true" />
      </a>
    </header>
    {!result ? <p role="status">{copy.atlasLoading}</p>
      : 'error' in result ? <p role="alert">
        {copy.atlasError} <button type="button" className="home-retry" onClick={retry}>{copy.retry}</button>
      </p>
      : !problems.length ? <p role="status">{copy.atlasEmpty}</p>
      : <ul>{problems.map(({ problemId, title, status, inscription }) =>
        <li key={problemId}>
          <a href={problemHref(locale, problemId)}>
            <span className="atlas-result">
              <TagIcon category="status" tagKey={status} />
              {labels[status === 'proved' ? 'verdictProved' : status === 'disproved' ? 'verdictDisproved' : status]}
              <code>{shortCode(problemId)}</code>
              {status !== 'unproved' && inscription?.author && <b>@{inscription.author.login}</b>}
            </span>
            <strong>{title}</strong>
          </a>
        </li>)}</ul>}
  </section>
}

export default function LogicSpectrumAtlas({ locale, tags }: { locale: Locale; tags: TagOption[] }) {
  const id = useId()
  const copy = messages(locale, 'story')
  const domains = useMemo(() => selectPopulatedRealms(locale, tags), [locale, tags])
  const tabs = useRef<(HTMLButtonElement | null)[]>([])
  const [selected, setSelected] = useState<LogicDomainKey>()
  const [mode, setMode] = useState<AssayVerdictMode>('proved')
  const domain = domains.find(item => item.key === selected) ?? domains[0]
  if (!domain) return null
  const assay = domain.assays[mode]
  const verdicts = { proved: copy.atlasProved, disproved: copy.atlasDisproved, rejected: copy.atlasRejected }
  const modes: [AssayVerdictMode, string][] = [['proved', '⊢ P'], ['disproved', '⊢ ¬P'], ['rejected', '✕']]
  const agent = pageHref(locale, 'home') + '#' + agentQuickstartId

  return <section className="logic-atlas" aria-labelledby={id}>
    <header className="atlas-intro">
      <div>
        <p className="engraved-label">{copy.atlasEyebrow}</p>
        <h2 id={id}>{copy.atlasTitle}</h2>
      </div>
      <p>{copy.atlasLead}</p>
    </header>
    <div className="atlas-tabs" role="tablist" aria-label={copy.atlasDomains}>
      {domains.map(({ key, title }, i) => {
        const Icon = icons[key]
        return <button type="button" key={key} role="tab" id={id + key} aria-controls={id + '-panel'}
          aria-selected={key === domain.key} tabIndex={key === domain.key ? 0 : -1}
          ref={tab => { tabs.current[i] = tab }} onClick={() => setSelected(key)}
          onKeyDown={event => {
            const next = nextDomainIndex(i, event.key, domains.length)
            if (next === null) return
            event.preventDefault()
            setSelected(domains[next].key)
            tabs.current[next]?.focus()
          }}>
          <Icon size={22} strokeWidth={1.6} aria-hidden="true" />
          <strong>{title}</strong>
        </button>
      })}
    </div>
    <div className="atlas-panel" role="tabpanel" id={id + '-panel'} aria-labelledby={id + domain.key}
      tabIndex={0} data-mode={mode}>
      <LivePropositions key={locale + '/' + domain.primary.key} locale={locale} subject={domain.primary} />
      <div className="atlas-source">
        <h3><span>01</span>{copy.atlasSource}</h3>
        <small>{domain.sourceKind}</small>
        <blockquote>{domain.informalClaim}</blockquote>
        <aside><strong>{copy.atlasBlind}</strong>{domain.blindSpot}</aside>
        <p className="atlas-inspiration">{copy.atlasInspiration}
          {domain.sources.map(source => <a key={source} href={'https://lean4human.org' + problemHref(locale, source)}
            title={source}>{shortCode(source)}</a>)}
        </p>
      </div>
      <div className="atlas-assay">
        <h3><span>02</span>{copy.atlasKernel}</h3>
        <div className="atlas-modes" role="group" aria-label={copy.atlasModes}>
          {modes.map(([key, symbol]) => <button type="button" key={key} data-mode={key}
            aria-pressed={mode === key} onClick={() => setMode(key)}>
            <b aria-hidden="true">{symbol}</b>{verdicts[key]}
          </button>)}
        </div>
        <p className="atlas-note">{copy.atlasVariant}</p>
        <LeanFrame locale={locale} target code={assay.targetLean} />
        <LeanFrame locale={locale} code={assay.proofLean} />
        <p role="status">{assay.receipt}</p>
      </div>
      <div className="atlas-graph">
        <h3><span>03</span>{copy.atlasGraph}</h3>
        <Constellation key={domain.key} locale={locale} domain={domain} mode={mode} verdict={verdicts[mode]} />
      </div>
      <footer className="atlas-actions">
        {domain.subjects.slice(1, 3).map(tag => <a key={tag.key} href={catalogHref(locale, subjectFilters(tag.key))}>
          {tagName(tag, locale)}<ArrowRight size={16} aria-hidden="true" />
        </a>)}
        <a href={pageHref(locale, 'papers')}>{copy.atlasWorks}<ArrowRight size={16} aria-hidden="true" /></a>
        <a href={agent}>{copy.atlasAgent}<ArrowRight size={16} aria-hidden="true" /></a>
      </footer>
    </div>
  </section>
}
