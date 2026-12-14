import test from 'node:test'
import assert from 'node:assert/strict'
import { buildGoalPrompt } from './agentPrompt.ts'
import { readdirSync, readFileSync } from 'node:fs'
import { contributorHref, formatEventTime, languageLocation, isPortalPath, organizationHref, pageHref, paperContributorHref, parseContributorId, portalPages, resolveRoute, transparencyHref, validGitHubId } from './locale.ts'
import { addTagFilter, allProblems, browseProblems, removeTagFilter, selectedTag, catalogCollections, catalogHref, contributionEvidence, contributionHeading, contributionHref, contributionPrompt, inscriptionDate, maxTagKeyBytes, originByline, problemFormula, problemHref, problemRoute, readProblem, readTags, shortSha, tagName, tagOptions, validInscription, validLiterature } from './problems.ts'
import enProblems from './messages/en/problems.json' with { type: 'json' }
import zhProblems from './messages/zh/problems.json' with { type: 'json' }
import type { ProblemDetail, ProofInscription } from './problems.ts'
import { dispositions, paperHref } from './paperRoutes.ts'

test('reject partial or malformed original author lists', () => {
  assert.ok(validLiterature({ roles: [], originalAuthors: ['Tong Niu'] }))
  for (const originalAuthors of [[], ['A', ' '], ['A', null], 'A']) {
    assert.equal(validLiterature({ roles: [], originalAuthors }), false)
  }
})

test('the footer opens the public log for the current deployment', () => {
  for (const host of ['lean4human.org', 'www.lean4human.org', 'lean4human-lean4human.apps.nyxid.ai']) {
    assert.equal(transparencyHref(host), 'https://transparency.lean4human.org/explorer/')
  }
  for (const host of ['just-for-staging.lean4human.org', 'lean4human-lean4human-staging.apps.nyxid.ai', 'localhost']) {
    assert.equal(transparencyHref(host), 'https://transparency-staging.lean4human.org/explorer/')
  }
})

function catalog(locale: string, file: string): Record<string, string> {
  return JSON.parse(readFileSync(new URL('./messages/' + locale + '/' + file, import.meta.url), 'utf8'))
}

test('knowledge graph catalogs have matching keys and placeholders in both languages', () => {
  const slots = (value: string) => (value.match(/\{[\w-]+\}/g) ?? []).sort()
  for (const file of ['home.json', 'story.json', 'problems.json', 'papers.json', 'leaderboard.json', 'organizations.json', 'shell.json']) {
    const en = catalog('en', file)
    const zh = catalog('zh', file)
    assert.deepEqual(Object.keys(zh).sort(), Object.keys(en).sort(), file)
    for (const key of Object.keys(en)) {
      assert.ok(en[key].trim() && zh[key].trim(), file + ':' + key)
      assert.deepEqual(slots(zh[key]), slots(en[key]), file + ':' + key)
    }
  }
})

test('the organization directory, rankings and individual profiles retain separate destinations across languages', () => {
  const id = '123456789abcdef012345678'
  const directory = new URL(pageHref('zh', 'research-organizations'), 'https://app.test/')
  const rankings = new URL(pageHref('zh', 'research-organizations/leaderboard'), directory)
  assert.equal(resolveRoute(directory, null).page, 'research-organizations')
  assert.equal(resolveRoute(rankings, null).page, 'research-organizations/leaderboard')
  assert.equal(languageLocation(rankings, 'en'), '/en/research-organizations/leaderboard')
  assert.equal(languageLocation(new URL('?q=lab&offset=20', directory), 'en'), '/en/research-organizations?q=lab&offset=20')
  const profile = new URL(organizationHref('en', id), directory)
  assert.equal(resolveRoute(profile, 'zh').organizationId, id)
  assert.equal(languageLocation(profile, 'zh'), directory.pathname + '/' + id)
  assert.equal(isPortalPath(profile.pathname), true)
  assert.equal(isPortalPath(profile.pathname + '/extra'), false)
  assert.equal(isPortalPath(directory.pathname + '/bad%2Fid'), false)
})

test('public messages avoid stock contrasts and promotional clichés', () => {
  const banned = /不是[^。！？]*而是|赋能|革命性|颠覆|\b(?:world-class|revolutionary)\b|\bnot\b[^.!?]*,\s*but\b|\bit['’]s not\b[^.!?]*,\s*it['’]s\b/i
  assert.doesNotMatch(readFileSync(new URL('../index.html', import.meta.url), 'utf8'), banned)
  for (const locale of ['zh', 'en']) {
    for (const file of readdirSync(new URL('./messages/' + locale, import.meta.url))) {
      if (!file.endsWith('.json')) continue
      for (const [key, value] of Object.entries(catalog(locale, file))) {
        assert.doesNotMatch(value, banned, [locale, file, key].join('/'))
      }
    }
  }
})

test('the human knowledge graph leads both locales and the manifesto explains its limits', () => {
  for (const [locale, graph, space, quantum, physics, evidence] of [
    ['en', 'human knowledge graph', 'logical space', 'quantum information', 'statistical mechanics', 'experiments'],
    ['zh', '人类知识图谱', '逻辑空间', '量子信息', '统计力学', '实验'],
  ]) {
    const home = catalog(locale, 'home.json')
    const story = catalog(locale, 'story.json')
    for (const text of [
      home.eyebrow, home.headline, home.intro, home.frontierTitle, home.frontierAria, home.journeyTitle,
      story.eyebrow, story.manifestoTitle, story.manifestoLead, story.actsTitle, story.atlasTitle,
      catalog(locale, 'papers.json').catalogIntro, catalog(locale, 'shell.json').tagline,
    ]) {
      assert.ok(text.toLowerCase().includes(graph), text)
    }
    assert.ok(story.manifestoLead.toLowerCase().includes(space))
    assert.doesNotMatch(story.atlasCatalog, /\{count\}|\d/)
    for (const term of [quantum, physics, 'Target.lean', '¬P']) assert.ok(home.intro.includes(term), term)
    assert.ok(story.holdsKernelText.toLowerCase().includes(evidence))
    assert.ok(story.stopsDispositionText.includes('¬P'))
  }
})

