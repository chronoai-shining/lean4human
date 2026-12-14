import { useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { ArrowUpRight, Orbit } from 'lucide-react'
import { countText, edgeArcs, edgeTotal, graphKinds } from './knowledgeEdges'
import type { Locale } from './locale'
import { messages } from './messages'
import { problemHref } from './problems'
import {
  arcPath, countGraphItems, derivationChain, filterGraph, graphAction, graphView, layoutKnowledgeGraph, tickPath,
  type GraphFilter, type GraphItem, type GraphNode,
} from './workKnowledgeGraphModel'
import './workKnowledgeGraph.css'

type Copy = Record<string, string>
const filters: GraphFilter[] = ['all', ...graphKinds]
const round = (value: number) => Math.round(value * 100) / 100

// Eight vertices with flat top and sides, like the site's seal.
function octagonPoints(cx: number, cy: number, radius: number) {
  return Array.from({ length: 8 }, (_, index) => {
    const angle = Math.PI / 8 + index * Math.PI / 4
    return round(cx + radius * Math.cos(angle)) + ',' + round(cy + radius * Math.sin(angle))
  }).join(' ')
}

function statusLabel(item: GraphItem, copy: Copy) {
  if (item.source) return copy['external-' + item.source.type]
  if (!item.status) return undefined
  if (item.status === 'failed' || item.status === 'preparation-failed' || item.status === 'deleted') return copy['stage-' + item.status]
  return item.status === 'admission' ? copy['graphStatus-admission'] : copy['proof-' + item.status]
}

function targetText(item: GraphItem) {
  if (item.kind === 'create' || item.kind === 'local') return item.problemTitle ?? item.problemId
  return item.kind === 'external' ? item.target : undefined
}

function NodeShape({ node }: { node: GraphNode }) {
  const { x, y, radius, item } = node
  if (item.kind === 'external') return <polygon className="kg-shape" points={octagonPoints(x, y, radius + 1)} />
  if (item.kind === 'local') return <>
    <circle className="kg-shape kg-ring" cx={x} cy={y} r={radius} />
    <circle className="kg-shape kg-pip" cx={x} cy={y} r={round(Math.max(1.5, radius * 0.5))} />
  </>
  return <circle className="kg-shape" cx={x} cy={y} r={radius} />
}

function Action({ item, locale, copy, roundHref }: { item: GraphItem; locale: Locale; copy: Copy; roundHref?: string }) {
  const action = graphAction(item, Boolean(roundHref))
  if (!action) return <p className="kg-no-action">{copy.graphNoAction}</p>
  if (action.type === 'problem') {
    return <a className="kg-action" href={problemHref(locale, action.problemId)}>
      {copy.graphOpenProblem.replace('{id}', action.problemId)}<ArrowUpRight size={15} aria-hidden="true" />
    </a>
  }
  if (action.type === 'external') {
    return <a className="kg-action" href={action.url} target="_blank" rel="noopener noreferrer">
      {item.source?.type === 'lean' ? <code translate="no">{item.source.declaration}</code> : copy.graphOpenExternal}
      <ArrowUpRight size={15} aria-hidden="true" />
    </a>
  }
  if (action.type === 'point') {
    return <a className="kg-action" href={'#point-' + action.number}>{copy.graphOpenPoint.replace('{n}', String(action.number))}</a>
  }
  return <a className="kg-action" href={roundHref}>{copy.graphOpenRound}<ArrowUpRight size={15} aria-hidden="true" /></a>
}

const legend: [string, ReactNode][] = [
  ['proved', <circle className="kg-shape" r="6" data-status="proved" />],
  ['disproved', <circle className="kg-shape" r="6" data-status="disproved" />],
  ['unproved', <circle className="kg-shape" r="6" data-status="unproved" />],
  ['admission', <circle className="kg-shape" r="6" data-status="admission" />],
  ['local', <g data-status="proved"><circle className="kg-shape kg-ring" r="7" /><circle className="kg-shape kg-pip" r="3" /></g>],
  ['external', <polygon className="kg-shape" data-edge="external" points={octagonPoints(0, 0, 7)} />],
  ['derived', <path className="kg-legend-arc" d="M-8 5Q0 -9 8 5" />],
]

// One paper work's local knowledge graph: the work at the core, each charted item
// as a node and each corollary as a directed arc from the item it follows from.
// The SVG is one tab stop; arrow keys move between nodes, Enter pins a node and
// Escape releases it. The list below repeats every edge as plain text.
export function WorkKnowledgeGraph({ items, title, locale, copy, sourceNote, roundHref }: {
  items: GraphItem[]
  title: string
  locale: Locale
  copy: Copy
  sourceNote: string
  roundHref?: string
}) {
  const edgeCopy = messages(locale, 'knowledgeEdges')
  const id = useId()
  const [filter, setFilter] = useState<GraphFilter>('all')
  const [selected, setSelected] = useState<string | null>(null)
  const [hovered, setHovered] = useState<string | null>(null)
  const [focusKey, setFocusKey] = useState<string | null>(null)
  const [focusWithin, setFocusWithin] = useState(false)
  const nodeRefs = useRef(new Map<string, SVGGElement>())

  const counts = useMemo(() => countGraphItems(items), [items])
  const shown = useMemo(() => filterGraph(items, filter), [items, filter])
  const layout = useMemo(() => layoutKnowledgeGraph(shown.items, shown.context), [shown])
  const byKey = useMemo(() => new Map(layout.nodes.map(node => [node.key, node])), [layout])
  const total = edgeTotal(counts)
  const number = new Intl.NumberFormat(locale)
  const arcs = edgeArcs(counts)

  const present = (key: string | null) => key !== null && byKey.has(key) ? key : null
  const tabKey = present(focusKey) ?? layout.nodes[0]?.key ?? null
  const active = present(hovered) ?? present(selected) ?? (focusWithin ? tabKey : null)
  const chain = useMemo(() => active ? derivationChain(shown.items, active, layout.parents) : null, [active, shown, layout])
  const activeNode = active ? byKey.get(active) : undefined
  const parentKey = active ? layout.parents.get(active) : undefined
  const parentLabel = parentKey ? byKey.get(parentKey)?.item.label : undefined

  function focusNode(key: string) {
    setFocusKey(key)
    nodeRefs.current.get(key)?.focus()
  }

  function onKeyDown(event: KeyboardEvent<SVGGElement>, index: number, key: string) {
    const last = layout.nodes.length - 1
    const move = { ArrowRight: index + 1, ArrowDown: index + 1, ArrowLeft: index - 1, ArrowUp: index - 1, Home: 0, End: last }[event.key]
    if (move !== undefined) {
      event.preventDefault()
      focusNode(layout.nodes[(move + layout.nodes.length) % layout.nodes.length].key)
    } else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      setSelected(current => current === key ? null : key)
    } else if (event.key === 'Escape' && selected) {
      event.preventDefault()
      setSelected(null)
    }
  }

  const nodeLabel = (item: GraphItem) => [item.label, edgeCopy['edge-' + item.kind], statusLabel(item, copy)].filter(Boolean).join(' · ')
  const linkState = (from: string, to: string) => !chain ? {} : (from === '' ? chain.has(to) : chain.has(from) && chain.has(to))
    ? { 'data-active': true } : { 'data-dim': true }

  return <section className="kg" aria-labelledby={id + '-title'}>
    <header className="kg-head">
      <p className="kg-eyebrow engraved-label"><Orbit size={14} aria-hidden="true" />{copy.graphEyebrow}</p>
      <h2 id={id + '-title'}>{copy.graphTitle}</h2>
      <p className="kg-intro">{copy.graphIntro}</p>
      <p className="kg-source">{sourceNote}</p>
    </header>

    <div className="kg-tabs" role="group" aria-label={copy.graphFilter}>
      {filters.map(option => {
        const count = option === 'all' ? items.length : counts[option]
        return <button key={option} type="button" aria-pressed={filter === option} data-edge={option === 'all' ? undefined : option}
          disabled={option !== 'all' && count === 0} onClick={() => setFilter(option)}>
          {copy['edgeTab-' + option]} <b>{number.format(count)}</b>
        </button>
      })}
    </div>
    {layout.mode === 'cluster' && <p className="kg-note">{copy.graphCluster}</p>}

    <div className="kg-stage">
      <div className="kg-figure">
        <svg viewBox={`${-graphView.half} ${-graphView.half} ${graphView.half * 2} ${graphView.half * 2}`} role="group"
          aria-label={copy.graphChart.replace('{title}', title).replace('{count}', number.format(layout.nodes.length))}
          data-mode={layout.mode} data-focus={chain ? true : undefined}>
          <defs>
            <radialGradient id={id + '-glow'}>
              <stop offset="0" stopColor="#d4a24c" stopOpacity=".32" />
              <stop offset="1" stopColor="#d4a24c" stopOpacity="0" />
            </radialGradient>
            <marker id={id + '-arrow'} className="kg-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="9" markerHeight="9"
              markerUnits="userSpaceOnUse" orient="auto">
              <path d="M0 0L10 5L0 10z" />
            </marker>
          </defs>
          <path className="kg-ticks" d={tickPath()} aria-hidden="true" />
          <g aria-hidden="true">
            <circle className="kg-dial" r={graphView.ticks} />
            {layout.orbits.map(radius => <circle key={radius} className="kg-orbit" r={radius} />)}
            {layout.sectors.map(sector => <g key={sector.kind} data-edge={sector.kind}>
              <path className="kg-sector" d={sector.d} />
              <text className="kg-sector-label" x={sector.label.x} y={sector.label.y} textAnchor={sector.label.anchor}
                dominantBaseline="middle">{number.format(sector.count)}</text>
            </g>)}
          </g>
          <g className="kg-links" aria-hidden="true">
            {layout.links.map(link => <path key={link.key} className="kg-link" d={link.d} data-link={link.kind}
              markerEnd={link.kind === 'derived' ? `url(#${id}-arrow)` : undefined} {...linkState(link.from, link.to)} />)}
          </g>
          <g className="kg-core" aria-hidden="true">
            <circle className="kg-core-glow" r={graphView.core + 30} fill={`url(#${id}-glow)`} />
            <circle className="kg-ring-track" r={graphView.ring} />
            {arcs.length === 1
              ? <circle className="kg-ring-arc" r={graphView.ring} data-edge={arcs[0].kind} />
              : arcs.map(arc => <path key={arc.kind} className="kg-ring-arc" d={arcPath(graphView.ring, arc.start, arc.end)} data-edge={arc.kind} />)}
            <polygon className="kg-seal" points={octagonPoints(0, 0, graphView.core)} />
            <polygon className="kg-seal-inner" points={octagonPoints(0, 0, graphView.core - 6)} />
            <text className="kg-core-total" y="-6" textAnchor="middle" dominantBaseline="middle">{number.format(total)}</text>
            <text className="kg-core-caption" y="22" textAnchor="middle" dominantBaseline="middle">{countText(copy, 'graphCore', locale, total)}</text>
          </g>
          <g className="kg-nodes" role="group" aria-label={copy.graphNodes}
            onFocus={() => setFocusWithin(true)} onBlur={() => setFocusWithin(false)}>
            {layout.nodes.map((node, index) => {
              const { item, key } = node
              return <g key={key} ref={element => { if (element) nodeRefs.current.set(key, element); else nodeRefs.current.delete(key) }}
                className="kg-node" role="button" tabIndex={key === tabKey ? 0 : -1} aria-label={nodeLabel(item)}
                aria-pressed={selected === key} data-edge={item.kind} data-status={item.status}
                data-context={node.context || undefined} data-active={chain?.has(key) || undefined}
                data-dim={(chain && !chain.has(key)) || undefined}
                onMouseEnter={() => setHovered(key)} onMouseLeave={() => setHovered(current => current === key ? null : current)}
                onFocus={() => setFocusKey(key)} onClick={() => { setFocusKey(key); setSelected(current => current === key ? null : key) }}
                onKeyDown={event => onKeyDown(event, index, key)}>
                <circle className="kg-hit" cx={node.x} cy={node.y} r={Math.max(node.radius + 6, 10)} />
                <circle className="kg-focus" cx={node.x} cy={node.y} r={node.radius + 5} />
                <NodeShape node={node} />
                {node.label && <text className="kg-label" x={node.label.x} y={node.label.y} textAnchor={node.label.anchor}
                  dominantBaseline="middle" transform={`rotate(${node.label.rotate} ${node.label.x} ${node.label.y})`}>{node.label.text}</text>}
              </g>
            })}
          </g>
        </svg>
        {layout.nodes.length === 0 && <p className="kg-empty">{copy.graphEmpty}</p>}
      </div>

      <aside className="kg-inspector" aria-labelledby={id + '-inspector'} aria-live="polite">
        <h3 id={id + '-inspector'} className="engraved-label">{copy.graphInspector}</h3>
        {activeNode ? <>
          <p className="kg-inspector-title">{activeNode.item.label}</p>
          <dl>
            <div><dt>{copy.graphLocator}</dt><dd translate="no">{activeNode.item.locator}</dd></div>
            {activeNode.item.form && <div><dt>{copy.graphForm}</dt><dd>{copy[activeNode.item.form]}</dd></div>}
            <div><dt>{copy.graphRole}</dt><dd className="kg-role" data-edge={activeNode.item.kind}>{edgeCopy['edge-' + activeNode.item.kind]}</dd></div>
            {statusLabel(activeNode.item, copy) && <div><dt>{copy.graphStatus}</dt><dd>{statusLabel(activeNode.item, copy)}</dd></div>}
            {targetText(activeNode.item) && <div><dt>{copy.graphTarget}</dt><dd>{targetText(activeNode.item)}</dd></div>}
          </dl>
          {parentLabel && <p className="kg-chain">{copy.graphDerivedFrom.replace('{source}', parentLabel)}</p>}
          {activeNode.children > 0 && <p className="kg-chain">{countText(copy, 'graphChildren', locale, activeNode.children)}</p>}
          {activeNode.context && <p className="kg-chain">{copy.graphContext}</p>}
          <Action item={activeNode.item} locale={locale} copy={copy} roundHref={roundHref} />
        </> : <p className="kg-hint">{copy.graphHint}</p>}
      </aside>
    </div>

    <ul className="kg-legend" aria-label={copy.graphLegend}>
      {legend.map(([key, swatch]) => <li key={key}>
        <svg viewBox="-10 -10 20 20" aria-hidden="true">{swatch}</svg>{copy['legend-' + key]}
      </li>)}
    </ul>

    <details className="kg-list">
      <summary>{countText(copy, 'graphList', locale, shown.items.length)}</summary>
      <ol>{shown.items.map(item => <li key={item.key} data-edge={item.kind}>
        <span className="kg-list-locator" translate="no">{item.label}</span>
        <span className="kg-role" data-edge={item.kind}>{edgeCopy['edge-' + item.kind]}</span>
        {statusLabel(item, copy) && <span className="kg-list-status">{statusLabel(item, copy)}</span>}
        {item.kind === 'derived' && item.target && <span className="kg-list-target">{copy.graphDerivedFrom.replace('{source}', item.target)}</span>}
        {targetText(item) && <span className="kg-list-target">{targetText(item)}</span>}
        <Action item={item} locale={locale} copy={copy} roundHref={roundHref} />
      </li>)}</ol>
    </details>
  </section>
}
