import assert from 'node:assert/strict'
import test from 'node:test'
import type { ProofHonors } from './account.ts'
import type { Literature } from './problems.ts'
import {
  buildAccountContributorSubject, buildCitationText, buildGitHubReadmeSnippet, buildPaperWorkTrophySubject, buildTrophyCardModel,
  buildTrophyFilename, buildVoluntaryXShareUrl, canonicalSiteUrl, resolveFirstSolutionCategoryLabel,
  resolveProblemLiteratureOrigin, shortPseudonym, wrapTrophyText,
  type ContributorTrophySubject, type ProblemTrophySubject,
} from './trophyCard.ts'
import { waitForCardFonts } from './trophyCardPng.ts'

const problemId = 'L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo'
const proofSha = '0123456789abcdef0123456789abcdef01234567'
const repository = 'https://github.com/lean4human/' + problemId
const identity = { githubId: '1593871', login: 'kernel-checker' }
const problem: ProblemTrophySubject = {
  kind: 'problem', locale: 'en', problemId, title: 'A formal verification of the finite case', status: 'proved',
  inscription: {
    verdict: 'proved', proofSha, commitUrl: repository + '/commit/' + proofSha,
    pullRequestNumber: '42', pullRequestUrl: repository + '/pull/42',
    runId: '123456789', runAttempt: 2, runUrl: repository + '/actions/runs/123456789/attempts/2',
    author: identity, verifiedAt: '2026-12-08T00:30:00+08:00',
  },
  categoryLabel: 'Formalization', literatureOriginText: 'Proposed by Emmy Noether (1921)',
  canonicalUrl: 'https://lean4human.org/en/problems/' + problemId,
}

const summary = { acceptedSolutions: 5, formalizations: 1, openResolutions: 2, uncategorized: 2, proved: 3, disproved: 2 }
const contributor: ContributorTrophySubject = {
  kind: 'contributor', locale: 'en', ...identity, summary,
  canonicalUrl: 'https://lean4human.org/en/contributors/' + identity.githubId,
  featured: { problemId, title: problem.title, verdict: 'proved' },
}
const honors: ProofHonors = { linked: true, githubId: identity.githubId, verifiedPullRequests: 7, ...summary }

test('problem card retains original literature and the first accepted proof evidence', () => {
  const model = buildTrophyCardModel(problem)
  assert.equal(model.title, problem.title)
  assert.equal(model.canonicalUrl, problem.canonicalUrl)
  assert.equal(model.theme.background, '#0b0c0f')
  assert.equal(model.theme.accent, '#6cd4a0')
  assert.match(model.note, /Cite the original literature for prior work/)
  assert.deepEqual(model.content, {
    kind: 'problem', problemId, seal: 'L4H-20261202-120102-ABCD', verdict: 'Proved', categoryLabel: 'Formalization',
    literature: { label: 'Original literature', value: 'Proposed by Emmy Noether (1921)' },
    attribution: { label: 'Lean4Human first accepted solution', value: '@kernel-checker' },
    evidence: [
      { label: 'SHA', value: '0123456789ab' },
      { label: 'PR', value: '#42' },
      { label: 'CI Run', value: '#123456789 / 2' },
      { label: 'Verified (UTC)', value: '2026-12-07' },
    ],
  })
})

test('a named disproof has its own verdict and keeps the author', () => {
  const disproof: ProblemTrophySubject = {
    ...problem, locale: 'zh', status: 'disproved', categoryLabel: '开放问题解决',
    literatureOriginText: '埃米·诺特于 1921 年提出', inscription: { ...problem.inscription, verdict: 'disproved' },
  }
  const model = buildTrophyCardModel(disproof)
  assert.equal(model.theme.accent, '#f59384')
  assert.equal(model.content.kind, 'problem')
  assert.equal(model.content.verdict, '已否证')
  assert.equal(model.content.attribution.value, '@kernel-checker')
  const text = buildCitationText(disproof)
  assert.match(text, /已否证.*开放问题解决/)
  assert.match(text, /原文献出处 埃米·诺特于 1921 年提出/)
})