test('the story atlas reads unfiltered localized tags and ignores invalid optional counts', async () => {
  const signal = new AbortController().signal
  const tags = await readTags('en', allProblems, signal, async (url, init) => {
    assert.equal(url, '/api/v1/problems/tags?locale=en')
    assert.equal(init?.signal, signal)
    return Response.json({ tags: [1732, 0, -3, '42', null, undefined].map((problemCount, i) =>
      ({ category: 'subject', key: String(i), en: 'Analysis', zh: '分析', problemCount })) })
  })
  assert.deepEqual(tags.map(tag => tag.problemCount), [1732, 0, undefined, undefined, undefined, undefined])
})

test('historical attribution uses only the cited names and year in each language', () => {
  const origin = { proposers: ['Ada', 'Emil'], year: 1957, referenceIndex: 1 }
  assert.equal(originByline(origin, 'en', enProblems), 'Proposed by Ada and Emil in 1957')
  assert.equal(originByline(origin, 'zh', zhProblems), 'Ada、Emil 于 1957 年提出')
  assert.equal(originByline({ ...origin, year: undefined }, 'zh', zhProblems), 'Ada、Emil 提出，年份待考')
  assert.equal(originByline({ ...origin, proposers: [] }, 'en', enProblems), 'Proposed in 1957 (proposer unconfirmed)')
  for (const valid of [origin, { ...origin, year: undefined }, { ...origin, proposers: [] }]) {
    assert.equal(validLiterature({ roles: [], origin: valid }), true)
  }
  for (const invalid of [{ ...origin, proposers: [], year: undefined }, { ...origin, year: -1 },
    { ...origin, proposers: [3] }, { ...origin, referenceIndex: -1 }]) {
    assert.equal(validLiterature({ roles: [], origin: invalid }), false)
  }
})

test('source publication year is identified as a fallback for an unconfirmed proposal year', () => {
  const source = { proposers: [], sourceYear: 1957, referenceIndex: 0 }
  assert.ok(validLiterature({ roles: [], origin: source }))
  assert.equal(originByline(source, 'zh', zhProblems), '原文发表于 1957 年')
  assert.equal(originByline(source, 'en', enProblems), 'Source published in 1957')
  const credited = { ...source, proposers: ['Paul Erdős'] }
  assert.equal(originByline(credited, 'zh', zhProblems), 'Paul Erdős 提出，见于 1957 年原文')
  assert.equal(originByline(credited, 'en', enProblems), 'Proposed by Paul Erdős, documented in the 1957 source')
  assert.equal(originByline({ ...credited, year: 1950 }, 'zh', zhProblems), 'Paul Erdős 于 1950 年提出')
  assert.equal(originByline({ ...source, year: 1950 }, 'en', enProblems), 'Proposed in 1950 (proposer unconfirmed)')
  for (const invalid of [0, -1, 10000, 1957.5, '1957']) {
    assert.equal(validLiterature({ roles: [], origin: { ...credited, sourceYear: invalid } }), false)
  }
})

test('record times identify the same instant in each locale and omit missing or unzoned dates', () => {
  const instant = '2026-12-07T03:04:00Z'
  for (const locale of ['en', 'zh']) {
    const expected = new Intl.DateTimeFormat(locale, {
      year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'short',
    }).format(new Date(instant))
    assert.equal(formatEventTime(locale, '2026-12-07T11:04:00+08:00'), expected)
    for (const absent of [undefined, null, '', '2026-12-07T03:04:00', 'badZ']) {
      assert.equal(formatEventTime(locale, absent), undefined)
    }
  }
})

test('the first visit uses English and a returning visit uses the saved language', () => {
  assert.equal(resolveRoute(new URL('https://app.test/'), null).locale, 'en')
  assert.equal(resolveRoute(new URL('https://app.test/'), 'zh').locale, 'zh')
  assert.equal(resolveRoute(new URL('https://app.test/'), 'other').locale, 'en')
})

test('shareable page links use the explicit language and survive switching back and refreshing', () => {
  for (const page of portalPages) {
    const url = new URL(pageHref('zh', page), 'https://app.test')
    assert.equal(url.hash, '')
    const route = resolveRoute(url, 'en')
    assert.equal(route.locale, 'zh')
    assert.equal(route.page, page)
    assert.equal(languageLocation(url, 'zh'), url.pathname)
    const translated = new URL(languageLocation(url, 'en'), url)
    assert.equal(translated.pathname, pageHref('en', page))
    assert.equal(resolveRoute(translated, 'zh').page, page)
    assert.equal(languageLocation(translated, 'zh'), url.pathname)
    assert.equal(isPortalPath(url.pathname), true)
  }
  assert.equal(pageHref('zh', 'account'), '/zh/account')
  for (const path of ['/api/auth/nyxid/login', '/assets/index.js', '/en/other']) assert.equal(isPortalPath(path), false)
  const honors = new URL('https://app.test/zh/honors#honors-pillar-papers')
  assert.equal(isPortalPath(honors.pathname), true)
  assert.equal(resolveRoute(honors, null).page, 'leaderboard')
  assert.equal(languageLocation(honors, 'en'), '/en/leaderboard#honors-pillar-papers')
})

test('published agent quickstart links open the home section in either language', () => {
  for (const [locale, other] of [['en', 'zh'], ['zh', 'en']]) {
    const url = new URL('/' + locale + '/#agent-quickstart', 'https://app.test')
    assert.deepEqual(resolveRoute(url, other), { locale, page: 'home', suffix: '/#agent-quickstart' })
    assert.equal(languageLocation(url, other), '/' + other + '/#agent-quickstart')
  }
})

test('direct story links resolve and switch between English and Chinese', () => {
  for (const [locale, other] of [['en', 'zh'], ['zh', 'en']]) {
    const url = new URL(`/${locale}/story`, 'https://app.test')
    assert.equal(isPortalPath(url.pathname), true)
    assert.deepEqual(resolveRoute(url, other), { locale, page: 'story', suffix: '/story' })
    assert.equal(languageLocation(url, other), `/${other}/story`)
  }
})

