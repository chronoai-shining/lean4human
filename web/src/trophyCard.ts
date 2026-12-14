import { outsideBoardCounts } from './leaderboard.ts'
import type { ProofHonors } from './account.ts'
import { canonicalSiteOrigin, canonicalSiteUrl } from './agentPrompt.ts'
import { contributorLinkAllowed, workShareAllowed } from './browserPolicy.ts'
import { contributorHref, validGitHubId, type Locale } from './locale.ts'
import { contributionHeading, inscriptionDate, literatureByline, shortSha, type Literature, type ProofInscription } from './problems.ts'

export { canonicalSiteUrl }

type Verdict = ProofInscription['verdict']

export interface ProblemTrophySubject {
  kind: 'problem'
  locale: Locale
  problemId: string
  title: string
  status: Verdict
  inscription: ProofInscription
  categoryLabel?: string
  literatureOriginText?: string
  canonicalUrl: string
}

export interface ContributorTrophySubject {
  kind: 'contributor'
  locale: Locale
  githubId: string
  login: string
  summary: {
    acceptedSolutions: number
    formalizations: number
    openResolutions: number
    otherSourceForms?: number
    uncategorized: number
    proved: number
    disproved: number
  }
  featured?: { problemId: string; title: string; verdict: Verdict }
  canonicalUrl: string
}

type KnowledgeEdges = { create: number; local: number; external: number; derived: number }
type NodeStatusCounts = { proved: number; disproved: number; unproved: number; unknown: number }

// A public paper work and the knowledge edges its accepted inventory charted.
// It carries no blind-review record and no GitHub or NyxID identity.
export interface PaperWorkTrophySubject {
  kind: 'paper_work'
  locale: Locale
  workId: string
  title: string
  identityConfirmed: boolean
  sourceUrl?: string | null
  edgeCounts: KnowledgeEdges
  problemCounts?: NodeStatusCounts
  contributorPseudonym?: string
  addressedCommentCount?: number
  canonicalUrl: string
}

export type TrophySubject = ProblemTrophySubject | ContributorTrophySubject | PaperWorkTrophySubject

const nonNegative = (value: unknown) => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : 0
const pseudonymPattern = /^[A-Za-z0-9_-]{8,128}$/

// Builds the share subject only for a public work with charted edges or public
// nodes. It copies the public fields one by one, so extra input never reaches the card.
export function buildPaperWorkTrophySubject(input: {
  locale: Locale
  workId: string
  title: string
  identityConfirmed: boolean
  sourceUrl?: string | null
  edgeCounts?: Partial<KnowledgeEdges> | null
  problemCounts?: Partial<NodeStatusCounts> | null
  contributor?: string | null
  addressedCommentCount?: number | null
  canonicalPath: string
  publicWork: boolean
  includesPrivateReview: boolean
}, origin = canonicalSiteOrigin): PaperWorkTrophySubject | null {
  const title = input.title.trim()
  const edgeCounts = {
    create: nonNegative(input.edgeCounts?.create), local: nonNegative(input.edgeCounts?.local),
    external: nonNegative(input.edgeCounts?.external), derived: nonNegative(input.edgeCounts?.derived),
  }
  const problemCounts = input.problemCounts ? {
    proved: nonNegative(input.problemCounts.proved), disproved: nonNegative(input.problemCounts.disproved),
    unproved: nonNegative(input.problemCounts.unproved), unknown: nonNegative(input.problemCounts.unknown),
  } : undefined
  const edges = edgeCounts.create + edgeCounts.local + edgeCounts.external + edgeCounts.derived
  const nodes = problemCounts ? problemCounts.proved + problemCounts.disproved + problemCounts.unproved + problemCounts.unknown : 0
  if (!title || !input.workId || !workShareAllowed(input.publicWork, edges + nodes > 0, input.includesPrivateReview)) return null
  const pseudonym = input.contributor?.trim()
  const corrections = nonNegative(input.addressedCommentCount)
  const sourceUrl = input.sourceUrl && /^https?:\/\//i.test(input.sourceUrl) ? input.sourceUrl : null
  return {
    kind: 'paper_work', locale: input.locale, workId: input.workId, title, identityConfirmed: input.identityConfirmed,
    sourceUrl, edgeCounts,
    ...(nodes > 0 ? { problemCounts } : {}),
    ...(pseudonym && pseudonymPattern.test(pseudonym) ? { contributorPseudonym: pseudonym } : {}),
    ...(corrections > 0 ? { addressedCommentCount: corrections } : {}),
    canonicalUrl: canonicalSiteUrl(input.canonicalPath, origin),
  }
}

