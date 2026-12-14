import { emptyEdgeCounts, graphKinds, type GraphKind } from './knowledgeEdges.ts'
import { externalSource, hasPublicProblem, type EdgeCounts, type PaperPoint, type PaperWorkDetail, type PlanResult, type TopologyEdge } from './papers.ts'

// The local knowledge graph of one paper work: the work at the centre, one node
// per charted item, and the four directed edge kinds of a paper inventory.
// Every function here is pure and deterministic, so the same input always
// draws the same chart.

export type GraphFilter = GraphKind | 'all'
export type GraphStatus = 'proved' | 'disproved' | 'unproved' | 'unknown' | 'admission' | 'failed' | 'preparation-failed' | 'deleted'

export type GraphItem = {
  key: string
  locator: string
  label: string
  kind: GraphKind
  form?: PaperPoint['form']
  target?: string
  source?: ReturnType<typeof externalSource>
  problemId?: string
  problemTitle?: string
  // Only nodes that are Lean4Human problems carry a status.
  status?: GraphStatus
  publicProblem: boolean
  // Position in the round's inventory, for #point-N links on a round page.
  pointNumber?: number
}

export const maxGraphItems = 200
// Up to this many nodes keep their own labels on the chart.
export const orbitLimit = 28

export function countGraphItems(items: readonly Pick<GraphItem, 'kind'>[]): EdgeCounts {
  const counts = emptyEdgeCounts()
  for (const { kind } of items) counts[kind] += 1
  return counts
}

function uniqueKeys(locators: string[]) {
  const seen = new Map<string, number>()
  return locators.map(locator => {
    const count = (seen.get(locator) ?? 0) + 1
    seen.set(locator, count)
    return count === 1 ? locator : locator + '#' + count
  })
}

function problemStatus(kind: GraphKind, problemId?: string, status?: TopologyEdge['problemStatus'], stage?: string): GraphStatus | undefined {
  if (kind === 'external' || kind === 'derived') return undefined
  if (kind === 'create') {
    if (stage === 'failed' || stage === 'preparation-failed' || stage === 'deleted') return stage
    if (stage === 'queued' || stage === 'preparing' || stage === 'provisioning') return 'admission'
    if (!problemId || (stage !== undefined && stage !== 'ready')) return 'unknown'
  }
  return status ?? 'unknown'
}

function cleanLabel(label: string | undefined, fallback: string) {
  return label?.trim() || fallback
}

// The latest public round's edges, as the API publishes them for a work.
export function itemsFromTopology(edges: readonly TopologyEdge[]): GraphItem[] {
  const shown = edges.slice(0, maxGraphItems)
  const keys = uniqueKeys(shown.map(edge => edge.locator))
  return shown.map((edge, index) => {
    const problemId = edge.kind === 'create' || edge.kind === 'local' ? edge.problemId : undefined
    return {
      key: keys[index], locator: edge.locator, label: cleanLabel(edge.locatorLabel, edge.locator), kind: edge.kind,
      form: edge.form, target: edge.target, problemId, problemTitle: edge.problemTitle,
      source: edge.kind === 'external' ? externalSource(edge) : undefined,
      status: problemStatus(edge.kind, problemId, edge.problemStatus, edge.publicationStage),
      publicProblem: Boolean(problemId) && (edge.kind === 'local' || !edge.publicationStage || edge.publicationStage === 'ready'),
    }
  })
}

// A work without a public inventory still has catalog problems that cite it.
// Each becomes a site node linked to the work.
export function itemsFromWorkProblems(problems: PaperWorkDetail['problems']): GraphItem[] {
  const shown = problems.slice(0, maxGraphItems)
  const keys = uniqueKeys(shown.map(problem => problem.problemId))
  return shown.map((problem, index) => ({
    key: keys[index], locator: problem.locator ?? problem.problemId, label: cleanLabel(problem.locator ?? undefined, problem.title),
    kind: 'local', problemId: problem.problemId, problemTitle: problem.title, status: problem.status, publicProblem: true,
  }))
}