test('contributor routes preserve the original segment and leave the assistant page list intact', () => {
  const profile = new URL('https://app.test/zh/contributors/1593871')
  assert.deepEqual(resolveRoute(profile, 'en'), {
    locale: 'zh', page: 'contributor', contributorId: '1593871', suffix: '/contributors/1593871',
  })
  const translated = new URL(languageLocation(profile, 'en'), profile)
  assert.equal(translated.pathname, '/en/contributors/1593871')
  assert.equal(languageLocation(translated, 'zh'), profile.pathname)
  assert.equal(isPortalPath(profile.pathname), true)

  const invalid = new URL('https://app.test/en/contributors/bad-id')
  assert.deepEqual(resolveRoute(invalid, 'zh'), {
    locale: 'en', page: 'contributor', contributorId: 'bad-id', suffix: '/contributors/bad-id',
  })
  const extra = new URL('https://app.test/zh/contributors/1593871/extra')
  assert.deepEqual(resolveRoute(extra, null), { locale: 'zh', page: 'problems', suffix: '/problems' })
  assert.equal(isPortalPath(extra.pathname), false)
  assert.equal(parseContributorId('contributors/'), undefined)
  assert.equal(parseContributorId('contributors/%FF'), '%FF')
  assert.equal(parseContributorId('contributors/bad%2Fid'), 'bad/id')
  assert.equal(contributorHref('zh', 'bad/id'), '/zh/contributors/bad%2Fid')
  const escaped = new URL('https://app.test/en/contributors/bad%2fid?before=a%3Ab#works')
  assert.equal(languageLocation(escaped, 'zh'), '/zh/contributors/bad%2fid?before=a%3Ab#works')
  assert.deepEqual(portalPages, [
    'home', 'problems', 'papers', 'leaderboard', 'story', 'account', 'account/agent-activity', 'admin', 'permission-guide',
  ])
})

test('paper contributor profiles preserve their alias across locales and stay separate from proof profiles', () => {
  const alias = '_-' + 'd'.repeat(41)
  const url = new URL(paperContributorHref('zh', alias), 'https://app.test')
  assert.equal(isPortalPath(url.pathname), true)
  assert.deepEqual(resolveRoute(url, null), {
    page: 'paper-contributor', locale: 'zh', suffix: '/paper-contributors/' + alias, contributorId: alias,
  })
  assert.equal(languageLocation(url, 'en'), '/en/paper-contributors/' + alias)
  assert.equal(isPortalPath(url.pathname + '/extra'), false)
})

test('GitHub contributor IDs are canonical positive u64 strings', () => {
  for (const id of ['1', '1593871', '9007199254740993', '18446744073709551615']) assert.equal(validGitHubId(id), true, id)
  for (const id of ['', '0', '01', '-1', '+1', ' 1', '1\n', '１２', '18446744073709551616', '100000000000000000000']) {
    assert.equal(validGitHubId(id), false, id)
  }
})

test('paper bookmarks migrate to localized reading paths and keep their anchors', () => {
  const id = '6b17ecd029676c97f0c62451'
  const comment = 'rM-_2HY' + 'A'.repeat(36)
  for (const [query, path, hash] of [
    ['', '', '#paper-submit'],
    ['?view=mine', '/mine', ''],
    ['?id=' + id, '/' + id, '#paper-timeline'],
    ['?view=mine&id=' + id, '/mine/' + id, ''],
    ['?id=' + id + '&comment=' + comment, '/' + id + '/comments/' + comment, '#paper-comments'],
    ['?id=' + id + '&disposition=local', '/' + id + '/disposition/local', '#point-4'],
    ['?view=mine&id=' + id + '&disposition=derived&comment=' + comment, '/mine/' + id + '/comments/' + comment + '/disposition/derived', '#paper-plan'],
  ]) {
    const old = new URL('https://app.test/zh/papers' + query + hash)
    const canonical = new URL('/zh/papers' + path + hash, old)
    assert.equal(resolveRoute(old, null).suffix, '/papers' + path + hash)
    assert.deepEqual(resolveRoute(old, null), resolveRoute(canonical, 'en'))
    assert.equal(isPortalPath(canonical.pathname), true)
    assert.equal(languageLocation(old, 'en'), '/en/papers' + path + hash)
    assert.equal(languageLocation(new URL(languageLocation(old, 'en'), old), 'zh'), canonical.pathname + hash)
  }
})

test('paper path selects the exact revision, correction and filter on every visit', () => {
  const id = '6b17ecd029676c97f0c62451'
  const commentId = 'Abc_de-f' + 'A'.repeat(35)
  for (const mine of [false, true]) {
    for (const disposition of dispositions) {
      const selection = { id, mine, commentId, disposition }
      const link = new URL(paperHref('en', selection), 'https://app.test')
      assert.equal(link.search, '')
      link.search = '?id=111111111111111111111111&view=mine&disposition=other'
      assert.deepEqual(resolveRoute(link, null).paper, selection)
      assert.equal(languageLocation(link, 'zh'), paperHref('zh', selection))
    }
  }
  const encoded = new URL('https://app.test/en/papers/' + id.toUpperCase() + '/comments/%41' + commentId.slice(1))
  assert.equal(languageLocation(encoded, 'en'), paperHref('en', { id, commentId }))
  for (const path of ['?id=mine', '?id=..', '/%ZZ', '/' + id + '/comments/%2F', '/' + id + '/unexpected']) {
    const result = resolveRoute(new URL('https://app.test/en/papers' + path), null)
    assert.equal(result.page, 'papers')
    assert.equal(result.paper, null)
    assert.equal(result.suffix, '/papers/unavailable')
  }
})

test('paper directory bookmarks preserve work, search, status and page across languages', () => {
  const paths = [
    '/papers?q=2611.37813&cursor=next',
    '/papers/works/c2NvcGVk.L4H-20261211-145831-AE70-Example',
    '/papers/rounds?status=changes-requested&before=6b17ecd029676c97f0c62451',
    '/papers/works/YXJ4aXYtMQ?status=disproved&problemCursor=second&roundCursor=third',
  ]
  for (const path of paths) {
    const original = new URL('https://app.test/zh' + path)
    assert.equal(isPortalPath(original.pathname), true)
    assert.equal(languageLocation(original, 'en'), '/en' + path)
  }
  for (const path of ['/papers/rounds?status=withdrawn', '/papers/works/ab?status=pending', '/papers/works/a%2Fb']) {
    assert.equal(resolveRoute(new URL('https://app.test/en' + path), null).paper, null)
  }
})