// abc12345…90ef, the same short form for every surface.
export function shortPseudonym(value: string): string {
  return value.length <= 14 ? value : value.slice(0, 8) + '…' + value.slice(-4)
}

export function resolveProblemLiteratureOrigin({ locale, literature, source, references, copy }: {
  locale: Locale
  literature?: Literature
  source?: string | null
  references?: readonly { citation: string; locator?: string | null }[]
  copy: Record<string, string>
}): string | undefined {
  const origin = literature?.origin
  const byline = literatureByline(literature, locale, copy)
  const sourceText = source?.trim()
  if (!origin && sourceText) return byline && !sourceText.includes(byline) ? byline + ' — ' + sourceText : sourceText
  if (!origin && byline) return byline

  const reference = references?.[origin?.referenceIndex ?? 0]
  const citation = reference?.citation.trim()
  if (!citation || byline?.includes(citation)) return byline
  const locator = reference?.locator?.trim()
  const referenceText = locator ? citation + ' ' + locator : citation
  return byline ? byline + ' — ' + referenceText : referenceText
}

export function resolveFirstSolutionCategoryLabel({ literature, status, inscriptionProofSha, copy }: {
  literature?: Literature
  status: Verdict
  inscriptionProofSha: string
  copy: Record<string, string>
}): string | undefined {
  if (literature?.contribution?.proofSha === inscriptionProofSha) return contributionHeading(literature, status, copy)
}

export function buildAccountContributorSubject(
  proofs: ProofHonors, githubIdentity: { githubId: string; login: string } | null | undefined,
  locale: Locale, origin = canonicalSiteOrigin,
): ContributorTrophySubject | null {
  const { githubId, acceptedSolutions, formalizations, openResolutions, uncategorized, otherSourceForms, proved, disproved } = proofs
  if (proofs.linked !== true || githubId === undefined
      || !contributorLinkAllowed(validGitHubId(githubId), acceptedSolutions > 0)
      || githubIdentity?.githubId !== githubId) return null
  const login = githubIdentity.login.trim()
  if (!login) return null

  return {
    kind: 'contributor', locale, githubId, login,
    summary: { acceptedSolutions, formalizations, openResolutions, uncategorized, ...(otherSourceForms === undefined ? {} : { otherSourceForms }), proved, disproved },
    canonicalUrl: canonicalSiteUrl(contributorHref(locale, githubId), origin),
  }
}

const copy = {
  en: {
    proved: 'Proved', disproved: 'Disproved', attribution: 'Lean4Human first accepted solution',
    pending: 'Attribution pending', literature: 'Original literature', verified: 'Verified (UTC)',
    accepted: 'Accepted first solutions', open: 'Open resolutions', formalizations: 'Formalizations',
    otherSourceForms: 'Other forms', outsideBoards: 'Outside the two boards', uncategorized: 'Unclassified', distribution: 'Proved / disproved', featured: 'Featured solution',
    problemNote: 'Lean4Human records first acceptance here. Cite the original literature for prior work.',
    contributorNote: 'Counts cover Lean4Human first acceptances. Cite the original literature for prior work.',
    workNote: 'Lean4Human records verified links for this work. Cite the original work for its results or requirements.',
    edges: 'Verified knowledge edges', external: 'External links', derived: 'Derivation edges',
    local: 'Site node links', create: 'New proposition nodes', source: 'Source', sourceConfirmed: 'Confirmed source',
    sourcePending: 'Source pending confirmation', nodes: 'Proposition nodes', nodeProved: 'Lean proved',
    nodeDisproved: 'Lean disproved', nodeUnproved: 'Awaiting proof', nodeUnknown: 'Evidence pending',
    curator: 'Cartographer alias', corrections: 'Adopted public corrections',
  },
  zh: {
    proved: '已证明', disproved: '已否证', attribution: 'Lean4Human 本站首证归属',
    pending: '归属待确认', literature: '原文献出处', verified: '核验日期（UTC）',
    accepted: '采纳首解', open: '开放问题解决', formalizations: '原文形式化',
    otherSourceForms: '其他形式', outsideBoards: '双榜以外', uncategorized: '待归类', distribution: '已证 / 已否证', featured: '代表作',
    problemNote: 'Lean4Human 记录本站首次合入。已有学术成果请引用原文献。',
    contributorNote: '统计范围为 Lean4Human 采纳的首解。已有学术成果请引用原文献。',
    workNote: 'Lean4Human 记录这份作品中经核验的知识关系。引用结论或规约条款时，请注明原作。',
    edges: '核定知识关系', external: '外部关联', derived: '主从推导边',
    local: '站内节点连通', create: '新辟命题节点', source: '出处', sourceConfirmed: '出处已确认',
    sourcePending: '出处待确认', nodes: '命题节点', nodeProved: 'Lean 已证',
    nodeDisproved: 'Lean 已否证', nodeUnproved: '待证', nodeUnknown: '证据待查',
    curator: '作品测绘代号', corrections: '采纳公开纠错',
  },
}

