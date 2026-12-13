import assert from 'node:assert/strict'
import test from 'node:test'
import { validProblemId, type TagOption } from './problems.ts'
import {
  getLogicSpectrumDomains,
  selectPopulatedRealms,
  layoutLogicSpectrum,
  nextDomainIndex,
  type AssayVerdictMode,
} from './logicSpectrumModel.ts'

const subjectKeys = ['quantum-physics', 'number-theory', 'mathematical-physics', 'combinatorics-algebra', 'analysis-information']
const locales = ['en', 'zh']
const verdicts = ['proved', 'disproved', 'rejected'] as const satisfies readonly AssayVerdictMode[]
const bannedCopy = /it['’]s not|revolutionary|赋能|革命性/i

function subject(key: string, problemCount?: number): TagOption {
  return { key, problemCount, category: 'subject', en: key, zh: '学科 ' + key }
}

test('the story atlas requires a matching subject with a positive finite count', () => {
  const unavailable: TagOption[] = [
    subject('physics', 0), subject('quantum-information'), subject('analysis', -1),
    subject('topology', Infinity), subject('algebra', NaN),
    { ...subject('number-theory', 400), category: 'collection' },
  ]
  for (const tags of [[], unavailable, [...unavailable, subject('astronomy', 2)]]) {
    assert.deepEqual(selectPopulatedRealms('en', tags), [])
  }
})

test('a realm uses the first populated subject for live nodes regardless of counts or tag order', () => {
  const tags = [subject('physics', 70), subject('quantum-information', 0), subject('bell-nonlocality', 6),
    subject('statistical-mechanics', 13), subject('number-theory', 8)]
  const realms = selectPopulatedRealms('zh', tags)
  assert.deepEqual(realms.map(({ key, primary }) => [key, primary.key, primary.problemCount]), [
    ['quantum-physics', 'bell-nonlocality', 6],
    ['number-theory', 'number-theory', 8],
    ['mathematical-physics', 'statistical-mechanics', 13],
  ])
  assert.deepEqual(realms[0].subjects.map(tag => tag.key), ['bell-nonlocality', 'physics'])
  assert.deepEqual(selectPopulatedRealms('en', [...tags, subject('linear-algebra', 3), subject('probability', 2)])
    .map(realm => realm.key), subjectKeys)
})

for (const locale of locales) {
  test(`${locale}: five subjects have localized claims, frozen Lean targets and complete assay receipts`, () => {
    const domains = getLogicSpectrumDomains(locale)
    assert.deepEqual(domains.map(domain => domain.key), subjectKeys)
    const localizedText = locale === 'zh' ? /\p{Script=Han}/u : /[A-Za-z]/

    for (const domain of domains) {
      const { assays, title, sourceKind, informalClaim, blindSpot } = domain
      assert.ok(domain.sources.length && domain.sources.every(validProblemId))
      assert.deepEqual(Object.keys(assays), verdicts)
      assert.equal(new Set(verdicts.map(verdict => assays[verdict].receipt)).size, 3)
      assert.equal(new Set(verdicts.map(verdict => assays[verdict].proofLean)).size, 3)
      for (const verdict of verdicts) {
        assert.equal(assays[verdict].verdict, verdict)
        assert.match(assays[verdict].targetLean, /\bdef Target : Prop :=/)
        assert.doesNotMatch(assays[verdict].targetLean, /\bsorry\b/)
      }
      assert.match(assays.proved.proofLean, /theorem assay : Target :=/)
      assert.match(assays.disproved.proofLean, /theorem assay : ¬ Target :=/)
      assert.doesNotMatch(assays.proved.proofLean + assays.disproved.proofLean, /\bsorry\b/)
      assert.match(assays.rejected.proofLean, /\bsorry\b/)
      assert.equal(assays.rejected.targetLean, assays.proved.targetLean)
      assert.notEqual(assays.disproved.targetLean, assays.proved.targetLean)

      const prose = [
        title, sourceKind, informalClaim, blindSpot,
        ...verdicts.map(verdict => assays[verdict].receipt),
        ...domain.graph.nodes.map(node => node.label),
      ]
      for (const field of prose) {
        assert.ok(field.trim())
        assert.match(field, localizedText)
        assert.doesNotMatch(field, bannedCopy)
        const contrast = field.lastIndexOf('而是')
        if (contrast >= 0) assert.doesNotMatch(field.slice(0, contrast), /不是/)
      }
    }
  })

  test(`${locale}: each specimen has four directed SVG curves within the 360 × 220 viewBox`, () => {
    for (const { graph } of getLogicSpectrumDomains(locale)) {
      assert.deepEqual(graph.viewBox, { width: 360, height: 220 })
      const inBounds = ({ x, y }: { x: number; y: number }) => {
        assert.ok(0 <= x && x <= graph.viewBox.width)
        assert.ok(0 <= y && y <= graph.viewBox.height)
      }
      const nodes = new Map(graph.nodes.map(({ id, x, y }) => [id, { x, y }]))
      assert.equal(graph.nodes.length, 5)
      assert.equal(nodes.size, 5)
      for (const point of nodes.values()) inBounds(point)
      assert.deepEqual(graph.edges.map(({ kind, from, to }) => [kind, from, to]), [
        ['create', 'work', 'create'],
        ['local', 'work', 'local'],
        ['external', 'work', 'external'],
        ['derived', 'create', 'derived'],
      ])
      for (const { from, to, start, control, end, path } of graph.edges) {
        assert.deepEqual(start, nodes.get(from))
        assert.deepEqual(end, nodes.get(to))
        inBounds(control)
        assert.equal(path, `M ${start.x} ${start.y} Q ${control.x} ${control.y} ${end.x} ${end.y}`)
      }
    }
  })
}

test('each teaching example pairs its invariant with the intended obstruction or witness', () => {
  const examples = Object.fromEntries(getLogicSpectrumDomains('en').map(domain => [domain.key, domain.assays]))
  const check = (key: string, invariant: string, alternative: string, witness: string) => {
    const { proved, disproved } = examples[key]
    const compact = (source: string) => source.replace(/\s+/g, ' ')
    assert.ok(compact(proved.targetLean).includes(invariant), key)
    assert.ok(compact(disproved.targetLean).includes(alternative), key)
    assert.ok(compact(disproved.proofLean).includes(witness), key)
  }
  check('quantum-physics', 'a*d = 0 ∧ b*c = 0', 'a*d = 1 ∧ b*c = 1', 'h 1 1 1 1')
  check('number-theory', '((2*k+1)*(2*k+1) - 1) % 8 = 0', 'n = a*b → a = 1 ∨ b = 1', '(h 9 rfl).2 3 3')
  check('mathematical-physics', 'M ≤ 2*N ∧ (M - n₁) % 2 = 0', 'a = x ∧ b = y ∧ c = z', 'h 1 0 1 0 2 0')
  check('combinatorics-algebra', '2 * edges = v * d → (v * d) % 2 = 0', '∃ edges : Nat, 2 * edges = 15 * 5', 'omega')
  check('analysis-information', 's*s ≤ 2*(a*a + b*b)', '2*(a*a + b*b) ≤ s*s', 'h (-1) 3 2')
})

test('translation preserves frozen Lean bytes and directed geometry', () => {
  const english = getLogicSpectrumDomains('en')
  const chinese = getLogicSpectrumDomains('zh')
  assert.deepEqual(getLogicSpectrumDomains('fr'), english)
  for (const [index, domain] of english.entries()) {
    const translation = chinese[index]
    assert.notEqual(translation.title, domain.title)
    for (const verdict of verdicts) {
      assert.equal(translation.assays[verdict].targetLean, domain.assays[verdict].targetLean)
      assert.equal(translation.assays[verdict].proofLean, domain.assays[verdict].proofLean)
    }
    assert.deepEqual(translation.graph.edges, domain.graph.edges)
    const positions = (graph: typeof domain.graph) => graph.nodes.map(({ id, x, y }) => ({ id, x, y }))
    assert.deepEqual(positions(translation.graph), positions(domain.graph))
  }
})

test('layout is deterministic and callers get independent geometry', () => {
  const labels = { work: 'Work', create: 'New', local: 'Local', external: 'External', derived: 'Derived' }
  const first = layoutLogicSpectrum(labels)
  const second = layoutLogicSpectrum(labels)
  assert.deepEqual(first, second)
  first.edges[0].control.x = 0
  first.nodes[0].x = first.nodes[1].x
  assert.deepEqual(layoutLogicSpectrum(labels), second)
})

test('roving tab index follows both arrows, wraps and jumps to the ends', () => {
  assert.equal(nextDomainIndex(0, 'ArrowRight', 5), 1)
  assert.equal(nextDomainIndex(4, 'ArrowRight', 5), 0)
  assert.equal(nextDomainIndex(4, 'ArrowLeft', 5), 3)
  assert.equal(nextDomainIndex(0, 'ArrowLeft', 5), 4)
  assert.equal(nextDomainIndex(3, 'Home', 5), 0)
  assert.equal(nextDomainIndex(1, 'End', 5), 4)
  assert.equal(nextDomainIndex(0, 'ArrowLeft', 1), 0)
  assert.equal(nextDomainIndex(0, 'ArrowRight', 1), 0)
  assert.equal(nextDomainIndex(0, 'ArrowRight', 0), null)
  for (const key of ['Tab', 'Enter', 'ArrowUp', 'ArrowDown', 'Escape']) {
    assert.equal(nextDomainIndex(0, key, 5), null)
  }
})