test('published bookmarks and a legacy OAuth return resolve to the canonical path', () => {
  for (const [before, after] of [
    ['/?auth=cancelled&source=a%2Fb#account', '/zh/account?auth=cancelled&source=a%2Fb'],
    ['/zh/admin?from=bookmark#permission-guide', '/zh/permission-guide?from=bookmark'],
    ['/zh/#problems/L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo', '/zh/problems/L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo'],
    ['/zh/account/?source=link#browser-heading', '/zh/account?source=link#browser-heading'],
  ]) {
    const url = new URL(before, 'https://app.test')
    assert.equal(languageLocation(url, 'zh'), after)
    assert.equal(resolveRoute(url, 'zh').page, resolveRoute(new URL(after, url), null).page)
  }
})

test('retired pages lead to the catalog in the selected locale', () => {
  for (const path of ['/zh/overview', '/zh/studio', '/zh/developers', '/zh/developers/identity',
    '/zh/discussions/thread/123', '/zh/publishing', '/zh/#discussions/thread/123', '/zh/#publishing',
    '/zh/#overview', '/zh/#studio', '/zh/#settings', '/zh/#developers/identity', '/zh/#identity']) {
    const url = new URL(path, 'https://app.test')
    if (!url.hash) assert.equal(isPortalPath(url.pathname), false, path)
    assert.equal(resolveRoute(url, 'en').page, 'problems', path)
    assert.equal(languageLocation(url, 'zh'), '/zh/problems', path)
  }
})

test('a third registered language uses the same navigation rules', () => {
  const languages = { defaultLocale: 'en', locales: [{ code: 'en', label: 'English' }, { code: 'pt-BR', label: 'Português' }] }
  const url = new URL('https://app.test/pt-BR/account')
  assert.equal(resolveRoute(url, null, languages).locale, 'pt-BR')
  assert.equal(resolveRoute(new URL('https://app.test/'), 'pt-BR', languages).locale, 'pt-BR')
  assert.equal(resolveRoute(new URL('https://app.test/en/account'), 'pt-BR', languages).locale, 'en')
})

function catalogRoute(href: string) {
  return problemRoute(new URL(href, 'https://app.test'))
}

test('the homepage is the default and a canonical problem link survives a locale switch', () => {
  const root = new URL('https://app.test/')
  assert.deepEqual(resolveRoute(root, null), { locale: 'en', page: 'home', suffix: '/' })
  assert.deepEqual(resolveRoute(new URL('/zh', root), 'en'), { locale: 'zh', page: 'home', suffix: '/' })
  assert.equal(languageLocation(new URL('/en/?source=link', root), 'zh'), '/zh/?source=link')
  const problemId = 'L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo'
  const detail = new URL(problemHref('en', problemId), root)
  const translated = new URL(languageLocation(detail, 'zh'), detail)
  assert.deepEqual(resolveRoute(translated, 'en'), { locale: 'zh', page: 'problems', suffix: '/problems/' + problemId })
  assert.equal(problemRoute(translated).identifier, problemId)
  for (const oldId of ['1', 'L4H-000001', '9007199254740993']) {
    assert.equal(catalogRoute('/en/problems/' + oldId).identifier, undefined)
    assert.equal(catalogRoute('/en/problems?before=' + oldId).filters.before, undefined)
    assert.equal(catalogRoute('/en/problems?after=' + oldId).filters.after, undefined)
  }
})

test('default, legacy and shared scopes select the same tags in both languages', () => {
  for (const locale of ['zh', 'en']) {
    const origin = new URL('https://app.test/' + locale + '/problems')
    const browse = (query: string) => problemRoute(new URL(query, origin)).filters
    const pending = [{ category: 'status', key: 'unproved' }]
    const initial = browse(origin.href)
    assert.deepEqual(initial.tags, [{ category: 'form', key: 'conjecture' }, { category: 'form', key: 'open-question' }, ...pending])
    assert.equal(initial.literatureSolution, 'unrecorded')
    assert.deepEqual(browse('?q=graph'), { ...initial, q: 'graph' })
    assert.equal(browse('?tag.status=all').literatureSolution, undefined)
    assert.deepEqual(browse('?tag.status=all').tags, [])
    assert.deepEqual(browse('?tag.source=paper').tags, [{ category: 'source', key: 'paper' }, ...pending])
    assert.deepEqual(browse('?background=unknown').tags, [...pending, { category: 'background', key: 'unknown' }])
    assert.deepEqual(browse('?tag.background=unknown').tags, [{ category: 'background', key: 'unknown' }])
    const combined = browse('?status=disproved&background=written-proof')
    assert.deepEqual(combined.tags, [{ category: 'status', key: 'disproved' }, { category: 'background', key: 'written-proof' }])
    assert.deepEqual(browse(catalogHref(locale, combined)), combined)
    for (const query of ['?status=all&tag.status=proved', '?tag.status=all&tag.status=proved', '?tag.contribution=made-up']) {
      assert.equal(problemRoute(new URL(query, origin)).invalidTags, true)
    }
    assert.equal(catalogHref(locale, allProblems), '/' + locale + '/problems?tag.status=all')
    const shared = catalogHref('zh', browse('?tag.status=proved&tag.status=disproved&tag.background=written-proof&tag.contribution=special-case&q=test'))
    const translated = languageLocation(new URL(shared, origin), 'en')
    assert.deepEqual(browse(shared), browse(translated))
    const withoutProof = removeTagFilter(locale, browse(shared), { category: 'status', key: 'proved' })
    const lastRemoved = removeTagFilter(locale, browse(withoutProof), { category: 'status', key: 'disproved' })
    assert.deepEqual(browse(lastRemoved).tags, [{ category: 'background', key: 'written-proof' }, { category: 'contribution', key: 'special-case' }])
    assert.equal(browse(lastRemoved).q, 'test')
    assert.match(lastRemoved, /tag.status=all/)
  }
})

test('all eight historical subject slots can coexist with an old status and background', () => {
  const keys = Array.from({ length: 8 }, (_, i) => 'subject=' + i).join('&')
  const { filters } = catalogRoute('/en/problems?status=proved&background=open-as-of&' + keys)
  assert.equal(filters.tags.length, 10)
  const next = addTagFilter('en', filters, { category: 'contribution', key: 'open-resolution' })
  assert.ok(next)
  assert.equal(catalogRoute(next).filters.tags.length, 11)
  assert.equal(addTagFilter('en', filters, { category: 'collection', key: 'new' }), undefined)
})