// The latest submission may differ from the round whose receipts produced these edges.
export function workGraph({ work, topology, problems }: Pick<PaperWorkDetail, 'work' | 'topology' | 'problems'>) {
  const chart = topology?.edges.length ? topology : undefined
  const items = chart ? itemsFromTopology(chart.edges) : itemsFromWorkProblems(problems)
  return {
    items,
    counts: work.edgeCounts ?? (chart ? countGraphItems(items) : undefined),
    roundId: chart?.roundId,
    contributor: chart?.contributor,
    corrections: chart?.addressedCommentCount ?? 0,
  }
}

// A round's confirmed plan results in inventory order. Undecided items have no edge yet.
export function itemsFromPaper(points: readonly PaperPoint[], planResults: readonly PlanResult[] = []): GraphItem[] {
  const results = new Map(planResults.map(result => [result.locator, result]))
  const items: Omit<GraphItem, 'key'>[] = []
  points.forEach((point, index) => {
    const result = results.get(point.locator)
    if (!result || result.kind === 'uncertain' || items.length >= maxGraphItems) return
    const kind = result.kind
    const problemId = kind === 'create' || kind === 'local' ? result.problemId : undefined
    items.push({
      locator: point.locator, label: cleanLabel(point.locatorLabel, point.locator), kind, form: point.form,
      target: result.target, problemId, status: problemStatus(kind, problemId, undefined, result.publicationStage),
      source: kind === 'external' && result.target ? externalSource(point.disposition, result.target) : undefined,
      publicProblem: hasPublicProblem(result), pointNumber: index + 1,
    })
  })
  const keys = uniqueKeys(items.map(item => item.locator))
  return items.map((item, index) => ({ ...item, key: keys[index] }))
}

// Child key → parent key for derived items whose source item is in the set.
// A link that would close a cycle is dropped, so every chain ends at a root.
export function graphParents(items: readonly GraphItem[]): Map<string, string> {
  const byLocator = new Map<string, string>()
  for (const item of items) if (!byLocator.has(item.locator)) byLocator.set(item.locator, item.key)
  const parents = new Map<string, string>()
  for (const item of items) {
    if (item.kind !== 'derived' || !item.target) continue
    const parent = byLocator.get(item.target)
    if (!parent || parent === item.key) continue
    let cursor: string | undefined = parent
    let cycle = false
    while (cursor !== undefined) {
      if (cursor === item.key) { cycle = true; break }
      cursor = parents.get(cursor)
    }
    if (!cycle) parents.set(item.key, parent)
  }
  return parents
}

// The selected node, its ancestors, descendants and sibling corollaries.
export function derivationChain(items: readonly GraphItem[], key: string, parents = graphParents(items)): Set<string> {
  const chain = new Set<string>()
  if (!items.some(item => item.key === key)) return chain
  chain.add(key)
  for (let cursor = parents.get(key); cursor !== undefined && !chain.has(cursor); cursor = parents.get(cursor)) chain.add(cursor)
  const parent = parents.get(key)
  const children = new Map<string, string[]>()
  for (const [child, from] of parents) children.set(from, [...(children.get(from) ?? []), child])
  if (parent) for (const sibling of children.get(parent) ?? []) chain.add(sibling)
  const pending = [key]
  while (pending.length) {
    for (const child of children.get(pending.pop()!) ?? []) {
      if (chain.has(child)) continue
      chain.add(child)
      pending.push(child)
    }
  }
  return chain
}

// Items of one kind. Derived items keep their source chain as context nodes.
export function filterGraph(items: readonly GraphItem[], filter: GraphFilter): { items: GraphItem[]; context: Set<string> } {
  if (filter === 'all') return { items: [...items], context: new Set() }
  const selected = new Set(items.filter(item => item.kind === filter).map(item => item.key))
  const context = new Set<string>()
  if (filter === 'derived') {
    const parents = graphParents(items)
    for (const key of selected) {
      for (let cursor = parents.get(key); cursor !== undefined && !selected.has(cursor) && !context.has(cursor); cursor = parents.get(cursor)) {
        context.add(cursor)
      }
    }
  }
  return { items: items.filter(item => selected.has(item.key) || context.has(item.key)), context }
}