test('missing attribution and optional evidence produce honest English and Chinese copy', () => {
  const pending: ProblemTrophySubject = { ...problem, literatureOriginText: undefined, inscription: {
    ...problem.inscription, author: null, pullRequestNumber: null, pullRequestUrl: null, runId: null, runAttempt: null, runUrl: null,
  } }
  assert.match(buildCitationText(pending), /Attribution pending/)
  const chinese = buildCitationText({ ...pending, locale: 'zh' })
  assert.match(chinese, /归属待确认/)
  assert.doesNotMatch(chinese, /@|PR #|CI Run|原文献出处/)
  assert.match(chinese, /SHA 0123456789ab.*核验日期（UTC） 2026-12-07/)
})

test('literature origin combines the proposer byline with its referenced citation and locator', () => {
  const literature: Literature = { roles: [], origin: { proposers: ['Emmy Noether'], year: 1921, referenceIndex: 1 } }
  const input = {
    locale: 'en' as const, literature, source: 'Legacy source',
    copy: { proposedByYear: 'Proposed by {names} in {year}' },
  }
  const byline = 'Proposed by Emmy Noether in 1921'
  const references = [{ citation: 'Unrelated reference' }, { citation: ' Noether, Ideal Theory ', locator: ' § 2 ' }]
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references }), byline + ' — Noether, Ideal Theory § 2')
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references: [{ citation: 'Different reference' }] }), byline)
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references: [references[0], { citation: byline }] }), byline)
})

test('registered authors have their own credit when the proposition lacks a proposer', () => {
  const input = { locale: 'en' as const, copy: {
    originalAuthors: 'Original authors: {names}', sourcePublishedInYear: 'Source published in {year}',
    proposedByYear: 'Proposed by {names} in {year}',
  } }
  const literature: Literature = { roles: [], originalAuthors: ['Tong Niu', 'B. Lee'] }
  assert.equal(resolveProblemLiteratureOrigin({ ...input, literature, source: 'Section 5.2' }),
    'Original authors: Tong Niu and B. Lee — Section 5.2')
  literature.origin = { proposers: [], sourceYear: 2026, referenceIndex: 1 }
  assert.equal(resolveProblemLiteratureOrigin({ ...input, literature }),
    'Original authors: Tong Niu and B. Lee · Source published in 2026')
  literature.origin = { proposers: ['John Isbell'], year: 1957, referenceIndex: 0 }
  assert.equal(resolveProblemLiteratureOrigin({ ...input, literature }), 'Proposed by John Isbell in 1957')
})

test('literature origin falls back to a legacy source and then the first reference', () => {
  const input = { locale: 'en' as const, literature: { roles: [] }, copy: {} }
  const references = [{ citation: ' Noether, Ideal Theory ', locator: ' § 2 ' }, { citation: 'Another reference' }]
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references, source: ' Legacy source ' }), 'Legacy source')
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references, source: '  ' }), 'Noether, Ideal Theory § 2')
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references: [{ citation: ' Noether ', locator: null }] }), 'Noether')
  assert.equal(resolveProblemLiteratureOrigin({ ...input, references: [{ citation: ' ', locator: ' § 2 ' }] }), undefined)
  assert.equal(resolveProblemLiteratureOrigin({ ...input, source: null }), undefined)
})

test('first solution category requires the exact inscription SHA', () => {
  const literature: Literature = { roles: [], contribution: {
    kind: 'open-resolution', proofSha, referenceIndex: 0, explanation: 'Resolves the original question',
  } }
  const input = {
    status: 'proved' as const, inscriptionProofSha: proofSha,
    copy: { 'open-resolution-proved': 'Previously open problem resolved' },
  }
  assert.equal(resolveFirstSolutionCategoryLabel({ ...input, literature }), 'Previously open problem resolved')
  assert.equal(resolveFirstSolutionCategoryLabel({ ...input, literature, inscriptionProofSha: 'a'.repeat(40) }), undefined)
  assert.equal(resolveFirstSolutionCategoryLabel({ ...input, literature, inscriptionProofSha: proofSha.slice(0, 12) }), undefined)
  assert.equal(resolveFirstSolutionCategoryLabel({ ...input, literature: { roles: [] } }), undefined)
})

const length = (value: string) => Array.from(value).length

test('long English titles wrap at words and truncate within the problem model line limit', () => {
  const model = buildTrophyCardModel({ ...problem, title: 'A proof with very long English wording '.repeat(12) })
  assert.deepEqual(wrapTrophyText(model.title, 17, model.titleMaxLines, length), [
    'A proof with very', 'long English', 'wording A proof…',
  ])
})