test('literature payload validation keeps old records readable and rejects unsupported claims', () => {
  assert.equal(validLiterature(undefined), true)
  assert.equal(validLiterature({ roles: ['written-proof'] }), true)
  assert.equal(validLiterature({ roles: ['open-as-of'], openAsOf: '2024-02-30' }), false)
  assert.equal(validLiterature({ roles: ['open-as-of'] }), false)
  assert.equal(validLiterature({ roles: ['made-up'] }), false)
  assert.equal(validLiterature({ roles: [], contribution: { kind: 'open-resolution', explanation: 'Solved', proofSha: 'a'.repeat(40), referenceIndex: 0 } }), true)
  assert.equal(validLiterature({ roles: [], contribution: { kind: 'open-resolution', explanation: '', proofSha: 'a'.repeat(40), referenceIndex: 0 } }), false)
})

const problem: ProblemDetail = {
  problemId: 'L4H-20261202-120102-ABCD-TwoIsEven',
  title: 'Two is even', status: 'unproved', tags: [{ category: 'subject', key: '算术', en: 'Arithmetic', zh: '算术' }],
  statement: 'Two is even.', source: '', assumptions: '', leanStatement: 'Even (2 : Nat)', references: [],
  repository: {
    id: '42', url: 'https://github.com/example/two-is-even',
    sourceUrl: 'https://github.com/example/two-is-even/blob/main/Statement.lean',
    proofUrl: 'https://github.com/example/two-is-even/blob/main/Proof.lean',
  },
  target: { id: 'two-is-even', digest: 'a'.repeat(64), baselineSha: 'b'.repeat(40), sourcePath: 'Statement.lean', proofPath: 'Proof.lean' },
  acceptedSolution: null, proofs: [], nextProofBefore: null, disproofs: [], nextDisproofBefore: null,
}

test('a positive receipt on a counterexample target preserves the recorded scope and its exact source', () => {
  const sha = 'e'.repeat(40)
  const record = {
    ...problem, title: 'A counterexample exists', status: 'proved' as const,
    references: [{ citation: 'Original conjecture' }, { citation: 'Survey of open problems', locator: 'Problem 4' }],
    literature: {
      roles: ['open-as-of' as const], openAsOf: '2007-01-15',
      contribution: { kind: 'open-resolution' as const, proofSha: sha, referenceIndex: 1, explanation: 'The Lean target establishes a counterexample to the original conjecture.' },
    },
  }
  assert.equal(contributionHeading(record.literature, record.status, zhProblems), '此前开放的问题获解 · 本题陈述获证')
  assert.equal(contributionHeading(record.literature, 'disproved', enProblems), 'Previously open problem resolved · stated target disproved')
  assert.equal(contributionHeading(record.literature, 'unproved', enProblems), undefined)
  assert.equal(contributionHeading({ ...record.literature, contribution: { ...record.literature.contribution, kind: 'special-case' } }, 'proved', zhProblems), '特例已验证')
  assert.deepEqual(contributionEvidence(record), {
    referenceNumber: 2, referenceHref: '#reference-2', commitHref: 'https://github.com/example/two-is-even/commit/' + sha,
  })
  assert.equal(contributionEvidence({ ...record, references: [] }), undefined)
  assert.equal(contributionEvidence({ ...record, status: 'unproved' }), undefined)
})

test('the detail formula requires the same problem and pinned target', () => {
  const formula = {
    problemId: problem.problemId,
    targetId: problem.target.id,
    baselineSha: problem.target.baselineSha,
    digest: problem.target.digest,
    latex: String.raw`2 \in 2\mathbb{N}`,
  }
  const otherProblem = { ...formula, problemId: 'L4H-20261202-120102-ABCD-FourIsEven', latex: '4 = 2 + 2' }
  assert.equal(problemFormula(problem, [otherProblem, formula]), formula.latex)
  assert.equal(problemFormula(problem, []), undefined)
  assert.equal(problemFormula(problem, [otherProblem]), undefined)
  assert.equal(problemFormula(problem, [{ ...formula, targetId: 'two-is-odd' }]), undefined)
  assert.equal(problemFormula(problem, [{ ...formula, baselineSha: 'c'.repeat(40) }]), undefined)
  assert.equal(problemFormula(problem, [{ ...formula, digest: 'd'.repeat(64) }]), undefined)
})

test('contribution links preserve their problem and page when switching languages', () => {
  const href = contributionHref('en', problem.problemId)
  assert.equal(href, problemHref('en', problem.problemId) + '/contribute')
  const url = new URL(href, 'https://app.test')
  assert.equal(problemRoute(url).identifier, problem.problemId)
  assert.equal(problemRoute(url).contribute, true)
  assert.equal(isPortalPath(url.pathname), true)
  const translated = new URL(languageLocation(url, 'zh'), url)
  assert.equal(translated.pathname, contributionHref('zh', problem.problemId))
  assert.equal(problemRoute(translated).contribute, true)
  assert.equal(catalogRoute(problemHref('en', problem.problemId)).contribute, false)
  assert.equal(catalogRoute(href + '/other').identifier, undefined)
  assert.equal(catalogRoute(contributionHref('en', 'L4H-000001')).identifier, undefined)
})

test('the copied prompt uses the selected language for every field and preserves the target values', () => {
  const values = [problem.problemId, problem.repository.url, problem.target.id, problem.target.baselineSha,
    problem.repository.sourceUrl, problem.target.sourcePath, problem.target.proofPath]
  for (const [copy, labels] of [
    [enProblems, ['Problem: ', 'Repository: ', 'Target ID: ', 'Baseline commit: ', 'Pinned target: ', 'Target file: ', 'Solution file: ']],
    [zhProblems, ['题号：', '仓库：', '目标标识：', '基线提交：', '固定目标：', '目标文件：', '解答文件：']],
  ] as const) {
    const home = catalog(copy === zhProblems ? 'zh' : 'en', 'home.json')
    const { text } = buildGoalPrompt(contributionPrompt(problem, copy), home)
    assert.match(text, /^\/goal .*lean4human-prove.*mode=auto.*(指定命题|proposition below)/)
    assert.deepEqual(text.split('\n').slice(1, 8), labels.map((label, index) => label + values[index]))
  }
})