const accent = { proved: '#6cd4a0', disproved: '#f59384', contributor: '#d4a24c' }
const palette = { background: '#0b0c0f', gold: '#d4a24c', lightGold: '#e7c278', text: '#f3ebda', muted: '#bfb5a2' }
// Knowledge-edge kinds, as on the local knowledge graph.
const edgeColors = { create: '#e7c278', local: '#6cd4a0', external: '#80b9fa', derived: '#c79a52' }
const brand = 'LEAN4HUMAN · VERIFIED TRUTH LEDGER'
const graphBrand = 'LEAN4HUMAN · VERIFIED KNOWLEDGE GRAPH'
const githubIdLabel = 'GitHub ID'

type CardField = { label: string; value: string; note?: string }
type ProblemCard = {
  kind: 'problem'
  problemId: string
  seal: string
  verdict: string
  categoryLabel?: string
  literature?: CardField
  attribution: CardField
  evidence: CardField[]
}
type ContributorCard = {
  kind: 'contributor'
  identity: CardField
  metrics: CardField[]
  featured?: { label: string; title: string; problemId: string; verdict: string; color: string }
}
type WorkMetric = CardField & { kind: keyof KnowledgeEdges; count: number; color: string }
type WorkCard = {
  kind: 'paper_work'
  workId: string
  source: CardField & { confirmed: boolean }
  total: CardField
  metrics: WorkMetric[]
  nodes?: CardField
  curator?: CardField
  corrections?: CardField
}

export interface TrophyCardModel {
  brand: string
  title: string
  titleMaxLines: number
  theme: typeof palette & { accent: string }
  canonicalUrl: string
  note: string
  content: ProblemCard | ContributorCard | WorkCard
}

// Order of the card's metric grid: anchors and derivations lead, new nodes close.
const workMetricOrder = ['external', 'derived', 'local', 'create'] as const

function workCard(subject: PaperWorkTrophySubject, labels: typeof copy.en): WorkCard {
  const metrics = workMetricOrder.map(kind => ({
    kind, label: labels[kind], count: subject.edgeCounts[kind], value: String(subject.edgeCounts[kind]), color: edgeColors[kind],
  }))
  const total = metrics.reduce((sum, metric) => sum + metric.count, 0)
  const nodeParts = subject.problemCounts
    ? ([['nodeProved', 'proved'], ['nodeDisproved', 'disproved'], ['nodeUnproved', 'unproved'], ['nodeUnknown', 'unknown']] as const)
      .filter(([, status]) => subject.problemCounts![status] > 0)
      .map(([label, status]) => labels[label] + ' ' + subject.problemCounts![status])
    : []
  const confirmed = subject.identityConfirmed
  return {
    kind: 'paper_work', workId: subject.workId,
    source: {
      label: labels.source, value: confirmed ? labels.sourceConfirmed : labels.sourcePending, confirmed,
      ...(subject.sourceUrl ? { note: subject.sourceUrl } : {}),
    },
    total: { label: labels.edges, value: String(total) },
    metrics,
    ...(nodeParts.length ? { nodes: { label: labels.nodes, value: nodeParts.join(' · ') } } : {}),
    ...(subject.contributorPseudonym ? { curator: { label: labels.curator, value: shortPseudonym(subject.contributorPseudonym) } } : {}),
    ...(subject.addressedCommentCount ? { corrections: { label: labels.corrections, value: String(subject.addressedCommentCount) } } : {}),
  }
}

export function problemSeal(problemId: string): string {
  return /^L4H-\d{8}-\d{6}-[0-9A-F]+(?=-|$)/.exec(problemId)?.[0] ?? problemId
}

