import type { GraphKind } from './knowledgeEdges.ts'
import type { Locale } from './locale.ts'
import { isActiveSubject, type TagOption } from './problems.ts'

// The first populated subject in each realm drives the live list and catalog link.
const realmSubjects = {
  'quantum-physics': ['quantum-information', 'quantum-information-theory', 'bell-nonlocality',
    'entanglement-concentration', 'linear-optics', 'quantum-physics', 'physics'],
  'number-theory': ['number-theory', 'analytic-number-theory', 'algebraic-number-theory', 'additive-number-theory', 'arithmetic'],
  'mathematical-physics': ['mathematical-physics', 'statistical-mechanics', 'integrable-systems', 'hamiltonian-systems', 'hamiltonian-dynamics'],
  'combinatorics-algebra': ['graph-theory', 'combinatorics', 'enumerative-combinatorics', 'group-theory',
    'algebra', 'linear-algebra', 'lie-algebras', 'spectral-graph-theory'],
  'analysis-information': ['analysis', 'real-analysis', 'functional-analysis', 'topology', 'probability',
    'probability-theory', 'information-theory', 'convex-optimization'],
}

export type AssayVerdictMode = 'proved' | 'disproved' | 'rejected'
export type LogicEdgeKind = GraphKind
export type LogicDomainKey = keyof typeof realmSubjects

type Point = Readonly<{ x: number; y: number }>
type NodeId = 'work' | LogicEdgeKind

export const logicSpectrumViewBox = { width: 360, height: 220 } as const

const nodePositions = {
  work: { x: 76, y: 110 },
  create: { x: 195, y: 43 },
  local: { x: 242, y: 108 },
  external: { x: 190, y: 174 },
  derived: { x: 306, y: 47 },
} as const satisfies Record<NodeId, Point>

const directedEdges: readonly Readonly<{
  kind: LogicEdgeKind
  from: NodeId
  to: NodeId
  control: Point
}>[] = [
  { kind: 'create', from: 'work', to: 'create', control: { x: 120, y: 44 } },
  { kind: 'local', from: 'work', to: 'local', control: { x: 160, y: 128 } },
  { kind: 'external', from: 'work', to: 'external', control: { x: 117, y: 175 } },
  { kind: 'derived', from: 'create', to: 'derived', control: { x: 249, y: 20 } },
]

type NodeLabels = Readonly<Record<NodeId, string>>

export function layoutLogicSpectrum(labels: NodeLabels) {
  const ids: readonly NodeId[] = ['work', 'create', 'local', 'external', 'derived']
  const nodes = ids.map(id => ({ id, label: labels[id], ...nodePositions[id] }))
  const edges = directedEdges.map(({ kind, from, to, control }) => {
    const start = nodePositions[from]
    const end = nodePositions[to]
    return {
      kind, from, to, start: { ...start }, control: { ...control }, end: { ...end },
      path: `M ${start.x} ${start.y} Q ${control.x} ${control.y} ${end.x} ${end.y}`,
    }
  })
  return { viewBox: { ...logicSpectrumViewBox }, nodes, edges }
}

type LeanExample = Readonly<{ targetLean: string; proofLean: string }>
type DomainCopy = Readonly<{
  title: string
  sourceKind: string
  informalClaim: string
  blindSpot: string
  proved: string
  disproved: string
  nodeLabels: NodeLabels
}>
type Specimen = Readonly<{
  sources: readonly string[]
  proved: LeanExample
  disproved: LeanExample
  en: DomainCopy
  zh: DomainCopy
}>

