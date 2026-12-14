import assert from 'node:assert/strict'
import test from 'node:test'
import en from './messages/en/knowledgeEdges.json' with { type: 'json' }
import zh from './messages/zh/knowledgeEdges.json' with { type: 'json' }
import { edgeArcs, edgeParts, edgeSummaryText, edgeTotal } from './knowledgeEdges.ts'
import type { PaperPoint, PlanResult, TopologyEdge } from './papers.ts'
import {
  countGraphItems, derivationChain, filterGraph, graphAction,
  graphParents, graphView, itemsFromPaper, itemsFromTopology, itemsFromWorkProblems, layoutKnowledgeGraph, maxGraphItems,
  orbitLimit, shortLabel, workGraph, type GraphItem,
} from './workKnowledgeGraphModel.ts'

const edge = (locator: string, kind: TopologyEdge['kind'], fields: Partial<TopologyEdge> = {}): TopologyEdge =>
  ({ locator, form: 'proved-in-source', kind, ...fields })

// A 14-item zero-new-problem charting: 10 external anchors, 4 corollaries of Thm 1 and Thm 2.
const zeroNew = [
  ...Array.from({ length: 10 }, (_, i) => edge('Thm ' + (i + 1), 'external', { target: 'https://mathlib.example/thm' + (i + 1) })),
  edge('Cor 1', 'derived', { target: 'Thm 1' }), edge('Cor 2', 'derived', { target: 'Thm 1' }),
  edge('Cor 3', 'derived', { target: 'Thm 2' }), edge('Cor 4', 'derived', { target: 'Cor 3' }),
]

test('edge counts total the four kinds and list the nonzero kinds largest first', () => {
  const counts = countGraphItems(itemsFromTopology(zeroNew))
  assert.deepEqual(counts, { create: 0, local: 0, external: 10, derived: 4 })
  assert.equal(edgeTotal(counts), 14)
  assert.equal(edgeTotal(undefined), 0)
  assert.deepEqual(edgeParts(counts), [['external', 10], ['derived', 4]])
  assert.deepEqual(edgeParts({ create: 2, local: 2, external: 1, derived: 0 }), [['create', 2], ['local', 2], ['external', 1]])
})

test('the edge summary names each kind with its count in both languages', () => {
  const counts = { create: 0, local: 0, external: 10, derived: 4 }
  assert.equal(edgeSummaryText(counts, 'zh', zh), '核定 14 条知识关系：10 条外部关联 · 4 条主从推导边')
  assert.equal(edgeSummaryText(counts, 'en', en), '14 verified knowledge edges: 10 external links · 4 derivation edges')
  assert.equal(edgeSummaryText({ create: 1, local: 0, external: 0, derived: 0 }, 'en', en), '1 verified knowledge edge: 1 new open node')
  assert.equal(edgeSummaryText({ create: 0, local: 0, external: 0, derived: 0 }, 'zh', zh), zh.edgeNone)
})

test('the core ring splits the circle in proportion to the counts', () => {
  const arcs = edgeArcs({ create: 1, local: 0, external: 3, derived: 0 }, 0.1)
  assert.deepEqual(arcs.map(arc => arc.kind), ['create', 'external'])
  const usable = Math.PI * 2 - 0.2
  assert.ok(Math.abs(arcs[0].end - arcs[0].start - usable / 4) < 1e-9)
  assert.ok(Math.abs(arcs[1].end - arcs[1].start - usable * 3 / 4) < 1e-9)
  assert.ok(Math.abs(arcs[1].end + 0.05 - Math.PI * 2) < 1e-9)
  assert.deepEqual(edgeArcs({ create: 0, local: 0, external: 0, derived: 0 }), [])
  const [whole] = edgeArcs({ create: 0, local: 5, external: 0, derived: 0 })
  assert.deepEqual([whole.start, whole.end], [0, Math.PI * 2])
})