test('verified history alone cannot credit an author or turn the contribution prompt into an update', async () => {
  const sha = 'c'.repeat(40)
  const accepted = {
    githubId: '9007199254740993', login: 'ada', pullRequestNumber: '31', mergeSha: sha,
    pullRequestUrl: problem.repository.url + '/pull/31', mergeUrl: problem.repository.url + '/commit/' + sha,
  }
  const record = { ...problem, status: 'disproved', disproofs: [{
    proofSha: 'd'.repeat(40), author: { githubId: '25', login: 'another-author' },
  }] }
  const read = (acceptedSolution: typeof accepted | null) => readProblem('zh', problem.problemId,
    new AbortController().signal, undefined, async () => Response.json({ ...record, acceptedSolution }))
  const pending = await read(null)
  assert.equal(pending.acceptedSolution, null)
  assert.deepEqual(pending.disproofs, record.disproofs)
  const merged = await read(accepted)
  assert.deepEqual(merged.acceptedSolution, accepted)
  for (const copy of [enProblems, zhProblems]) {
    const home = catalog(copy === zhProblems ? 'zh' : 'en', 'home.json')
    assert.equal(contributionPrompt(pending, copy).argument, 'mode=auto')
    const { text: prompt } = buildGoalPrompt(contributionPrompt(merged, copy), home)
    assert.match(prompt, /^\/goal .*lean4human-prove.*mode=update.*(已接纳|accepted solution)/)
    assert.ok(prompt.includes(accepted.mergeUrl))
    assert.ok(prompt.includes('@ada'))
  }
  await assert.rejects(read({ ...accepted, mergeUrl: accepted.pullRequestUrl }), /accepted solution/i)
})

test('classified tag links and legacy subjects preserve key groups across languages and pagination', async () => {
  const signal = new AbortController().signal
  const origin = new URL('https://app.test/')
  const before = problem.problemId
  const entry = new URL('/en/problems?status=all&subject=数论&subject=试点&tag.source=paper&tag.form=conjecture&tag.form=open&tag.form=open&before=' + before, origin)
  const route = problemRoute(new URL(languageLocation(entry, 'zh'), entry))
  const selected = ['数论', '试点']
  const tags = [
    ...selected.map(key => ({ category: 'legacy', key })),
    { category: 'source', key: 'paper' }, { category: 'form', key: 'conjecture' }, { category: 'form', key: 'open' },
  ]
  assert.deepEqual(route.filters, { tags, q: '', before, after: undefined })
  const forms = [
    { category: 'form', key: 'conjecture', en: 'Conjecture', zh: '猜想' },
    { category: 'form', key: 'open', en: 'Open question', zh: '原文提问' },
  ]
  const choices = await readTags('zh', route.filters, signal, async (url, init) => {
    const request = new URL(String(url), origin)
    assert.equal(request.pathname, '/api/v1/problems/tags')
    assert.equal(request.searchParams.get('locale'), 'zh')
    assert.deepEqual(request.searchParams.getAll('subject'), selected)
    assert.deepEqual(request.searchParams.getAll('tag.source'), ['paper'])
    assert.deepEqual(request.searchParams.getAll('tag.form'), ['conjecture', 'open'])
    assert.equal(request.searchParams.has('before'), false)
    assert.equal(init?.signal, signal)
    return Response.json({ tags: forms })
  })
  assert.deepEqual(choices.map(tag => tagName(tag, 'en')), ['Conjecture', 'Open question'])
  assert.deepEqual(choices.map(tag => tagName(tag, 'zh')), ['猜想', '原文提问'])
  const identicalEnglish = choices.map(tag => ({ ...tag, en: 'Question' }))
  assert.deepEqual(tagOptions(identicalEnglish, 'en').map(choice => choice.label), ['Question (conjecture)', 'Question (open)'])
  assert.deepEqual(tagOptions(identicalEnglish, 'zh').map(choice => choice.label), ['猜想', '原文提问'])
  await browseProblems('zh', route.filters, signal, async url => {
    const query = new URL(String(url), origin).searchParams
    assert.deepEqual(query.getAll('tag.form'), ['conjecture', 'open'])
    assert.deepEqual(query.getAll('subject'), selected)
    assert.equal(query.get('before'), before)
    return Response.json({ problems: [], nextBefore: null, previousAfter: null })
  })
})

test('opening a Chinese tag bookmark labels its active filter and generates English keys for new links', () => {
  const before = problem.problemId
  const legacy = new URL('/zh/problems?status=all&subject=集成试点&tag.subject=算法&before=' + before, 'https://app.test')
  const options = [
    { category: 'subject' as const, key: 'algorithms', en: 'Algorithms', zh: '算法', aliases: ['算法'] },
    { category: 'collection' as const, key: 'integration-pilot', en: 'Integration pilot', zh: '集成试点', aliases: ['集成试点'] },
  ]
  const filters = problemRoute(legacy).filters
  const active = selectedTag(options, filters.tags.find(tag => tag.category === 'subject')!.key, 'subject')
  const pilot = selectedTag(options, filters.tags.find(tag => tag.category === 'legacy')!.key)
  assert.ok(active && pilot)
  assert.equal(tagName(active, 'en'), 'Algorithms')
  assert.equal(tagName(pilot, 'zh'), '集成试点')
  assert.equal(selectedTag(options, '算法', 'collection'), undefined)
  assert.equal(selectedTag([...options, { ...active, key: 'other' }], '算法'), undefined)
  assert.equal(new URL(catalogHref('en', filters), legacy).searchParams.get('before'), before)
  for (const locale of ['en', 'zh'] as const) {
    const href = addTagFilter(locale, allProblems, active)
    assert.ok(href)
    const link = new URL(href, legacy)
    assert.deepEqual(link.searchParams.getAll('tag.subject'), ['algorithms'])
  }
})