// Each verdict shows a frozen variant of the claim. The rejected submission reuses
// the proved target byte for byte while leaving its proof unfinished.
const specimens = {
  'quantum-physics': {
    sources: ['L4H-20261212-020925-6A24-LocalUnitaryEquivalenceToTheGeneralizedBellBasis',
      'L4H-20261212-090805-9AA0-ChoiTraceCriterionForMatchedFiniteInstruments'],
    proved: {
      targetLean: `def Target : Prop :=
  ∀ a b c d : Int,
    ¬ (a*c = 1 ∧ a*d = 0 ∧
       b*c = 0 ∧ b*d = 1)`,
      proofLean: `theorem assay : Target := by
  rintro a b c d ⟨hac, had, _, hbd⟩
  have h : a*c*(b*d) = a*d*(b*c) := by
    ac_rfl
  rw [hac, hbd, had] at h
  omega`,
    },
    disproved: {
      targetLean: `def Target : Prop :=
  ∀ a b c d : Int,
    ¬ (a*c = 1 ∧ a*d = 1 ∧
       b*c = 1 ∧ b*d = 1)`,
      proofLean: `theorem assay : ¬ Target := by
  intro h
  exact h 1 1 1 1 ⟨rfl, rfl, rfl, rfl⟩`,
    },
    en: {
      title: 'Quantum Physics & Quantum Information',
      sourceKind: 'Bell states',
      informalClaim: 'Can two independent qubits produce the Bell amplitudes (1, 0, 0, 1)?',
      blindSpot: 'Superposition alone cannot tell us. In this unnormalized integer model, a product has amplitudes (ac, ad, bc, bd). Its diagonal products agree.',
      proved: 'The Bell array has diagonal products 1 and 0. No integer factors can produce it.',
      disproved: 'Four ones factor with a = b = c = d = 1. After normalization this is the separable state |+⟩ ⊗ |+⟩.',
      nodeLabels: { work: 'Quantum states', create: 'Entanglement criterion', local: 'Bell nonlocality', external: 'Tensor products', derived: 'Separability test' },
    },
    zh: {
      title: '量子物理与量子信息',
      sourceKind: 'Bell 态',
      informalClaim: '两个独立的量子比特能组成振幅为 (1, 0, 0, 1) 的 Bell 态吗？',
      blindSpot: '仅凭叠加看不出纠缠。在这个未归一化的整数模型中，乘积态的振幅为 (ac, ad, bc, bd)，两条对角线上的乘积必然相等。',
      proved: 'Bell 态的两条对角线乘积分别为 1 和 0，因此不存在这样的整数分解。',
      disproved: '四个振幅全为 1 时，取 a = b = c = d = 1 即可分解。归一化后得到可分态 |+⟩ ⊗ |+⟩。',
      nodeLabels: { work: '量子态文献', create: '纠缠判据', local: 'Bell 非局域性', external: '张量积与算子', derived: '可分态推论' },
    },
  },
  'number-theory': {
    sources: ['L4H-20261212-063052-92FE-ReciprocalSigmaPositiveThresholdCommonMinimum'],
    proved: {
      targetLean: `def Target : Prop :=
  ∀ k : Nat,
    ((2*k+1)*(2*k+1) - 1) % 8 = 0`,
      proofLean: `theorem assay : Target := by
  intro k
  induction k with
  | zero => decide
  | succ k ih =>
    simp only [Nat.mul_add, Nat.add_mul,
      Nat.mul_one, Nat.one_mul] at *
    omega`,
    },
    disproved: {
      targetLean: `def Target : Prop :=
  ∀ n : Nat, n*n % 8 = 1 →
    1 < n ∧ ∀ a b : Nat, n = a*b →
      a = 1 ∨ b = 1`,
      proofLean: `theorem assay : ¬ Target := by
  intro h
  have factor := (h 9 rfl).2 3 3 rfl
  omega`,
    },
    en: {
      title: 'Number Theory & Arithmetic',
      sourceKind: 'Quadratic residues',
      informalClaim: 'Every odd natural number has square congruent to 1 modulo 8. Can this detect primes?',
      blindSpot: 'A remainder captures just part of the arithmetic. Primality requires ruling out every nontrivial factorization.',
      proved: 'Successive odd squares differ by 8(k + 1). Starting at 1, the remainder stays 1.',
      disproved: '9² = 81 leaves remainder 1, yet 9 = 3 × 3 is composite.',
      nodeLabels: { work: 'Divisor sums', create: 'Odd squares', local: 'Congruences', external: 'Modular arithmetic', derived: 'Residue test' },
    },
    zh: {
      title: '数论与算术结构',
      sourceKind: '二次剩余',
      informalClaim: '奇数的平方除以 8 都余 1。凭这个余数能判定素数吗？',
      blindSpot: '同余只保留部分算术信息。要判定一个大于 1 的自然数为素数，还得排除所有非平凡分解。',
      proved: '相邻奇数的平方相差 8(k + 1)。从 1 开始归纳，余数始终为 1。',
      disproved: '9² = 81 除以 8 余 1，但 9 = 3 × 3 是合数。',
      nodeLabels: { work: '约数和文献', create: '奇数平方', local: '同余关系', external: '模运算引理', derived: '余数判据' },
    },
  },
  'mathematical-physics': {
    sources: ['L4H-20261212-041632-8C6E-EvninFiniteBosonicSectorLargestEigenvalue'],
    proved: {
      targetLean: `def Target : Prop :=
  ∀ n₀ n₁ n₂ N M : Nat,
    n₀ + n₁ + n₂ = N →
    n₁ + 2*n₂ = M →
    M ≤ 2*N ∧ (M - n₁) % 2 = 0`,
      proofLean: `theorem assay : Target := by
  intro n₀ n₁ n₂ N M particles momentum
  omega`,
    },
    disproved: {
      targetLean: `def Target : Prop :=
  ∀ a b c x y z : Nat,
    a + b + c = x + y + z →
    b + 2*c = y + 2*z →
    a = x ∧ b = y ∧ c = z`,
      proofLean: `theorem assay : ¬ Target := by
  intro h
  have same := h 1 0 1 0 2 0 rfl rfl
  omega`,
    },
    en: {
      title: 'Mathematical & Statistical Physics',
      sourceKind: 'Bosonic sectors',
      informalClaim: 'How much does fixing particle number N and momentum M tell us about a bosonic state?',
      blindSpot: 'Each particle occupies a mode of momentum 0, 1 or 2. A bound on the sector can leave several occupation patterns possible.',
      proved: 'M ≤ 2N, with equality when every particle occupies mode 2. M and n₁ have the same parity.',
      disproved: 'Both (1, 0, 1) and (0, 2, 0) have N = M = 2. The two conserved quantities leave a choice.',
      nodeLabels: { work: 'Boson spectra', create: 'Momentum bound', local: 'Conserved modes', external: 'Integer parity', derived: 'Sector parity' },
    },
    zh: {
      title: '数学物理与统计力学',
      sourceKind: '玻色子扇区',
      informalClaim: '固定粒子数 N 与总动量 M，能确定玻色子的占据态吗？',
      blindSpot: '三个模式的单粒子动量分别为 0、1、2。守恒量限定了扇区，同一扇区仍可能容纳不同的占据态。',
      proved: 'M ≤ 2N，全部粒子占据模式 2 时取等号。M 与 n₁ 同奇偶。',
      disproved: '(1, 0, 1) 与 (0, 2, 0) 都满足 N = M = 2。两条守恒律无法唯一确定占据态。',
      nodeLabels: { work: '玻色谱文献', create: '动量上界', local: '守恒量', external: '整数奇偶性', derived: '扇区奇偶约束' },
    },
  },
  'combinatorics-algebra': {
    sources: ['L4H-20261212-065236-93CE-DesarguesDegreeFiveCayleyHostObstruction'],
    proved: {
      targetLean: `def Target : Prop :=
  ∀ v d edges : Nat,
    2 * edges = v * d → (v * d) % 2 = 0`,
      proofLean: `theorem assay : Target := by
  intro v d edges handshake
  omega`,
    },
    disproved: {
      targetLean: `def Target : Prop :=
  ∃ edges : Nat, 2 * edges = 15 * 5`,
      proofLean: `theorem assay : ¬ Target := by
  rintro ⟨edges, handshake⟩
  omega`,
    },
    en: {
      title: 'Combinatorics, Graphs & Symmetry',
      sourceKind: 'Regular graphs',
      informalClaim: 'Can a graph on 15 vertices have exactly five neighbours at every vertex?',
      blindSpot: 'Each edge contributes twice to the degree sum. Even a highly symmetric Cayley graph must satisfy this counting law.',
      proved: 'The handshake equation forces vd to be even. At least one of the vertex count and the degree is even.',
      disproved: 'A degree sum of 75 would require 37½ edges. No natural number satisfies the equation.',
      nodeLabels: { work: 'Cayley hosts', create: 'Degree parity', local: 'Regular graphs', external: 'Handshake lemma', derived: 'Odd order bound' },
    },
    zh: {
      title: '组合、图论与代数对称',
      sourceKind: '正则图',
      informalClaim: '一个有 15 个顶点的图，能让每个顶点恰好有 5 个邻点吗？',
      blindSpot: '每条边在度数之和中恰好计两次。即使是高度对称的凯莱图，也必须满足这条计数规律。',
      proved: '由握手等式可知 vd 为偶数。顶点数和度数中至少有一个是偶数。',
      disproved: '度数之和为 75 就需要 37.5 条边，没有自然数能满足这个等式。',
      nodeLabels: { work: '凯莱宿主图', create: '度数奇偶性', local: '正则图', external: '握手引理', derived: '奇数阶限制' },
    },
  },
  'analysis-information': {
    sources: ['L4H-20261212-023728-6AF4-BalancedEndpointsMinimizeConfigurationalEntropy'],
    proved: {
      targetLean: `def Target : Prop :=
  ∀ a b s : Int, a + b = s →
    s*s ≤ 2*(a*a + b*b)`,
      proofLean: `theorem assay : Target := by
  intro a b s h
  subst s
  have sq : 0 ≤ (a-b)*(a-b) := by
    by_cases t : 0 ≤ a-b
    · exact Int.mul_nonneg t t
    · exact Int.mul_nonneg_of_nonpos_of_nonpos
        (by omega) (by omega)
  rw [Int.sub_mul, Int.mul_sub,
    Int.mul_sub, Int.mul_comm b a] at sq
  rw [Int.add_mul, Int.mul_add,
    Int.mul_add, Int.mul_comm b a]
  omega`,
    },
    disproved: {
      targetLean: `def Target : Prop :=
  ∀ a b s : Int, a + b = s →
    2*(a*a + b*b) ≤ s*s`,
      proofLean: `theorem assay : ¬ Target := by
  intro h
  have bound := h (-1) 3 2 rfl
  omega`,
    },
    en: {
      title: 'Analysis, Geometry & Information',
      sourceKind: 'Collision energy',
      informalClaim: 'With a fixed total weight, how small can the sum of two squares be?',
      blindSpot: 'Equal weights minimize collision energy. For probabilities this maximizes Rényi-2 entropy. The quadratic bound also covers signed integers.',
      proved: 'The gap is (a − b)². It vanishes exactly when a = b.',
      disproved: 'Reversing the bound fails for a = −1 and b = 3. The proposed inequality would require 20 ≤ 4.',
      nodeLabels: { work: 'Entropy study', create: 'Convex bound', local: 'Collision energy', external: 'Nonnegative squares', derived: 'Balanced weights' },
    },
    zh: {
      title: '分析、几何与熵信息',
      sourceKind: '碰撞能量',
      informalClaim: '总权重固定时，两个权重的平方和最小能到多少？',
      blindSpot: '权重均分时碰撞能量最小。对概率分布，这意味着二阶 Rényi 熵最大。平方和下界也适用于带符号的整数。',
      proved: '右边减去左边恰好是 (a − b)²。仅当 a = b 时取等号。',
      disproved: '反向不等式在 a = −1、b = 3 时变为 20 ≤ 4，反例成立。',
      nodeLabels: { work: '构型熵文献', create: '凸性下界', local: '碰撞能量', external: '平方非负性', derived: '权重均分' },
    },
  },
} satisfies Record<LogicDomainKey, Specimen>