test('long Chinese titles wrap at characters with no spaces required', () => {
  const model = buildTrophyCardModel({ ...problem, locale: 'zh', title: '数学形式化核验'.repeat(12) })
  assert.deepEqual(wrapTrophyText(model.title, 5, model.titleMaxLines, length), ['数学形式化', '核验数学形', '式化核验…'])
})

test('wrapping splits oversized words without breaking a composed grapheme', () => {
  assert.deepEqual(wrapTrophyText('Supercalifragilistic', 5, 2, length), ['Super', 'cali…'])
  assert.deepEqual(wrapTrophyText('e\u0301e\u0301e\u0301', 3, 1, length), ['e\u0301…'])
  assert.deepEqual(wrapTrophyText('exact width', 11, 1, length), ['exact width'])
  assert.deepEqual(wrapTrophyText('  \n ', 10, 2, length), [])
})

test('trophy cards load and preserve Unicode code points without Intl.Segmenter', async t => {
  const segmenter = Object.getOwnPropertyDescriptor(Intl, 'Segmenter')!
  Object.defineProperty(Intl, 'Segmenter', { value: undefined })
  t.after(() => Object.defineProperty(Intl, 'Segmenter', segmenter))
  const card = await import('./trophyCard.ts?without-segmenter')

  assert.deepEqual(card.wrapTrophyText('😀😀😀', 2, 1, length), ['😀…'])
  assert.equal(card.buildTrophyCardModel(problem).title, problem.title)
  const intent = new URL(card.buildVoluntaryXShareUrl({ ...problem, literatureOriginText: '😀 '.repeat(220) }))
  assert.match(intent.searchParams.get('text')!, /😀…$/u)
  assert.doesNotMatch(intent.searchParams.get('text')!, /\uFFFD/u)
})

test('contributor card has four metrics, uncategorized solutions and optional verified work', () => {
  const model = buildTrophyCardModel(contributor)
  assert.equal(model.theme.accent, '#d4a24c')
  assert.equal(model.title, '@kernel-checker')
  assert.deepEqual(model.content, {
    kind: 'contributor', identity: { label: 'GitHub ID', value: identity.githubId },
    metrics: [
      { label: 'Accepted first solutions', value: '5', note: 'Outside the two boards 2' },
      { label: 'Open resolutions', value: '2' },
      { label: 'Formalizations', value: '1' },
      { label: 'Proved / disproved', value: '3 / 2' },
    ],
    featured: { label: 'Featured solution', title: problem.title, problemId, verdict: 'Proved', color: '#6cd4a0' },
  })
  const withoutFeatured = { ...contributor, locale: 'zh', featured: undefined }
  const { content } = buildTrophyCardModel(withoutFeatured)
  assert.equal(content.kind, 'contributor')
  assert.equal(content.featured, undefined)
  assert.doesNotMatch(buildCitationText(withoutFeatured), /代表作/)
  assert.match(buildCitationText(withoutFeatured), /采纳首解 5 \(双榜以外 2\).*开放问题解决 2.*原文形式化 1.*已证 \/ 已否证 3 \/ 2/)
})

test('the contributor card separates explicitly classified other works from missing source forms', () => {
  const classified = { ...contributor, summary: { ...contributor.summary, otherSourceForms: 1 } }
  assert.match(buildCitationText(classified), /Other forms 1 · Unclassified 1/)
})

test('account trophy requires a current exact GitHub binding with public first solutions', () => {
  assert.equal(buildAccountContributorSubject({ ...honors, linked: false }, identity, 'en'), null)
  assert.equal(buildAccountContributorSubject({ ...honors, acceptedSolutions: 0 }, identity, 'en'), null)
  assert.equal(buildAccountContributorSubject({ ...honors, githubId: undefined }, identity, 'en'), null)
  assert.equal(buildAccountContributorSubject(honors, { ...identity, githubId: '901' }, 'en'), null)
  assert.equal(buildAccountContributorSubject(honors, { ...identity, login: ' \t ' }, 'en'), null)
  for (const absent of [null, undefined]) assert.equal(buildAccountContributorSubject(honors, absent, 'en'), null)
  for (const githubId of ['0', '01593871', '1593871\n', '18446744073709551616']) {
    assert.equal(buildAccountContributorSubject({ ...honors, githubId }, { ...identity, githubId }, 'en'), null)
  }
})