export type GraphAction =
  | { type: 'problem'; problemId: string }
  | { type: 'external'; url: string }
  | { type: 'point'; number: number }
  | { type: 'round' }

// The one click that opens an item's evidence.
export function graphAction(item: GraphItem, hasRound: boolean): GraphAction | null {
  if ((item.kind === 'create' || item.kind === 'local') && item.publicProblem && item.problemId) {
    return { type: 'problem', problemId: item.problemId }
  }
  if (item.kind === 'external' && item.target && /^https:\/\/[^\s]+$/i.test(item.target)) return { type: 'external', url: item.target }
  if (item.pointNumber) return { type: 'point', number: item.pointNumber }
  return hasRound ? { type: 'round' } : null
}

// Shorten a label to a width budget: CJK and full-width characters count twice.
export function shortLabel(text: string, budget = 11): string {
  const characters = Array.from(text.replace(/\s+/g, ' ').trim())
  let width = 0
  let result = ''
  for (const [index, character] of characters.entries()) {
    const weight = /[ᄀ-ᅟ⺀-꓏가-힣豈-﫿︰-﹏＀-｠￠-￦]/u.test(character) ? 2 : 1
    if (width + weight > budget) return result.trimEnd() + (index < characters.length ? '…' : '')
    width += weight
    result += character
  }
  return result
}

// Geometry in a square viewBox centred on the work, angles clockwise from twelve o'clock.
export const graphView = { half: 380, core: 58, ring: 74, inner: 168, innerOnly: 214, outer: 262, ticks: 356 } as const

export type GraphPoint = { x: number; y: number }
export type GraphNode = GraphPoint & {
  key: string
  item: GraphItem
  angle: number
  ring: 'inner' | 'outer'
  radius: number
  context: boolean
  children: number
  label?: GraphPoint & { text: string; rotate: number; anchor: 'start' | 'end' }
}
export type GraphLink = { key: string; from: string; to: string; kind: 'spoke' | 'derived'; d: string }
export type GraphSector = { kind: GraphKind; count: number; start: number; end: number; d: string; label: GraphPoint & { anchor: 'start' | 'middle' | 'end' } }
export type GraphLayout = {
  mode: 'orbit' | 'cluster'
  nodes: GraphNode[]
  links: GraphLink[]
  sectors: GraphSector[]
  orbits: number[]
  parents: Map<string, string>
}

const round = (value: number) => Math.round(value * 100) / 100

export function polar(radius: number, angle: number): GraphPoint {
  return { x: round(radius * Math.sin(angle)), y: round(-radius * Math.cos(angle)) }
}

function unit(from: GraphPoint, to: GraphPoint) {
  const dx = to.x - from.x
  const dy = to.y - from.y
  const length = Math.hypot(dx, dy) || 1
  return { x: dx / length, y: dy / length }
}

// A quadratic arc from one node to another that stops at both node rims.
function curve(from: GraphPoint & { radius: number }, control: GraphPoint, to: GraphPoint & { radius: number }) {
  const start = unit(from, control)
  const end = unit(control, to)
  const a = { x: round(from.x + start.x * (from.radius + 2)), y: round(from.y + start.y * (from.radius + 2)) }
  const b = { x: round(to.x - end.x * (to.radius + 5)), y: round(to.y - end.y * (to.radius + 5)) }
  return `M${a.x} ${a.y}Q${round(control.x)} ${round(control.y)} ${b.x} ${b.y}`
}

function shortestTurn(from: number, to: number) {
  let delta = (to - from) % (Math.PI * 2)
  if (delta > Math.PI) delta -= Math.PI * 2
  if (delta < -Math.PI) delta += Math.PI * 2
  return delta
}

export function arcPath(radius: number, start: number, end: number): string {
  const a = polar(radius, start)
  const b = polar(radius, end)
  const large = end - start > Math.PI ? 1 : 0
  return `M${a.x} ${a.y}A${radius} ${radius} 0 ${large} 1 ${b.x} ${b.y}`
}