test('catalog shortcuts keep the default and published classic collection when paper forms are available', () => {
  const paper = { key: 'research-paper', category: 'source', en: 'Research paper', zh: '论文' } as const
  const conjecture = { key: 'conjecture', category: 'form', en: 'Conjecture', zh: '猜想' } as const
  const question = { key: 'open-question', category: 'form', en: 'Question', zh: '原文提问' } as const
  const classic = { key: 'classic-problems', category: 'collection', en: 'Classic problems', zh: '经典名题' } as const
  const [unanswered] = catalogCollections([])
  assert.equal(unanswered.name, 'unansweredOriginals')
  assert.deepEqual(catalogCollections([paper]), [unanswered])
  assert.deepEqual(catalogCollections([{ ...classic, category: 'subject' }]), [unanswered])
  assert.deepEqual(catalogCollections([paper, conjecture, question, classic]), [
    unanswered, { name: 'classicProblems', tags: [classic] },
  ])
})

test('unanswered originals link keeps both source forms and excludes recorded solutions on every page', async () => {
  const shortcut = catalogCollections([]).find(item => item.name === 'unansweredOriginals')
  assert.ok(shortcut)
  const before = 'L4H-20261202-120102-ABCD-Example'
  for (const locale of ['en', 'zh'] as const) {
    const href = catalogHref(locale, { ...shortcut, q: 'graph', before })
    const route = catalogRoute(href)
    assert.equal(route.invalidTags, false)
    const request: typeof fetch = async input => {
      const params = new URL(String(input), 'https://app.test').searchParams
      assert.deepEqual(params.getAll('tag.form').sort(), ['conjecture', 'open-question'])
      assert.deepEqual(params.getAll('tag.status'), ['unproved'])
      assert.equal(params.get('literatureSolution'), 'unrecorded')
      assert.equal(params.get('q'), 'graph')
      assert.equal(params.get('before'), before)
      return Response.json({ problems: [], nextBefore: null, previousAfter: null })
    }
    await browseProblems(locale, route.filters, new AbortController().signal, request)
    assert.equal(catalogRoute(href + '&literatureSolution=any').invalidTags, true)
  }
})

const proofSha = '0123456789abcdef0123456789abcdef01234567'
const inscription: ProofInscription = {
  verdict: 'proved', proofSha, commitUrl: `${problem.repository.url}/commit/${proofSha}`,
  runId: '123', runAttempt: 2, runUrl: `${problem.repository.url}/actions/runs/123/attempts/2`,
  pullRequestNumber: '7', pullRequestUrl: `${problem.repository.url}/pull/7`,
  author: { githubId: '42', login: 'ada' }, verifiedAt: '2026-12-07T00:15:30Z',
}

test('inscriptions may be absent and both verified verdicts may have a named or unknown author', () => {
  for (const status of ['unproved', 'proved', 'disproved'] as const) {
    assert.equal(validInscription(undefined, status), true, status)
  }
  for (const verdict of ['proved', 'disproved'] as const) {
    for (const author of [inscription.author, null]) {
      assert.equal(validInscription({ ...inscription, verdict, author }, verdict), true)
    }
  }
})

test('inscriptions reject an unsettled or mismatched status and malformed receipt fields', () => {
  assert.equal(validInscription(inscription, 'unproved'), false)
  assert.equal(validInscription(inscription, 'disproved'), false)
  for (const [label, fields] of Object.entries({
    'bad SHA': { proofSha: '0123456789ab' },
    'invalid verification date': { verifiedAt: 'yesterday' },
    'empty GitHub login': { author: { githubId: '42', login: '' } },
    'fractional run attempt': { runAttempt: 1.5 },
  })) {
    assert.equal(validInscription({ ...inscription, ...fields }, 'proved'), false, label)
  }
})

test('inscription metadata uses the UTC calendar day and the first 12 SHA characters', () => {
  assert.equal(inscriptionDate(inscription), '2026-12-07')
  assert.equal(inscriptionDate({ verifiedAt: '2026-12-06T19:15:30-05:00' }), '2026-12-07')
  assert.equal(shortSha(proofSha), '0123456789ab')
})

test('catalog list and detail accept the initial status and both terminal outcomes', async () => {
  const signal = new AbortController().signal
  for (const status of ['unproved', 'proved', 'disproved'] as const) {
    const detail = { ...problem, status }
    const summary = { problemId: detail.problemId, title: detail.title, tags: detail.tags, status }
    const page = { problems: [summary], nextBefore: null, previousAfter: null }
    const filters = catalogRoute(catalogHref('en', { ...allProblems, tags: [{ category: 'status', key: status }] })).filters
    assert.deepEqual(await browseProblems('en', filters, signal, async () => Response.json(page)), page)
    assert.deepEqual(await readProblem('en', detail.problemId, signal, undefined, async () => Response.json(detail)), detail)
  }
})

test('catalog list and detail preserve valid inscriptions and reject malformed ones', async () => {
  const signal = new AbortController().signal
  const summary = { problemId: problem.problemId, title: problem.title, tags: problem.tags, status: 'proved' }
  const detail = { ...problem, ...summary, inscription }
  const page = { problems: [{ ...summary, inscription }], nextBefore: null, previousAfter: null }
  const browse = (payload: unknown) => browseProblems('en', allProblems, signal, async () => Response.json(payload))
  const read = (payload: unknown) => readProblem('en', problem.problemId, signal, undefined, async () => Response.json(payload))
  assert.deepEqual(await browse(page), page)
  assert.deepEqual(await read(detail), detail)

  const malformed = { ...inscription, proofSha: 'invalid' }
  await assert.rejects(browse({ ...page, problems: [...page.problems, { ...summary, inscription: malformed }] }), /Invalid proof inscription/)
  await assert.rejects(read({ ...detail, inscription: malformed }), /Invalid proof inscription/)
})

test('problem detail keeps valid charted works and leaves an absent list absent', async () => {
  const signal = new AbortController().signal
  const read = (payload: unknown) => readProblem('en', problem.problemId, signal, undefined, async () => Response.json(payload))
  const work = { workId: 'arxiv.2401.01234', title: 'Upstream work', locator: 'Thm 2', confirmed: false }
  assert.deepEqual((await read({ ...problem, chartedWorks: [work, { workId: '../x', title: 'bad', confirmed: true }] })).chartedWorks, [work])
  assert.deepEqual((await read({ ...problem, chartedWorks: 'invalid' })).chartedWorks, [])
  assert.equal('chartedWorks' in await read(problem), false)
})

