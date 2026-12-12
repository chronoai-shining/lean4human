import type { EdgeCounts } from './papers.ts'

// The four directed edge kinds a paper inventory charts, and how surfaces count
// and name them. No runtime imports: eager pages (honors hall, story, account)
// use these without loading the paper module.

export const graphKinds = ['create', 'local', 'external', 'derived'] as const
export type GraphKind = typeof graphKinds[number]

export function emptyEdgeCounts(): EdgeCounts {
  return { create: 0, local: 0, external: 0, derived: 0 }
}

export function edgeTotal(counts?: Partial<EdgeCounts> | null): number {
  if (!counts) return 0
  return graphKinds.reduce((sum, kind) => sum + (counts[kind] ?? 0), 0)
}

// Counts a surface should show. Older API replicas omit them and a round with
// no confirmed edge has none to show; either way the surface keeps its item count.
export function shownEdges(counts?: EdgeCounts | null): EdgeCounts | undefined {
  return counts && edgeTotal(counts) > 0 ? counts : undefined
}

// Nonzero kinds, largest first; ties keep the canonical kind order.
export function edgeParts(counts: EdgeCounts): [GraphKind, number][] {
  return graphKinds.map(kind => [kind, counts[kind]] as [GraphKind, number])
    .filter(([, count]) => count > 0)
    .sort((left, right) => right[1] - left[1])
}

type Copy = Record<string, string>

function pluralKey(locale: string, count: number) {
  return new Intl.PluralRules(locale).select(count) === 'one' ? 'one' : 'other'
}

// One count with its plural template, e.g. edgeCount-external-other → "10 external links".
export function countText(copy: Copy, base: string, locale: string, count: number): string {
  const template = copy[base + '-' + pluralKey(locale, count)] ?? copy[base + '-other'] ?? '{count}'
  return template.replace('{count}', new Intl.NumberFormat(locale).format(count))
}

// "14 verified knowledge edges: 10 external links · 4 derivation edges"
export function edgeSummaryText(counts: EdgeCounts, locale: string, copy: Copy): string {
  const total = edgeTotal(counts)
  if (total === 0) return copy.edgeNone ?? ''
  const parts = edgeParts(counts).map(([kind, count]) => countText(copy, 'edgeCount-' + kind, locale, count))
  return countText(copy, 'edgeSummary', locale, total).replace('{parts}', parts.join(' · '))
}

// Proportional arcs for the four kinds, clockwise from twelve o'clock, in radians.
export function edgeArcs(counts: EdgeCounts, gap = 0.05): { kind: GraphKind; start: number; end: number }[] {
  const total = edgeTotal(counts)
  if (total === 0) return []
  const present = graphKinds.filter(kind => counts[kind] > 0)
  const spacing = present.length > 1 ? gap : 0
  const usable = Math.PI * 2 - spacing * present.length
  let cursor = spacing / 2
  return present.map(kind => {
    const start = cursor
    const end = start + usable * counts[kind] / total
    cursor = end + spacing
    return { kind, start, end }
  })
}