test('account trophy projects only public proof totals and the matching public identity', () => {
  const hidden = { papers: {}, milestones: [], independentReviews: 7, confirmedObjections: 2, credits: 2,
    private_only: 'review-private', public_pseudonymous: 'Paper-Able', latestEvidence: { problemId },
  }
  const proofs = { ...honors }
  const linkedIdentity = { ...identity, login: ' kernel-checker ' }
  for (const name of Object.keys(hidden)) {
    const unexpectedRead = () => assert.fail('Read private field ' + name)
    Object.defineProperty(proofs, name, { enumerable: true, get: unexpectedRead })
    Object.defineProperty(linkedIdentity, name, { enumerable: true, get: unexpectedRead })
  }
  const subject = buildAccountContributorSubject(proofs, linkedIdentity, 'zh', 'https://preview.example/')
  assert.deepEqual(subject, {
    kind: 'contributor', locale: 'zh', ...identity, summary,
    canonicalUrl: 'https://preview.example/zh/contributors/1593871',
  })
  assert.doesNotMatch(JSON.stringify(subject), /papers|milestones|independentReviews|confirmedObjections|credits|private_only|public_pseudonymous|latestEvidence/)
})

test('citations include their permanent URLs and distinguish verification from scholarly priority', () => {
  const citation = buildCitationText(problem)
  for (const fact of ['Lean4Human', problemId, problem.title, 'Proved', 'first accepted solution @kernel-checker',
    'Original literature Proposed by Emmy Noether (1921)', 'SHA 0123456789ab', 'PR #42', '2026-12-07', problem.canonicalUrl,
  ]) assert.ok(citation.includes(fact), fact)
  const profile = buildCitationText(contributor)
  assert.match(profile, /@kernel-checker \(GitHub ID: 1593871\)/)
  assert.match(profile, /Accepted first solutions 5 \(Outside the two boards 2\).*Open resolutions 2.*Formalizations 1.*Proved \/ disproved 3 \/ 2/)
  assert.ok(profile.includes(contributor.canonicalUrl))
})