test('topology edges keep public problem status and mark unready new problems as in admission', () => {
  const items = itemsFromTopology([
    edge('Thm 1', 'create', { problemId: 'L4H-A', problemStatus: 'proved', locatorLabel: ' Theorem 1 ' }),
    edge('Thm 2', 'create', { publicationStage: 'provisioning' }),
    edge('Thm 3', 'local', { problemId: 'L4H-B', problemStatus: 'disproved' }),
    edge('Thm 3', 'local', { problemId: 'L4H-C' }),
    edge('Lem 1', 'external', { target: 'Mathlib.Foo', problemId: 'ignored' }),
  ])
  assert.deepEqual(items.map(item => [item.key, item.label, item.status, item.publicProblem, item.problemId]), [
    ['Thm 1', 'Theorem 1', 'proved', true, 'L4H-A'],
    ['Thm 2', 'Thm 2', 'admission', false, undefined],
    ['Thm 3', 'Thm 3', 'disproved', true, 'L4H-B'],
    ['Thm 3#2', 'Thm 3', 'unknown', true, 'L4H-C'],
    ['Lem 1', 'Lem 1', undefined, false, undefined],
  ])
  assert.equal(itemsFromTopology(Array.from({ length: 230 }, (_, i) => edge('P' + i, 'external'))).length, maxGraphItems)
})

test('failed or removed problems stay distinct from admission and never open an unpublished problem', () => {
  for (const stage of ['failed', 'preparation-failed', 'deleted'] as const) {
    const locator = 'Page 5, Section 6, rooted gluing formula'
    const [work] = itemsFromTopology([edge(locator, 'create', { publicationStage: stage })])
    const [round] = itemsFromPaper([{ locator, form: 'proved-in-source', quote: 'q', statement: 's' }], [
      { locator, kind: 'create', publicationStage: stage, problemId: 'L4H-9C66' },
    ])
    assert.equal(work.status, stage)
    assert.equal(round.status, stage)
    assert.deepEqual(graphAction(work, true), { type: 'round' })
    assert.deepEqual(graphAction(round, false), { type: 'point', number: 1 })
  }
  const [unavailable] = itemsFromTopology([edge('Lost receipt', 'create')])
  assert.equal(unavailable.status, 'unknown')
  assert.equal(graphAction(unavailable, false), null)
})

test('a round contributes only executed, decided items in inventory order', () => {
  const point = (locator: string): PaperPoint => ({ locator, quote: 'q', statement: 's', form: 'conjecture' })
  const points = ['A', 'B', 'C', 'D', 'E'].map(point)
  const results: PlanResult[] = [
    { locator: 'E', kind: 'derived', target: 'A' },
    { locator: 'A', kind: 'create', problemId: 'L4H-A', publicationStage: 'ready' },
    { locator: 'B', kind: 'create', problemId: 'L4H-B', publicationStage: 'queued' },
    { locator: 'C', kind: 'uncertain' },
  ]
  const items = itemsFromPaper(points, results)
  assert.deepEqual(items.map(item => [item.key, item.kind, item.pointNumber, item.status, item.publicProblem]), [
    ['A', 'create', 1, 'unknown', true],
    ['B', 'create', 2, 'admission', false],
    ['E', 'derived', 5, undefined, false],
  ])
  assert.deepEqual(itemsFromPaper(points), [])
})