function labelFor(node: GraphPoint & { angle: number; radius: number }, distance: number, text: string) {
  const at = polar(distance, node.angle)
  // Text runs outward along the ray; on the left half it is flipped to stay upright.
  const degrees = node.angle * 180 / Math.PI - 90
  const flipped = node.angle > Math.PI + 1e-9 && node.angle < Math.PI * 2 - 1e-9
  return { ...at, text, rotate: round(flipped ? degrees + 180 : degrees), anchor: flipped ? 'end' as const : 'start' as const }
}

function nodeRadius(item: GraphItem, context: boolean, cluster: number | undefined) {
  if (cluster !== undefined) return cluster
  if (context) return 7
  return item.kind === 'derived' ? 8 : 11
}

// Up to 28 nodes: every node has its own angle. A root sits on the inner orbit
// in the middle of a sector that also holds its corollaries on the outer orbit,
// so a corollary stays beside the item it follows from and no two labels share a ray.
function orbitLayout(items: GraphItem[], context: Set<string>, parents: Map<string, string>): GraphLayout {
  const descendants = new Map<string, GraphItem[]>()
  const rootOf = (key: string) => {
    let cursor = key
    for (let parent = parents.get(cursor); parent !== undefined; parent = parents.get(cursor)) cursor = parent
    return cursor
  }
  const roots: GraphItem[] = []
  for (const item of items) {
    const root = rootOf(item.key)
    if (root === item.key) roots.push(item)
    else descendants.set(root, [...(descendants.get(root) ?? []), item])
  }
  const hasOuter = roots.length < items.length
  const innerRadius = hasOuter ? graphView.inner : graphView.innerOnly
  const step = Math.PI * 2 / Math.max(items.length, 1)
  const childCount = new Map<string, number>()
  for (const parent of parents.values()) childCount.set(parent, (childCount.get(parent) ?? 0) + 1)
  const nodes: GraphNode[] = []
  let slot = 0
  for (const root of roots) {
    const group = descendants.get(root.key) ?? []
    const middle = Math.floor(group.length / 2)
    const order = [...group.slice(0, middle), root, ...group.slice(middle)]
    for (const item of order) {
      const angle = slot * step
      const outer = item !== root
      const radius = nodeRadius(item, context.has(item.key), undefined)
      const at = polar(outer ? graphView.outer : innerRadius, angle)
      const node: GraphNode = { ...at, key: item.key, item, angle, ring: outer ? 'outer' : 'inner', radius,
        context: context.has(item.key), children: childCount.get(item.key) ?? 0 }
      node.label = labelFor({ ...node }, (outer ? graphView.outer : innerRadius) + radius + 8, shortLabel(item.label))
      nodes.push(node)
      slot += 1
    }
  }
  const byKey = new Map(nodes.map(node => [node.key, node]))
  const links: GraphLink[] = []
  for (const node of nodes) {
    if (node.ring !== 'inner') continue
    const start = polar(graphView.ring + 10, node.angle)
    const end = polar((hasOuter ? graphView.inner : graphView.innerOnly) - node.radius - 3, node.angle)
    links.push({ key: 'spoke:' + node.key, from: '', to: node.key, kind: 'spoke', d: `M${start.x} ${start.y}L${end.x} ${end.y}` })
  }
  for (const [child, parent] of parents) {
    const from = byKey.get(parent)
    const to = byKey.get(child)
    if (!from || !to) continue
    const turn = shortestTurn(from.angle, to.angle)
    const both = from.ring === 'outer'
    const control = polar(both ? graphView.outer + 46 : (innerRadius + graphView.outer) / 2 * 1.06, from.angle + turn / 2)
    links.push({ key: 'derived:' + child, from: parent, to: child, kind: 'derived', d: curve(from, control, to) })
  }
  return { mode: 'orbit', nodes, links, sectors: [], orbits: hasOuter ? [innerRadius, graphView.outer] : [innerRadius], parents }
}

const clusterInner = 128
const clusterOuter = 300