test('catalog list and detail reject unsupported verdicts before rendering', async () => {
  const signal = new AbortController().signal
  const filters = catalogRoute('/en/problems?status=all').filters
  const summary = { problemId: problem.problemId, title: problem.title, tags: problem.tags, status: problem.status }
  for (const status of ['conflicting', 'all', undefined]) {
    const page = { problems: [summary, { ...summary, status }], nextBefore: null, previousAfter: null }
    await assert.rejects(browseProblems('en', filters, signal, async () => Response.json(page)), /unsupported proof status/)
    await assert.rejects(readProblem('en', problem.problemId, signal, undefined,
      async () => Response.json({ ...problem, status })), /unsupported proof status/)
  }
})

test('problem detail and evidence pages fetch the selected language for the same identifier', async () => {
  const signal = new AbortController().signal
  const origin = new URL(problemHref('en', problem.problemId), 'https://app.test')
  for (const [language, cursors] of [
    ['en', undefined], ['zh', undefined], ['zh', { proofBefore: 'a'.repeat(40) }], ['zh', { disproofBefore: 'b'.repeat(40) }],
  ] as const) {
    const url = new URL(languageLocation(origin, language), origin)
    const { locale } = resolveRoute(url, null)
    const { identifier } = problemRoute(url)
    assert.equal(identifier, problem.problemId)
    const response = { ...problem, title: language === 'zh' ? '二是偶数' : problem.title }
    const detail = await readProblem(locale, identifier, signal, cursors, async input => {
      const requested = new URL(String(input), origin)
      assert.equal(requested.pathname, '/api/v1/problems/' + problem.problemId)
      assert.deepEqual(Object.fromEntries(requested.searchParams), { locale: language, ...cursors })
      return Response.json(response)
    })
    assert.deepEqual(detail, response)
  }
})

test('canonical problem links and page cursors preserve the exact long identifier', () => {
  const identifier = 'L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo'
  assert.equal(catalogRoute(problemHref('en', identifier)).identifier, identifier)
  const hash = catalogHref('en', { q: '', tags: [{ category: 'status', key: 'disproved' }], before: identifier })
  assert.deepEqual(catalogRoute(hash).filters, { q: '', tags: [{ category: 'status', key: 'disproved' }], before: identifier, after: undefined })
  assert.equal(catalogRoute(problemHref('en', identifier.toLowerCase())).identifier, undefined)
  assert.equal(catalogRoute(problemHref('en', identifier.replace('20261202', '20260230'))).identifier, undefined)
  assert.equal(catalogRoute(problemHref('en', identifier.replace('120102', '240102'))).identifier, undefined)
  assert.equal(catalogRoute(problemHref('en', identifier.replace('EveryEvenIntegerAboveTwo', '123'))).identifier, undefined)
  for (const size of [4, 6, 8, 10, 12, 14, 16]) {
    const extended = identifier.replace('ABCD', 'A'.repeat(size))
    assert.equal(catalogRoute(problemHref('en', extended)).identifier, extended)
  }
  for (const suffix of ['ABC', 'ABCDE', 'abcd', 'GBCD', 'A'.repeat(18)]) {
    assert.equal(catalogRoute(problemHref('en', identifier.replace('ABCD', suffix))).identifier, undefined)
  }
})

test('catalog search sends each subject once and preserves the exact search identifier and page cursor', async () => {
  const hash = '#problems?status=all&q=L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo&subject=Physics&subject=Statistics&subject=Physics&before=L4H-20261202-120103-FEDCBA-AnotherStatement'
  const link = new URL('https://app.test/en/' + hash)
  const localized = new URL(languageLocation(link, 'zh'), link)
  assert.equal(resolveRoute(localized, 'en').page, 'problems')
  assert.equal(localized.pathname + localized.search, '/zh/' + hash.slice(1))
  assert.equal(localized.hash, '')
  const controller = new AbortController()
  const request: typeof fetch = async (url, options) => {
    assert.equal(url, '/api/v1/problems?locale=zh&tag.status=all&q=L4H-20261202-120102-ABCD-EveryEvenIntegerAboveTwo&subject=Physics&subject=Statistics&before=L4H-20261202-120103-FEDCBA-AnotherStatement')
    assert.equal(options?.signal, controller.signal)
    return Response.json({ problems: [], nextBefore: null, previousAfter: null })
  }
  assert.deepEqual(await browseProblems(resolveRoute(localized, 'en').locale, problemRoute(localized).filters, controller.signal, request),
    { problems: [], nextBefore: null, previousAfter: null })
})

test('published tag links preserve long keys, reset cursors and respect the combined filter limit', () => {
  const longKey = 'A'.repeat(177) + ' + & = # ? %\uFEFF'
  const longestLegacyKey = '🧮'.repeat(80)
  assert.equal(new TextEncoder().encode(longKey).length, maxTagKeyBytes)
  const initial = catalogRoute('/en/problems?status=all&before=' + problem.problemId).filters
  const first = { category: 'subject', key: longKey } as const
  const href = addTagFilter('en', initial, first)
  assert.ok(href)
  const filtered = catalogRoute(href).filters
  assert.deepEqual(filtered, { ...initial, tags: [first], before: undefined })
  assert.equal(addTagFilter('en', filtered, first), undefined)
  const legacyTag = { category: 'collection', key: longestLegacyKey } as const
  const combined = addTagFilter('en', filtered, legacyTag)
  assert.ok(combined)
  assert.deepEqual(catalogRoute(combined).filters.tags, [first, legacyTag])
  assert.equal(addTagFilter('en', initial, { category: 'subject', key: 'A'.repeat(193) }), undefined)
  const atLimit = { ...filtered, tags: [...filtered.tags, ...Array.from('甲乙丙丁戊己庚', key => ({ category: 'legacy' as const, key }))] }
  assert.equal(addTagFilter('en', atLimit, legacyTag), undefined)
})

test('paper administration URLs preserve status and round pagination across languages', () => {
  const suffix = '/admin/papers?status=returned&before=aaaaaaaaaaaaaaaaaaaaaaaa'
  const url = new URL('https://app.test/zh' + suffix)
  assert.equal(pageHref('zh', 'admin/papers'), '/zh/admin/papers')
  assert.equal(isPortalPath(url.pathname), true)
  assert.equal(resolveRoute(url, 'en').page, 'admin/papers')
  assert.equal(languageLocation(url, 'en'), '/en' + suffix)
})