test('work and round graphs distinguish citations, old source links and named declarations without changing targets', () => {
  const lean = 'https://github.com/leanprover-community/mathlib4/blob/900ec6ff98a3e6cd0511f378495b8fc8023bd06c/Archive/ZagierTwoSquares.lean#L136-L148'
  const paper = 'https://arxiv.org/pdf/2104.09406v1#page=2'
  const edges = [
    edge('A', 'external', { target: lean, externalEvidence: 'lean', leanDeclaration: 'Fermat.sum_two_squares' }),
    edge('B', 'external', { target: lean, externalEvidence: 'legacy-lean' }),
    edge('C', 'external', { target: paper, externalEvidence: 'reference' }),
    edge('D', 'external', { target: paper }),
  ]
  const points = edges.map(({ locator, form, ...link }) => ({
    locator, form, statement: 's', quote: 'q', disposition: { ...link, reason: 'r', searchEvidence: 'e' },
  }))
  const results = edges.map(({ locator, kind, target }) => ({ locator, kind, target }))
  for (const items of [itemsFromTopology(edges), itemsFromPaper(points, results.toReversed())]) {
    assert.deepEqual(items.map(item => item.source), [
      { type: 'lean', declaration: 'Fermat.sum_two_squares' }, { type: 'legacy-lean' },
      { type: 'reference' }, { type: 'unknown' },
    ])
    assert.deepEqual(items.map(item => graphAction(item, false)), edges.map(({ target }) => ({ type: 'external', url: target })))
  }
  const [mismatch] = itemsFromPaper(points, [{ locator: 'A', kind: 'external', target: paper }])
  assert.deepEqual(mismatch.source, { type: 'unknown' })
  assert.deepEqual(graphAction(mismatch, false), { type: 'external', url: paper })
})

test('the work graph and share attribution come only from the charted round', () => {
  const work = {
    id: 'work', title: 'Work', sourceUrl: null, identityConfirmed: true, roundCount: 2,
    problemCounts: { proved: 1, unproved: 0, disproved: 0, unknown: 0 },
    latestRoundId: 'B', contributor: 'second-submitter', addressedCommentCount: 3,
  }
  const problems = [{ problemId: 'L4H-A', title: 'First', status: 'proved' as const, locator: null, sourceUrl: null }]
  const topology = { roundId: 'A', status: 'completed', edges: zeroNew }
  const charted = workGraph({ work, problems, topology: { ...topology, contributor: 'first-submitter', addressedCommentCount: 1 } })
  assert.equal(charted.roundId, 'A')
  assert.equal(charted.contributor, 'first-submitter')
  assert.equal(charted.corrections, 1)
  const anonymous = workGraph({ work, problems, topology })
  assert.equal(anonymous.roundId, 'A')
  assert.equal(anonymous.contributor, undefined)
  assert.equal(anonymous.corrections, 0)
  for (const empty of [undefined, { ...topology, contributor: 'first-submitter', edges: [] }]) {
    const uncharted = workGraph({ work, problems, topology: empty })
    assert.equal(uncharted.roundId, undefined)
    assert.equal(uncharted.contributor, undefined)
    assert.equal(uncharted.corrections, 0)
    assert.equal(uncharted.items[0].problemId, 'L4H-A')
  }
})

test('catalog problems that cite a work become linked site nodes', () => {
  const items = itemsFromWorkProblems([
    { problemId: 'L4H-A', title: 'First', status: 'unproved', locator: 'Thm 2', sourceUrl: null },
    { problemId: 'L4H-B', title: 'Second', status: 'proved', locator: null, sourceUrl: null },
  ])
  assert.deepEqual(items.map(item => [item.key, item.label, item.kind, item.status, item.publicProblem]), [
    ['L4H-A', 'Thm 2', 'local', 'unproved', true],
    ['L4H-B', 'Second', 'local', 'proved', true],
  ])
})

test('derivations link to their source, ignore unknown or self targets and never close a cycle', () => {
  const items = itemsFromTopology([
    edge('A', 'external'), edge('B', 'derived', { target: 'A' }), edge('C', 'derived', { target: 'B' }),
    edge('D', 'derived', { target: 'E' }), edge('E', 'derived', { target: 'D' }),
    edge('F', 'derived', { target: 'F' }), edge('G', 'derived', { target: 'missing' }),
  ])
  assert.deepEqual([...graphParents(items)], [['B', 'A'], ['C', 'B'], ['D', 'E']])
})