// More than 28 nodes: each kind takes one sector, filled ring by ring in source
// order. Node labels give way to sector labels; the inspector names each node.
function clusterLayout(items: GraphItem[], context: Set<string>, parents: Map<string, string>): GraphLayout {
  const groups = graphKinds.map(kind => ({ kind, items: items.filter(item => item.kind === kind) })).filter(group => group.items.length)
  const gap = groups.length > 1 ? 0.07 : 0
  const minimum = 0.12
  const shares = groups.map(group => Math.max(group.items.length / items.length, minimum))
  const scale = (Math.PI * 2 - gap * groups.length) / shares.reduce((sum, share) => sum + share, 0)
  const childCount = new Map<string, number>()
  for (const parent of parents.values()) childCount.set(parent, (childCount.get(parent) ?? 0) + 1)
  const nodes: GraphNode[] = []
  const sectors: GraphSector[] = []
  let cursor = gap / 2
  groups.forEach((group, index) => {
    const start = cursor
    const end = start + shares[index] * scale
    cursor = end + gap
    const width = end - start
    // Widest spacing whose rings hold the group; at the tightest spacing the
    // outermost ring takes any remainder.
    const ringsFor = (spacing: number) => {
      const fits: number[] = []
      let capacity = 0
      for (let radius = clusterInner; radius <= clusterOuter && capacity < group.items.length; radius += spacing) {
        const fit = Math.max(1, Math.floor(width * radius / spacing))
        fits.push(fit)
        capacity += fit
      }
      return { fits, capacity }
    }
    let spacing = 24
    let rings = ringsFor(spacing)
    while (rings.capacity < group.items.length && spacing > 9) {
      spacing -= 1
      rings = ringsFor(spacing)
    }
    const radius = Math.max(3, Math.min(7, round(spacing * 0.3)))
    let placed = 0
    rings.fits.forEach((fit, ring) => {
      const remaining = group.items.length - placed
      const count = ring === rings.fits.length - 1 ? remaining : Math.min(fit, remaining)
      const orbit = clusterInner + ring * spacing
      for (let i = 0; i < count; i += 1) {
        const item = group.items[placed + i]
        const angle = start + (i + 0.5) * width / count
        nodes.push({ ...polar(orbit, angle), key: item.key, item, angle, ring: ring === 0 ? 'inner' : 'outer', radius,
          context: context.has(item.key), children: childCount.get(item.key) ?? 0 })
      }
      placed += count
    })
    const middle = (start + end) / 2
    const at = polar(clusterOuter + 30, middle)
    const anchor = Math.abs(Math.sin(middle)) < 0.2 ? 'middle' : Math.sin(middle) > 0 ? 'start' : 'end'
    sectors.push({ kind: group.kind, count: group.items.filter(item => !context.has(item.key)).length, start, end,
      d: arcPath(graphView.ring + 30, start, end), label: { ...at, anchor } })
  })
  nodes.sort((left, right) => left.angle - right.angle || Math.hypot(left.x, left.y) - Math.hypot(right.x, right.y))
  const byKey = new Map(nodes.map(node => [node.key, node]))
  const links: GraphLink[] = []
  for (const [child, parent] of parents) {
    const from = byKey.get(parent)
    const to = byKey.get(child)
    if (!from || !to) continue
    // Bundle long derivations through the space around the core.
    const control = { x: (from.x + to.x) * 0.3, y: (from.y + to.y) * 0.3 }
    links.push({ key: 'derived:' + child, from: parent, to: child, kind: 'derived', d: curve(from, control, to) })
  }
  return { mode: 'cluster', nodes, links, sectors, orbits: [clusterInner, clusterOuter], parents }
}

export function layoutKnowledgeGraph(items: readonly GraphItem[], context: Set<string> = new Set()): GraphLayout {
  const shown = items.slice(0, maxGraphItems)
  const parents = graphParents(shown)
  return shown.length <= orbitLimit ? orbitLayout(shown, context, parents) : clusterLayout(shown, context, parents)
}

// 72 graduations every 5°, longer every 30°, as one path.
export function tickPath(radius = graphView.ticks): string {
  const parts: string[] = []
  for (let index = 0; index < 72; index += 1) {
    const angle = index * Math.PI / 36
    const length = index % 6 === 0 ? 12 : index % 2 === 0 ? 7 : 4
    const a = polar(radius, angle)
    const b = polar(radius + length, angle)
    parts.push(`M${a.x} ${a.y}L${b.x} ${b.y}`)
  }
  return parts.join('')
}