export function buildTrophyCardModel(subject: TrophySubject): TrophyCardModel {
  const labels = subject.locale === 'zh' ? copy.zh : copy.en
  const shared = { brand, canonicalUrl: subject.canonicalUrl }
  if (subject.kind === 'paper_work') {
    return {
      brand: graphBrand, canonicalUrl: subject.canonicalUrl, title: subject.title, titleMaxLines: 2,
      note: labels.workNote, theme: { ...palette, accent: palette.gold }, content: workCard(subject, labels),
    }
  }
  if (subject.kind === 'problem') {
    const proof = subject.inscription
    const login = proof.author?.login.trim()
    const literature = subject.literatureOriginText?.trim()
    const evidence: CardField[] = [{ label: 'SHA', value: shortSha(proof.proofSha) }]
    if (proof.pullRequestNumber) evidence.push({ label: 'PR', value: '#' + proof.pullRequestNumber })
    if (proof.runId) {
      const attempt = proof.runAttempt ? ' / ' + proof.runAttempt : ''
      evidence.push({ label: 'CI Run', value: '#' + proof.runId + attempt })
    }
    evidence.push({ label: labels.verified, value: inscriptionDate(proof) })
    return {
      ...shared, title: subject.title, titleMaxLines: 3, note: labels.problemNote,
      theme: { ...palette, accent: accent[subject.status] },
      content: {
        kind: 'problem', problemId: subject.problemId, seal: problemSeal(subject.problemId),
        verdict: labels[subject.status], categoryLabel: subject.categoryLabel,
        literature: literature ? { label: labels.literature, value: literature } : undefined,
        attribution: { label: labels.attribution, value: login ? '@' + login : labels.pending },
        evidence,
      },
    }
  }

  const { acceptedSolutions, formalizations, openResolutions, proved, disproved } = subject.summary
  const featured = subject.featured
  return {
    ...shared, title: '@' + subject.login, titleMaxLines: 1, note: labels.contributorNote,
    theme: { ...palette, accent: accent.contributor },
    content: {
      kind: 'contributor', identity: { label: githubIdLabel, value: subject.githubId },
      metrics: [
        { label: labels.accepted, value: String(acceptedSolutions), note: outsideBoardCounts(subject.summary).map(([label, count]) => labels[label] + ' ' + count).join(' · ') },
        { label: labels.open, value: String(openResolutions) },
        { label: labels.formalizations, value: String(formalizations) },
        { label: labels.distribution, value: proved + ' / ' + disproved },
      ],
      featured: featured && {
        label: labels.featured, problemId: featured.problemId, title: featured.title,
        verdict: labels[featured.verdict], color: accent[featured.verdict],
      },
    },
  }
}

export function buildTrophyFilename(subject: TrophySubject): string {
  const id = subject.kind === 'problem' ? problemSeal(subject.problemId)
    : subject.kind === 'paper_work' ? subject.workId : subject.githubId
  const safeId = id.replace(/[^A-Za-z0-9_-]+/g, '-').slice(0, 100).replace(/^-+|-+$/g, '')
  const prefix = { problem: 'lean4human-', contributor: 'lean4human-contributor-', paper_work: 'lean4human-work-' }[subject.kind]
  return prefix + (safeId || 'unknown') + '.png'
}

function oneLine(text: string): string {
  return text.replace(/\s+/g, ' ').trim()
}

export function fieldText({ label, value, note }: CardField): string {
  return label + ' ' + value + (note ? ' (' + note + ')' : '')
}

function citationLines({ content, title, note }: TrophyCardModel): string[] {
  if (content.kind === 'problem') {
    return [
      [content.problemId, title, content.verdict, content.categoryLabel].filter(Boolean).join(' · '),
      fieldText(content.attribution),
      ...(content.literature ? [fieldText(content.literature)] : []),
      content.evidence.map(fieldText).join(' · '),
      note,
    ]
  }
  if (content.kind === 'paper_work') {
    const parts = content.metrics.filter(metric => metric.count > 0).map(({ label, value }) => label + ' ' + value).join(' · ')
    return [
      [title, 'WORK ' + content.workId].join(' · '),
      fieldText(content.source),
      fieldText({ ...content.total, ...(parts ? { note: parts } : {}) }),
      ...(content.nodes ? [fieldText(content.nodes)] : []),
      ...([content.curator, content.corrections].some(Boolean)
        ? [[content.curator, content.corrections].filter(field => field !== undefined).map(fieldText).join(' · ')] : []),
      note,
    ]
  }
  const { identity, metrics, featured } = content
  return [
    title + ' (' + identity.label + ': ' + identity.value + ')',
    metrics.map(fieldText).join(' · '),
    ...(featured ? [[featured.label, featured.title, featured.verdict, featured.problemId].join(' · ')] : []),
    note,
  ]
}