const domainKeys = Object.keys(specimens) as LogicDomainKey[]

export type LogicAssayReceipt = LeanExample & Readonly<{ verdict: AssayVerdictMode; receipt: string }>
export type LogicSpectrumDomain = Pick<DomainCopy, 'title' | 'sourceKind' | 'informalClaim' | 'blindSpot'> & Readonly<{
  key: LogicDomainKey
  sources: readonly string[]
  assays: Readonly<Record<AssayVerdictMode, LogicAssayReceipt>>
  graph: ReturnType<typeof layoutLogicSpectrum>
}>

function localizedDomain(key: LogicDomainKey, language: 'en' | 'zh'): LogicSpectrumDomain {
  const { proved, disproved, [language]: copy } = specimens[key]
  return {
    key,
    sources: specimens[key].sources,
    title: copy.title,
    sourceKind: copy.sourceKind,
    informalClaim: copy.informalClaim,
    blindSpot: copy.blindSpot,
    assays: {
      proved: { ...proved, verdict: 'proved', receipt: copy.proved },
      disproved: { ...disproved, verdict: 'disproved', receipt: copy.disproved },
      rejected: {
        verdict: 'rejected',
        targetLean: proved.targetLean,
        proofLean: 'theorem assay : Target := by\n  sorry',
        receipt: language === 'zh'
          ? '证明仍依赖 Lean 的 sorryAx 公理，验收拒绝。冻结的 Target.lean 保持原样，命题尚未由此次提交判定。'
          : 'The assay rejected the proof because it depends on Lean’s sorryAx axiom. The frozen Target.lean remains intact and this submission has no verdict on the claim.',
      },
    },
    graph: layoutLogicSpectrum(copy.nodeLabels),
  }
}

export function getLogicSpectrumDomains(locale: Locale): readonly LogicSpectrumDomain[] {
  const language = locale === 'zh' ? 'zh' : 'en'
  return domainKeys.map(key => localizedDomain(key, language))
}

export function selectPopulatedRealms(locale: Locale, tags: readonly TagOption[]) {
  const active = new Map(tags.filter(isActiveSubject).map(tag => [tag.key, tag]))
  return getLogicSpectrumDomains(locale).flatMap(domain => {
    const subjects = realmSubjects[domain.key].flatMap(key => active.get(key) ?? [])
    return subjects.length ? [{ ...domain, subjects, primary: subjects[0] }] : []
  })
}

export function nextDomainIndex(current: number, key: string, total: number): number | null {
  if (total <= 0) return null
  switch (key) {
    case 'ArrowRight': return (current + 1) % total
    case 'ArrowLeft': return (current + total - 1) % total
    case 'Home': return 0
    case 'End': return total - 1
    default: return null
  }
}