test('a selected node highlights its ancestors, descendants and sibling corollaries only', () => {
  const items = itemsFromTopology(zeroNew)
  assert.deepEqual([...derivationChain(items, 'Cor 3')].sort(), ['Cor 3', 'Cor 4', 'Thm 2'])
  assert.deepEqual([...derivationChain(items, 'Cor 1')].sort(), ['Cor 1', 'Cor 2', 'Thm 1'])
  assert.deepEqual([...derivationChain(items, 'Thm 1')].sort(), ['Cor 1', 'Cor 2', 'Thm 1'])
  assert.deepEqual([...derivationChain(items, 'Thm 5')], ['Thm 5'])
  assert.equal(derivationChain(items, 'absent').size, 0)
})

test('filters keep one kind, and derived corollaries keep their source chain as context', () => {
  const items = itemsFromTopology(zeroNew)
  const derived = filterGraph(items, 'derived')
  assert.deepEqual(derived.items.map(item => item.key), ['Thm 1', 'Thm 2', 'Cor 1', 'Cor 2', 'Cor 3', 'Cor 4'])
  assert.deepEqual([...derived.context].sort(), ['Thm 1', 'Thm 2'])
  const external = filterGraph(items, 'external')
  assert.equal(external.items.length, 10)
  assert.equal(external.context.size, 0)
  assert.equal(filterGraph(items, 'create').items.length, 0)
  assert.equal(filterGraph(items, 'all').items.length, 14)
})

test('each node opens its public problem, an HTTPS theorem, its inventory item or the round', () => {
  const base: GraphItem = { key: 'k', locator: 'k', label: 'k', kind: 'create', publicProblem: true, problemId: 'L4H-A' }
  assert.deepEqual(graphAction(base, true), { type: 'problem', problemId: 'L4H-A' })
  assert.deepEqual(graphAction({ ...base, publicProblem: false, pointNumber: 3 }, true), { type: 'point', number: 3 })
  assert.deepEqual(graphAction({ ...base, publicProblem: false }, true), { type: 'round' })
  assert.equal(graphAction({ ...base, publicProblem: false }, false), null)
  const external: GraphItem = { ...base, kind: 'external', publicProblem: false, problemId: undefined }
  assert.deepEqual(graphAction({ ...external, target: 'https://mathlib.example/a' }, false), { type: 'external', url: 'https://mathlib.example/a' })
  assert.equal(graphAction({ ...external, target: 'javascript:alert(1)' }, false), null)
  assert.equal(graphAction({ ...external, target: 'http://insecure.example' }, false), null)
})

test('labels fit a width budget in which CJK characters count twice', () => {
  assert.equal(shortLabel('Theorem 1.2'), 'Theorem 1.2')
  assert.equal(shortLabel('Proposition 12.4 (ii)'), 'Proposition…')
  assert.equal(shortLabel('定理 3.1 主结论'), '定理 3.1 主…')
  assert.equal(shortLabel('  Lemma\n 4  '), 'Lemma 4')
})

const within = (value: number) => Math.abs(value) <= graphView.half