export function buildCitationText(subject: TrophySubject): string {
  return ['Lean4Human', ...citationLines(buildTrophyCardModel(subject)).map(oneLine), subject.canonicalUrl].join('\n')
}

export function buildGitHubReadmeSnippet(subject: TrophySubject): string {
  const lines = citationLines(buildTrophyCardModel(subject)).map(line =>
    oneLine(line).replace(/[\\`*_{}\[\]<>|~&]/g, '\\$&'))
  const permalink = subject.canonicalUrl.replace(/[\s<>]/g, character => encodeURIComponent(character))
  return ['> **Lean4Human**', '>', ...lines.map(line => '> ' + line + '  '), '> <' + permalink + '>'].join('\n')
}

const xShareBudget = 220

function xWeightedLength(text: string): number {
  let weight = 0
  // X assigns single weight to these code point ranges and double weight elsewhere.
  for (const character of text.normalize()) {
    const codePoint = character.codePointAt(0)!
    const singleWeight = codePoint <= 0x10ff || (codePoint >= 0x2000 && codePoint <= 0x200d)
      || (codePoint >= 0x2010 && codePoint <= 0x201f) || (codePoint >= 0x2032 && codePoint <= 0x2037)
    weight += singleWeight ? 1 : 2
  }
  return weight
}

export function buildVoluntaryXShareUrl(subject: TrophySubject): string {
  const { content, canonicalUrl, title } = buildTrophyCardModel(subject)
  const login = subject.kind === 'problem' ? subject.inscription.author?.login.trim()
    : subject.kind === 'contributor' ? subject.login.trim() : undefined
  const github = login ? 'GitHub: ' + login : undefined
  const text = content.kind === 'problem'
    ? ['Lean4Human', content.seal + ' (' + content.verdict + ')', github ?? content.attribution.value,
      content.literature?.value].filter(Boolean).join(' · ')
    : content.kind === 'paper_work'
      ? ['Lean4Human', title + ' (' + content.source.value + ')', fieldText(content.total)].join(' · ')
      : ['Lean4Human', github, fieldText(content.metrics[0])].filter(Boolean).join(' · ')
  const url = new URL('https://x.com/intent/tweet')
  url.searchParams.set('text', wrapTrophyText(text, xShareBudget, 1, xWeightedLength)[0] ?? '')
  url.searchParams.set('url', canonicalUrl)
  return url.href
}

function segmentGraphemes(text: string): string[] {
  if (typeof Intl !== 'undefined' && typeof Intl.Segmenter === 'function') {
    const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' })
    return Array.from(segmenter.segment(text), ({ segment }) => segment)
  }
  return Array.from(text)
}

export function wrapTrophyText(
  text: string, maxWidth: number, maxLines: number, measure: (text: string) => number,
): string[] {
  if (maxWidth <= 0 || maxLines <= 0) return []
  const lines: string[] = []
  const tokens = oneLine(text).matchAll(/\p{Script=Han}\p{Mark}*[，。！？；：、）】」』》]*|[^\s\p{Script=Han}]+| /gu)
  let line = ''
  let space = ''

  function nextLine() {
    lines.push(line)
    line = ''
    return lines.length < maxLines
  }

  function truncate() {
    if (measure('…') > maxWidth) return lines
    const last = lines.pop() ?? ''
    const parts = segmentGraphemes(last)
    while (measure(parts.join('').trimEnd() + '…') > maxWidth) parts.pop()
    lines.push(parts.join('').trimEnd() + '…')
    return lines
  }

  for (const [token] of tokens) {
    if (token === ' ') {
      space = line ? ' ' : ''
      continue
    }
    const candidate = line + space + token
    space = ''
    if (measure(candidate) <= maxWidth) {
      line = candidate
      continue
    }
    if (line && !nextLine()) return truncate()
    for (const segment of segmentGraphemes(token)) {
      if (measure(line + segment) > maxWidth) {
        if (!line || !nextLine()) return truncate()
        if (measure(segment) > maxWidth) return truncate()
      }
      line += segment
    }
  }
  if (line) lines.push(line)
  return lines
}