test('profile README excerpts quote evidence and treat untrusted titles as Markdown text', () => {
  const snippet = buildGitHubReadmeSnippet({ ...problem, title: '[title](https://elsewhere.test)\n<img src=x>' })
  assert.match(snippet, /^> \*\*Lean4Human\*\*/)
  assert.ok(snippet.includes('\\[title\\](https://elsewhere.test) \\<img src=x\\>'))
  for (const fact of ['Original literature', 'SHA 0123456789ab', 'PR #42', problem.canonicalUrl]) assert.ok(snippet.includes(fact), fact)
  assert.doesNotMatch(snippet, /!\[/)
  const profile = buildGitHubReadmeSnippet(contributor)
  assert.ok(profile.includes('GitHub ID: 1593871'))
  assert.ok(profile.includes(contributor.canonicalUrl))
})

test('X intent links use explicit GitHub attribution and the permanent link', () => {
  for (const subject of [problem, contributor, { ...problem, locale: 'zh' }] as const) {
    const intent = new URL(buildVoluntaryXShareUrl(subject))
    assert.equal(intent.origin + intent.pathname, 'https://x.com/intent/tweet')
    assert.equal(intent.searchParams.get('url'), subject.canonicalUrl)
    const caption = intent.searchParams.get('text')!
    assert.match(caption, /Lean4Human/)
    assert.ok(caption.includes('GitHub: kernel-checker'))
    assert.ok(!caption.includes('@kernel-checker'))
  }
})

test('X captions preserve the literature byline with a 39-character GitHub login', () => {
  const login = 'a'.repeat(39)
  const byline = 'Proposed by Emmy Noether in 1921'
  const subject: ProblemTrophySubject = {
    ...problem, inscription: { ...problem.inscription, author: { ...identity, login } },
  }
  for (const literatureOriginText of [byline, byline + ' — ' + 'Long reference title '.repeat(20)]) {
    const intent = new URL(buildVoluntaryXShareUrl({ ...subject, literatureOriginText }))
    const caption = intent.searchParams.get('text')!
    assert.ok(caption.includes('GitHub: ' + login))
    assert.ok(!caption.includes('@' + login))
    assert.ok(caption.includes(byline))
  }
})

test('X captions spend 220 weighted characters on Latin, CJK and emoji text', () => {
  const prefix = 'Lean4Human · L4H-20261202-120102-ABCD (Proved) · GitHub: kernel-checker · '
  const latin = 'é '.repeat(60)
  const wide = '题😀'
  const intent = new URL(buildVoluntaryXShareUrl({ ...problem, literatureOriginText: latin + wide.repeat(40) }))
  const caption = intent.searchParams.get('text')!
  assert.ok(caption.startsWith(prefix + latin))
  assert.match(caption, /…$/u)
  const wideCount = length(caption.slice(prefix.length + latin.length, -1))
  assert.ok(wideCount > 0)
  assert.equal(prefix.length + latin.length + 2 * (wideCount + 1), 220)
})

test('card font waiting completes for missing, rejected or stalled fonts', async t => {
  await waitForCardFonts()

  const cardDocument: { fonts?: { ready: Promise<unknown> } } = {}
  Object.defineProperty(globalThis, 'document', { configurable: true, value: cardDocument })
  t.after(() => Reflect.deleteProperty(globalThis, 'document'))
  await waitForCardFonts()

  t.mock.timers.enable({ apis: ['setTimeout'] })
  cardDocument.fonts = { ready: Promise.reject(new Error('Font loading failed')) }
  await waitForCardFonts()

  cardDocument.fonts = { ready: new Promise(() => {}) }
  const waiting = waitForCardFonts()
  t.mock.timers.tick(1500)
  await waiting
})

test('filenames use the short seal or ID and contain only safe ASCII', () => {
  assert.equal(buildTrophyFilename(problem), 'lean4human-L4H-20261202-120102-ABCD.png')
  assert.equal(buildTrophyFilename(contributor), 'lean4human-contributor-1593871.png')
  assert.equal(buildTrophyFilename({ ...problem, problemId: '../题/<odd>\n:identifier' }), 'lean4human-odd-identifier.png')
  assert.equal(buildTrophyFilename({ ...contributor, githubId: '未知/../' }), 'lean4human-contributor-unknown.png')
  assert.match(buildTrophyFilename({ ...problem, problemId: 'x'.repeat(200) }), /^lean4human-x{100}\.png$/)
})

const workInput = {
  locale: 'zh' as const, workId: 'arxiv.2401.01234', title: '  有限群表示的一个分类定理  ', identityConfirmed: false,
  sourceUrl: 'https://arxiv.org/abs/2401.01234', edgeCounts: { create: 1, local: 3, external: 10, derived: 4 },
  problemCounts: { proved: 2, disproved: 0, unproved: 1, unknown: 0 },
  contributor: 'abc12345def6789090ef', addressedCommentCount: 2,
  canonicalPath: '/zh/papers/works/arxiv.2401.01234', publicWork: true, includesPrivateReview: false,
}

test('work share subject requires a public work with charted content and no private review', () => {
  const subject = buildPaperWorkTrophySubject(workInput)
  assert.deepEqual(subject, {
    kind: 'paper_work', locale: 'zh', workId: 'arxiv.2401.01234', title: '有限群表示的一个分类定理', identityConfirmed: false,
    sourceUrl: 'https://arxiv.org/abs/2401.01234', edgeCounts: { create: 1, local: 3, external: 10, derived: 4 },
    problemCounts: { proved: 2, disproved: 0, unproved: 1, unknown: 0 },
    contributorPseudonym: 'abc12345def6789090ef', addressedCommentCount: 2,
    canonicalUrl: 'https://lean4human.org/zh/papers/works/arxiv.2401.01234',
  })
  assert.equal(buildPaperWorkTrophySubject({ ...workInput, publicWork: false }), null)
  assert.equal(buildPaperWorkTrophySubject({ ...workInput, includesPrivateReview: true }), null)
  assert.equal(buildPaperWorkTrophySubject({ ...workInput, edgeCounts: null, problemCounts: null }), null)
  assert.equal(buildPaperWorkTrophySubject({ ...workInput, title: '  ' }), null)
  // Nodes alone are charted content; unsafe values fall back to nothing.
  const nodesOnly = buildPaperWorkTrophySubject({
    ...workInput, edgeCounts: { create: -1, local: 1.5 }, sourceUrl: 'javascript:alert(1)',
    contributor: 'not a pseudonym', addressedCommentCount: 0,
  })!
  assert.deepEqual(nodesOnly.edgeCounts, { create: 0, local: 0, external: 0, derived: 0 })
  assert.equal(nodesOnly.sourceUrl, null)
  assert.equal('contributorPseudonym' in nodesOnly, false)
  assert.equal('addressedCommentCount' in nodesOnly, false)
})

test('work card lists the four edge kinds, a pending source and the short curator seal', () => {
  const subject = buildPaperWorkTrophySubject(workInput)!
  const model = buildTrophyCardModel(subject)
  assert.equal(model.brand, 'LEAN4HUMAN · VERIFIED KNOWLEDGE GRAPH')
  assert.equal(model.titleMaxLines, 2)
  assert.equal(model.content.kind, 'paper_work')
  if (model.content.kind !== 'paper_work') return
  assert.deepEqual(model.content.metrics.map(({ label, value }) => [label, value]),
    [['外部关联', '10'], ['主从推导边', '4'], ['站内节点连通', '3'], ['新辟命题节点', '1']])
  assert.deepEqual(model.content.total, { label: '核定知识关系', value: '18' })
  assert.equal(model.content.source.value, '出处待确认')
  assert.deepEqual(model.content.nodes, { label: '命题节点', value: 'Lean 已证 2 · 待证 1' })
  assert.deepEqual(model.content.curator, { label: '作品测绘代号', value: 'abc12345…90ef' })
  assert.deepEqual(model.content.corrections, { label: '采纳公开纠错', value: '2' })

  const english = buildTrophyCardModel({ ...subject, locale: 'en', identityConfirmed: true })
  assert.equal(english.content.kind === 'paper_work' && english.content.source.value, 'Confirmed source')
  assert.equal(shortPseudonym('abcdef12'), 'abcdef12')
})

test('work citation, README excerpt and X caption carry the edges and the permanent link', () => {
  const subject = buildPaperWorkTrophySubject(workInput)!
  assert.equal(buildCitationText(subject), [
    'Lean4Human',
    '有限群表示的一个分类定理 · WORK arxiv.2401.01234',
    '出处 出处待确认 (https://arxiv.org/abs/2401.01234)',
    '核定知识关系 18 (外部关联 10 · 主从推导边 4 · 站内节点连通 3 · 新辟命题节点 1)',
    '命题节点 Lean 已证 2 · 待证 1',
    '作品测绘代号 abc12345…90ef · 采纳公开纠错 2',
    'Lean4Human 记录这份作品中经核验的知识关系。引用结论或规约条款时，请注明原作。',
    'https://lean4human.org/zh/papers/works/arxiv.2401.01234',
  ].join('\n'))
  const readme = buildGitHubReadmeSnippet(subject)
  assert.match(readme, /^> \*\*Lean4Human\*\*\n>\n> 有限群表示的一个分类定理 · WORK arxiv\.2401\.01234  \n/)
  assert.match(readme, /> <https:\/\/lean4human\.org\/zh\/papers\/works\/arxiv\.2401\.01234>$/)
  const share = new URL(buildVoluntaryXShareUrl(subject))
  assert.equal(share.searchParams.get('text'), 'Lean4Human · 有限群表示的一个分类定理 (出处待确认) · 核定知识关系 18')
  assert.equal(share.searchParams.get('url'), 'https://lean4human.org/zh/papers/works/arxiv.2401.01234')
  assert.equal(buildTrophyFilename(subject), 'lean4human-work-arxiv-2401-01234.png')
})

test('a protocol specification credits the original work on the share card and citation', () => {
  const subject = buildPaperWorkTrophySubject({
    ...workInput, locale: 'en', title: 'RFC 9000', workId: 'rfc.9000', identityConfirmed: true,
    sourceUrl: 'https://www.rfc-editor.org/rfc/rfc9000', canonicalPath: '/en/papers/works/rfc.9000',
  })!
  const citation = buildCitationText(subject)
  assert.match(citation, /Cartographer alias abc12345…90ef/)
  assert.match(citation, /Cite the original work/)
  assert.doesNotMatch(citation, /\bpaper\b/i)
})

test('site links keep the selected HTTP origin and fall back to the canonical site', () => {
  assert.equal(canonicalSiteUrl('/zh/problems/' + problemId), 'https://lean4human.org/zh/problems/' + problemId)
  assert.equal(canonicalSiteUrl('en/contributors/1593871', 'http://localhost:5173/'), 'http://localhost:5173/en/contributors/1593871')
  assert.equal(canonicalSiteUrl('/en/', 'https://bad.test/path'), 'https://lean4human.org/en/')
  assert.equal(new URL(canonicalSiteUrl('//external.test/en/')).origin, 'https://lean4human.org')
})