test('up to 28 nodes orbit with distinct angles, corollaries beside their source and upright labels', () => {
  const items = itemsFromTopology(zeroNew)
  const layout = layoutKnowledgeGraph(items)
  assert.deepEqual(layoutKnowledgeGraph(items), layout)
  assert.equal(layout.mode, 'orbit')
  assert.equal(layout.nodes.length, 14)
  assert.equal(new Set(layout.nodes.map(node => node.angle)).size, 14)
  const byKey = new Map(layout.nodes.map(node => [node.key, node]))
  for (const node of layout.nodes) {
    const distance = Math.hypot(node.x, node.y)
    assert.ok(Math.abs(distance - (node.ring === 'inner' ? graphView.inner : graphView.outer)) < 0.1, node.key)
    assert.ok(within(node.x) && within(node.y))
    assert.ok(node.label)
    const leftHalf = node.angle > Math.PI && node.angle < Math.PI * 2
    assert.equal(node.label.anchor, leftHalf ? 'end' : 'start', node.key)
  }
  assert.deepEqual(layout.nodes.filter(node => node.ring === 'outer').map(node => node.key).sort(), ['Cor 1', 'Cor 2', 'Cor 3', 'Cor 4'])
  const step = Math.PI * 2 / 14
  // Thm 1's two corollaries take the slots on either side of it.
  for (const key of ['Cor 1', 'Cor 2']) {
    assert.ok(Math.abs(Math.abs(byKey.get(key)!.angle - byKey.get('Thm 1')!.angle) - step) < 1e-6, key)
  }
  assert.deepEqual(layout.links.filter(link => link.kind === 'derived').map(link => [link.from, link.to]),
    [['Thm 1', 'Cor 1'], ['Thm 1', 'Cor 2'], ['Thm 2', 'Cor 3'], ['Cor 3', 'Cor 4']])
  assert.equal(layout.links.filter(link => link.kind === 'spoke').length, 10)
  assert.ok(layout.links.every(link => /^M[-\d.]+ [-\d.]+[LQ]/.test(link.d)))
})

test('a single node sits at twelve o’clock on the wider orbit used when no corollaries exist', () => {
  const layout = layoutKnowledgeGraph(itemsFromTopology([edge('Thm 1', 'external')]))
  const [node] = layout.nodes
  assert.deepEqual([node.x, node.y, node.angle], [0, -graphView.innerOnly, 0])
  assert.deepEqual(layout.orbits, [graphView.innerOnly])
})

test('more than 28 nodes cluster by kind without overlapping, up to 200 nodes', () => {
  const kinds = ['create', 'local', 'external', 'derived'] as const
  const many = Array.from({ length: 240 }, (_, i) => edge('P' + i, kinds[i % 7 === 0 ? 0 : i % 3 === 0 ? 1 : i % 2 ? 2 : 3],
    i % 2 === 0 && i % 3 !== 0 && i % 7 !== 0 ? { target: 'P' + (i - 1) } : {}))
  const items = itemsFromTopology(many)
  const layout = layoutKnowledgeGraph(items)
  assert.equal(layout.mode, 'cluster')
  assert.equal(layout.nodes.length, maxGraphItems)
  assert.deepEqual(layout.sectors.map(sector => sector.kind), [...kinds])
  assert.equal(layout.sectors.reduce((sum, sector) => sum + sector.count, 0), maxGraphItems)
  for (let i = 0; i < layout.nodes.length; i += 1) {
    const a = layout.nodes[i]
    assert.ok(within(a.x) && within(a.y))
    assert.equal(a.label, undefined)
    for (let j = i + 1; j < layout.nodes.length; j += 1) {
      const b = layout.nodes[j]
      assert.ok(Math.hypot(a.x - b.x, a.y - b.y) >= a.radius + b.radius, a.key + ' overlaps ' + b.key)
    }
  }
  const sector = new Map(layout.sectors.map(s => [s.kind, s]))
  for (const node of layout.nodes) {
    const { start, end } = sector.get(node.item.kind)!
    assert.ok(node.angle >= start && node.angle <= end, node.key)
  }
  assert.ok(layout.nodes.every((node, i) => i === 0 || node.angle >= layout.nodes[i - 1].angle))
})

test('a 29th node switches from labelled orbits to kind sectors', () => {
  const at = (count: number) => layoutKnowledgeGraph(itemsFromTopology(
    Array.from({ length: count }, (_, i) => edge('P' + i, 'external'))))
  assert.equal(at(orbitLimit).mode, 'orbit')
  assert.equal(at(orbitLimit + 1).mode, 'cluster')
  const one = at(orbitLimit + 1)
  assert.equal(one.sectors.length, 1)
  assert.equal(one.sectors[0].count, orbitLimit + 1)
})
