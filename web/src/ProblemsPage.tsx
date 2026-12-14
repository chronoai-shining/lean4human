import { problemAction, solutionHistoryRole } from './browserPolicy.ts'
import { useEffect, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import {
  ArrowLeft, ArrowRight, ArrowUpRight, BookOpen, Check, ChevronDown,
  Award, BadgeCheck, Code2, FileSearch, GitCommitHorizontal, ListFilter, Orbit, Search, SlidersHorizontal, X,
} from 'lucide-react'
import { contributionTermsHref, paperHref } from './paperRoutes'
import { MathText } from './MathText'
import { LeanCode } from './LeanCode'
import { SkillInvocation } from './SkillInvocation'
import { messages } from './messages'
import { navigateTo, pageHref, type Locale } from './locale'
import problemFormulas from './problemFormulas.json'
import {
  addTagFilter, allProblems, editorialCategories, browseProblems, CatalogError, catalogCollections, catalogHref, attributionCorrectionHref, citedDeclarations, contributionEvidence, contributionHref, contributionPrompt, literatureRoleLabel, maxTagKeyBytes,
  problemFormula, problemHref, problemRoute, readProblem, readTags, removeTagFilter, selectedTag, sameTag, tagCategories, tagName, tagOptions,
} from './problems'
import type { ProblemDetail, ProblemFilters, ProblemPage, Proof, TagCategory } from './problems'
import { CategoryIcon, OriginByline, ProblemContext, ProblemTags, ProblemTime, TagIcon } from './ProblemContext'
import { DetailVote } from './ProblemVote'
import { DetailInscriptionPlaque, FirstAuthorLogin, InlineInscriptionBadge, UnclaimedVeinBanner, fillTemplate } from './DiscoveryInscription'
import type { BrowserAccount } from './useBrowserAccount'
import './problems.css'

export function useCatalogRequest<T>(load: (signal: AbortSignal) => Promise<T>) {
  const [result, setResult] = useState<{ data: T } | { error: unknown }>()
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    const request = new AbortController()
    void load(request.signal).then(
      data => { if (!request.signal.aborted) setResult({ data }) },
      error => { if (!request.signal.aborted) setResult({ error }) },
    )
    return () => request.abort()
  }, [load, attempt])
  const retry = () => { setResult(undefined); setAttempt(n => n + 1) }
  return { result, retry }
}

export function ProblemsPage({ locale, url, account }: { locale: Locale; url: URL; account: BrowserAccount }) {
  const route = problemRoute(url)
  if (route.rawIdentifier !== undefined) {
    return <ProblemArticle key={url.pathname} account={account} identifier={route.identifier} locale={locale} contribute={route.contribute} />
  }
  if (route.invalidTags) {
    const t = messages(locale, 'problems')
    return <main className="catalog-frame"><div className="catalog-message" role="alert">
      <h1>{t.invalid}</h1><a href={catalogHref(locale, allProblems)}>{t.clear}</a>
    </div></main>
  }
  return <ProblemIndex locale={locale} filters={route.filters} />
}

function ProblemIndex({ locale, filters }: { locale: Locale; filters: ProblemFilters }) {
  const t = messages(locale, 'problems')
  const start = { ...filters, before: undefined, after: undefined }
  const activeQuery = catalogHref(locale, filters)
  return <main className="problem-index catalog-frame">
    <header className="catalog-heading">
      <div className="catalog-title">
        <h1>{t.title}</h1>
        <p>{t.catalogSubtitle}</p>
      </div>
      <SearchForm key={filters.q} locale={locale} filters={start} />
    </header>
    <a className="catalog-skip" href="#catalog-results">{t.browse}</a>
    <aside className="catalog-filters" aria-label={t.filters}>
      <TagPicker key={JSON.stringify([locale, filters.tags])} locale={locale} filters={start} />
    </aside>
    <section className="catalog-results" id="catalog-results" tabIndex={-1} aria-label={t.index}>
      <CatalogResults key={activeQuery} locale={locale} filters={filters} />
    </section>
  </main>
}

function SearchForm({ locale, filters }: { locale: Locale; filters: ProblemFilters }) {
  const t = messages(locale, 'problems')
  const [query, setQuery] = useState(filters.q)
  function search(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    navigateTo(catalogHref(locale, { ...filters, q: query.trim() }))
  }
  return <form className="catalog-search" onSubmit={search} role="search" aria-label={t.search}>
    <Search size={18} aria-hidden="true" />
    <input type="search" aria-label={t.searchHint} placeholder={t.searchHint}
      maxLength={120} value={query} onChange={event => setQuery(event.target.value)} />
    <button type="submit">{t.search}</button>
  </form>
}

function TagPicker({ locale, filters }: { locale: Locale; filters: ProblemFilters }) {
  const t = messages(locale, 'problems')
  const [load] = useState(() => (signal: AbortSignal) => readTags(locale, filters, signal))
  const { result, retry } = useCatalogRequest(load)
  const available = result && 'data' in result ? result.data : []
  const [category, setCategory] = useState<TagCategory>('subject')
  const [manualKey, setManualKey] = useState('')
  const manualHref = addTagFilter(locale, filters, { category, key: manualKey })
  const collections = catalogCollections(available)
  const hasSelection = Boolean(filters.tags.length || filters.literatureSolution)
  const literatureSolutionIcon = <FileSearch className="catalog-symbol" size={15} aria-hidden="true" />
  const literatureSolutionHref = catalogHref(locale, {
    ...filters, literatureSolution: filters.literatureSolution ? undefined : 'unrecorded',
  })
  const [expanded, setExpanded] = useState(false)

  return <div className="catalog-tag-picker">
    <div className="catalog-filter-bar">
      <div className="catalog-selection">
        <h2><ListFilter size={15} aria-hidden="true" />{t.selectedTags}</h2>
        {hasSelection ? <ul className="catalog-tags">
          {filters.literatureSolution && <li>
            <a href={literatureSolutionHref} aria-label={t.remove.replace('{tag}', t.noLiteratureSolution)}>
              {literatureSolutionIcon}{t.noLiteratureSolution}<X size={13} aria-hidden="true" />
            </a>
          </li>}
          {filters.tags.map(filter => {
            const tag = filter.category === 'legacy'
              ? selectedTag(available.filter(option => editorialCategories.some(group => group === option.category)), filter.key)
              : selectedTag(available, filter.key, filter.category)
            const label = tag ? tagName(tag, locale) : filter.key
            return <li key={filter.category + ':' + filter.key}>
              <a href={removeTagFilter(locale, filters, filter)} aria-label={t.remove.replace('{tag}', () => label)}>
                <TagIcon category={tag?.category ?? filter.category} tagKey={tag?.key ?? filter.key} />
                {label}<X size={13} aria-hidden="true" />
              </a>
            </li>
          })}
        </ul> : <span>{t.all}</span>}
        {hasSelection && <a className="catalog-text-link" href={catalogHref(locale, { ...allProblems, q: filters.q })}>{t.clearTags}</a>}
      </div>
      <nav className="catalog-shortcuts" aria-label={t.collection}>{collections.map(({ name, tags, literatureSolution }) => {
        const current = literatureSolution === filters.literatureSolution && tags.length === filters.tags.length && tags.every(tag => filters.tags.some(filter => sameTag(tag, filter)))
        return <a key={name} href={catalogHref(locale, { q: filters.q, tags, literatureSolution })} aria-current={current ? 'true' : undefined}>{t[name]}</a>
      })}</nav>
      <button type="button" className="catalog-filter-toggle" aria-expanded={expanded} aria-controls="catalog-filter-drawer"
        onClick={() => setExpanded(open => !open)}>
        <SlidersHorizontal size={15} aria-hidden="true" />{t.filters}<ChevronDown size={15} aria-hidden="true" />
      </button>
    </div>
    <div className="catalog-filter-drawer" id="catalog-filter-drawer" hidden={!expanded}>
      {!result && <p role="status">{t.loadingTags}</p>}
      <div className="catalog-tag-groups">
        {tagCategories.map(group => {
          const choices = tagOptions(available.filter(tag => tag.category === group), locale)
          if (!choices.length && group !== 'background') return null
          return <div className="catalog-tag-group" key={group} data-wide={choices.length > 6 ? 'true' : undefined}>
            <h3 id={'group-' + group}><CategoryIcon category={group} />{t[group]}</h3>
            <ul className="catalog-tags" aria-labelledby={'group-' + group}>
              {group === 'background' && <li>
                <a href={literatureSolutionHref} aria-current={filters.literatureSolution ? 'true' : undefined}>
                  {literatureSolutionIcon}{t.noLiteratureSolution}{filters.literatureSolution && <Check size={13} aria-hidden="true" />}
                </a>
              </li>}
              {choices.map(({ tag, label }) => {
                const selected = filters.tags.find(filter => sameTag(tag, filter))
                const href = selected ? removeTagFilter(locale, filters, selected) : addTagFilter(locale, filters, tag)
                return <li key={tag.key}>{href ? <a href={href} aria-current={selected ? 'true' : undefined}>
                  <TagIcon category={group} tagKey={tag.key} />{label}{selected && <Check size={13} aria-hidden="true" />}
                </a> : <span><TagIcon category={group} tagKey={tag.key} />{label}</span>}</li>
              })}
            </ul>
          </div>
        })}
      </div>
      <div className="catalog-filter-footer">
        {result && 'error' in result && <p role="alert">{t.tagsUnavailable} <button type="button" onClick={retry}>{t.retry}</button></p>}
        <details className="catalog-manual">
          <summary>{t.tagExact}</summary>
          <form className="catalog-tag-form" onSubmit={event => {
            event.preventDefault()
            if (manualHref) navigateTo(manualHref)
          }}>
            <select aria-label={t.tagCategory} value={category} onChange={event => setCategory(event.target.value as TagCategory)}>
              {editorialCategories.map(group => <option key={group} value={group}>{t[group]}</option>)}
            </select>
            <input aria-label={t.tagExact} value={manualKey} maxLength={maxTagKeyBytes} onChange={event => setManualKey(event.target.value)} />
            <button type="submit" disabled={!manualHref}>{t.add}</button>
          </form>
        </details>
      </div>
    </div>
  </div>
}

function CatalogResults({ locale, filters }: { locale: Locale; filters: ProblemFilters }) {
  const t = messages(locale, 'problems')
  const [load] = useState(() => (signal: AbortSignal) => browseProblems(locale, filters, signal))
  const { result, retry } = useCatalogRequest<ProblemPage>(load)
  if (!result) return <div className="catalog-message" role="status"><p>{t.loading}</p></div>
  if ('error' in result) {
    const invalid = result.error instanceof CatalogError && result.error.status === 400
    return <div className="catalog-message" role="alert">
      <h3>{invalid ? t.invalid : t.unavailable}</h3>
      {invalid ? <a href={catalogHref(locale, allProblems)}>{t.clear} <ArrowRight size={15} aria-hidden="true" /></a>
        : <button onClick={retry}>{t.retry}</button>}
    </div>
  }
  if (!result.data.problems.length) {
    const narrowed = Boolean(filters.q || filters.tags.length || filters.literatureSolution || filters.before || filters.after)
    return <div className="catalog-message" role="status">
      <BookOpen size={24} aria-hidden="true" />
      <h3>{narrowed ? t.noMatches : t.allEmpty}</h3>
      {narrowed
        ? <a href={catalogHref(locale, allProblems)}>{t.viewAll} <ArrowRight size={15} aria-hidden="true" /></a>
        : <p>{t.emptyNote}</p>}
    </div>
  }
  const { problems, previousAfter, nextBefore } = result.data
  return <>
    <div className="catalog-columns" aria-hidden="true">
      <span>{t.proposition}</span><span>{t.tags}</span>
    </div>
    <ol className="catalog-list" aria-label={t.index}>
      {problems.map(problem => <CatalogRow key={problem.problemId} problem={problem} locale={locale} filters={filters} />)}
    </ol>
    {(previousAfter || nextBefore) && <nav className="catalog-pagination" aria-label={t.pagination}>
      {previousAfter && <a href={catalogHref(locale, { ...filters, before: undefined, after: previousAfter })}><ArrowLeft size={15} aria-hidden="true" />{t.previous}</a>}
      {nextBefore && <a href={catalogHref(locale, { ...filters, before: nextBefore, after: undefined })}>{t.next}<ArrowRight size={15} aria-hidden="true" /></a>}
    </nav>}
  </>
}

function CatalogRow({ problem, locale, filters }: {
  problem: ProblemPage['problems'][number]; locale: Locale; filters: ProblemFilters
}) {
  const t = messages(locale, 'problems')
  const [preview, setPreview] = useState<'unopened' | 'open' | 'closed'>('unopened')
  const expanded = preview === 'open'
  const href = problemHref(locale, problem.problemId)
  const panelId = 'preview-' + problem.problemId
  const toggleText = expanded ? t.hidePreview : t.showPreview
  return <li className="catalog-row">
    <div className="catalog-row-summary">
      <div className="catalog-row-main">
        <a href={href} className="catalog-row-link"><strong>{problem.title}</strong></a>
        <OriginByline locale={locale} origin={problem.literature?.origin} articleHref={href} />
        <ProblemContext literature={problem.literature} locale={locale} status={problem.status} />
        <InlineInscriptionBadge locale={locale} status={problem.status} inscription={problem.inscription} />
        <div className="catalog-row-record">
          <span className="catalog-identifier" title={problem.problemId}>{problem.problemId}</span>
          <ProblemTime locale={locale} label={t.publishedAt} value={problem.publishedAt} />
        </div>
      </div>
      <ProblemTags tags={problem.tags} literature={problem.literature} locale={locale} filters={filters} />
      <div className="catalog-row-actions">
        <button type="button" aria-expanded={expanded} aria-controls={panelId}
          aria-label={toggleText + ' · ' + problem.title}
          onClick={() => setPreview(expanded ? 'closed' : 'open')}>{toggleText}</button>
      </div>
    </div>
    <div id={panelId} className="catalog-preview" hidden={!expanded}>
      {preview !== 'unopened' && <ProblemPreview locale={locale} identifier={problem.problemId} />}
    </div>
  </li>
}

function ProblemPreview({ locale, identifier }: { locale: Locale; identifier: string }) {
  const t = messages(locale, 'problems')
  const [load] = useState(() => (signal: AbortSignal) => readProblem(locale, identifier, signal))
  const { result, retry } = useCatalogRequest(load)
  if (!result) return <p role="status">{t.previewLoading}</p>
  if ('error' in result) {
    if (result.error instanceof CatalogError && result.error.status === 404) return <p role="status">{t.missing}</p>
    return <>
      <p role="alert">{t.previewUnavailable}</p>
      <button className="catalog-more" type="button" onClick={retry}>{t.retry}</button>
    </>
  }
  const { statement, assumptions } = result.data
  return <>
    <h3>{t.statement}</h3>
    <MathText text={statement} />
    {assumptions && <>
      <h3>{t.assumptions}</h3>
      <MathText text={assumptions} />
    </>}
    <a className="catalog-text-link" href={problemHref(locale, identifier)}>
      {t.openProblem}<ArrowRight size={15} aria-hidden="true" />
    </a>
  </>
}

function ProblemArticle({ identifier, locale, contribute, account }: {
  identifier?: string; locale: Locale; contribute: boolean; account: BrowserAccount
}) {
  const t = messages(locale, 'problems')
  const [load] = useState(() => (signal: AbortSignal) =>
    identifier ? readProblem(locale, identifier, signal) : Promise.reject(new CatalogError(404)))
  const { result, retry } = useCatalogRequest(load)
  useEffect(() => {
    // Shared links may arrive before the asynchronous article has mounted.
    const anchor = location.hash.slice(1)
    if (result && 'data' in result && !contribute && (['proofs', 'disproofs', 'statement', 'sources'].includes(anchor) || /^reference-[1-9]\d*$/.test(anchor))) {
      const heading = document.getElementById(anchor)
      heading?.focus({ preventScroll: true })
      heading?.scrollIntoView()
    }
  }, [result, contribute])
  const back = <a className="catalog-back" href={pageHref(locale, 'problems')}><ArrowLeft size={15} aria-hidden="true" />{t.index}</a>
  if (!result || 'error' in result) {
    const missing = result?.error instanceof CatalogError && result.error.status === 404
    return <main className="catalog-frame catalog-article">
      {back}
      <div className="catalog-message" role={result && !missing ? 'alert' : 'status'}>
        <h1>{!result ? t.loading : missing ? t.missing : t.unavailable}</h1>
        {result && !missing && <button onClick={retry}>{t.retry}</button>}
      </div>
    </main>
  }
  const problem = result.data
  if (contribute) return <ProofContribution key={locale} locale={locale} problem={problem} />
  const formula = problemFormula(problem, problemFormulas)
  const action = problemAction(problem.status !== 'unproved', problem.status === 'disproved')
  const disproof = action === 'disproofs'
  const settled = action !== 'contribute'
  const evidence = contributionEvidence(problem)
  const contributeUrl = contributionHref(locale, problem.problemId)
  const contributeLabel = problem.acceptedSolution ? t.updateSolution : t.contributeProof
  const hasSources = Boolean(problem.source || problem.references.length > 0)
  const plaque = !settled ? <UnclaimedVeinBanner locale={locale} />
    : problem.inscription ? <DetailInscriptionPlaque locale={locale} status={problem.status}
        inscription={problem.inscription} sourcesHref={hasSources ? '#sources' : undefined}
        problem={{ problemId: problem.problemId, title: problem.title, literature: problem.literature,
          source: problem.source, references: problem.references }} />
    : null
  return <main className="catalog-frame catalog-article">
    {back}
    <header className="problem-title">
      <h1>{problem.title}</h1>
      <OriginByline locale={locale} origin={problem.literature?.origin}
        locator={problem.literature?.origin && problem.references[problem.literature.origin.referenceIndex]?.locator} />
      <div className="problem-actions">
        <a className="primary-button" href={settled ? '#' + action : contributeUrl}>
          {settled ? (disproof ? t.viewDisproof : t.viewProof) : contributeLabel}<ArrowRight size={16} aria-hidden="true" />
        </a>
        {settled && <a className="catalog-text-link" href={contributeUrl}>{contributeLabel}</a>}
        {!settled && !problem.acceptedSolution && <DetailVote key={JSON.stringify(account.session?.user?.subject ?? null)} locale={locale}
              problemId={problem.problemId} title={problem.title} account={account} />}
      </div>
    </header>
    <div className="problem-detail-grid">
      <div className="problem-paper">
        <section><h2 id="statement" tabIndex={-1}>{t.statement}</h2><MathText text={problem.statement} /></section>
        {problem.assumptions && <section><h2>{t.assumptions}</h2><MathText text={problem.assumptions} /></section>}
        {formula && <section><h2>{t.formula}</h2><MathText text={String.raw`\[${formula}\]`} wrap /></section>}
        <section>
          <h2><Code2 size={19} aria-hidden="true" />{t.lean}</h2>
          <pre tabIndex={0}><LeanCode source={problem.leanStatement} /></pre>
          <a className="catalog-text-link" href={problem.repository.sourceUrl}>{t.pinnedSource}<ArrowUpRight size={15} aria-hidden="true" /></a>
        </section>
        {hasSources && <section>
          <h2 id="sources" tabIndex={-1}>{t.sources}</h2>
          {problem.source && <p>{problem.source}</p>}
          {problem.references.length > 0 && <ol className="problem-references" role="list">
            {problem.references.map((reference, index) => <li key={index} id={'reference-' + (index + 1)} tabIndex={-1}>
              <span>[{index + 1}]</span>
              <div>
                {reference.url ? <a className="catalog-text-link" href={reference.url}>{reference.citation}<ArrowUpRight size={14} aria-hidden="true" /></a> : reference.citation}
                {reference.locator && <> {reference.locator}</>}
                {reference.role && <span className="reference-role">{literatureRoleLabel(reference.role, reference.asOf, t)}</span>}
              </div>
            </li>)}
          </ol>}
        </section>}
        {problem.chartedWorks && problem.chartedWorks.length > 0 && <section className="problem-charted" aria-labelledby="charted-works">
          <h2 id="charted-works" tabIndex={-1}><Orbit size={19} aria-hidden="true" />{t.chartedWorksTitle}</h2>
          <p>{t.chartedWorksIntro}</p>
          <ul className="problem-charted-list" role="list">
            {problem.chartedWorks.map(work => <li key={work.workId}>
              <a className="catalog-text-link problem-charted-title" href={paperHref(locale, { directory: { view: 'work', workId: work.workId } })}>
                {work.title}<ArrowRight size={14} aria-hidden="true" />
              </a>
              <span className="problem-charted-meta">
                {work.locator && <span translate="no">{work.locator}</span>}
                {!work.confirmed && <span className="problem-charted-pending">{t.chartedWorkUnconfirmed}</span>}
                {work.sourceUrl && <a className="catalog-text-link" href={work.sourceUrl} target="_blank" rel="noopener noreferrer">
                  {t.chartedWorkSource}<ArrowUpRight size={14} aria-hidden="true" />
                </a>}
              </span>
            </li>)}
          </ul>
        </section>}
      </div>
      <aside className="problem-sidebar">
        {plaque}
        <section>
          <h2>{t.siteRecord}</h2>
          <p>{t[problem.status + 'Explanation']}</p>
          <ProblemContext literature={problem.literature} locale={locale} status={problem.status}
            citation={evidence && <a className="catalog-text-link" href={evidence.referenceHref}
              aria-label={t.claimSource.replace('{number}', String(evidence.referenceNumber))}>[{evidence.referenceNumber}]</a>} />
          {evidence && <a className="catalog-text-link" href={evidence.commitHref}>{t.verifiedContribution}<ArrowUpRight size={14} aria-hidden="true" /></a>}
          <SolutionAcceptance problem={problem} copy={t} locale={locale} />
          <a className="catalog-text-link" rel="noreferrer" href={attributionCorrectionHref(
            problem, import.meta.env.VITE_SOURCE_URL, t.attributionReportTitle, t.attributionReportPrompt,
          )}>{t.reportAttribution}<ArrowUpRight size={14} aria-hidden="true" /></a>
          <div className="problem-metadata">
            <ProblemTime locale={locale} label={t.publishedAt} value={problem.publishedAt} />
            <span className="catalog-identifier">{problem.problemId}</span>
            <ProblemTags tags={problem.tags} literature={problem.literature} locale={locale} />
          </div>
        </section>
        {settled && <ProofHistory locale={locale} problem={problem} disproof={disproof} />}
        {disproof && problem.proofs.length > 0 && <ProofHistory locale={locale} problem={problem} />}
        {!disproof && problem.disproofs.length > 0 && <ProofHistory locale={locale} problem={problem} disproof />}
        <section>
          <h2>{t.repositoryHeading}</h2>
          <a className="catalog-text-link" href={problem.repository.url}>{t.repository}<ArrowUpRight size={15} aria-hidden="true" /></a>
          <ProofReuse problem={problem} locale={locale} copy={t} />
          <dl><dt>{t.baseline}</dt><dd><code>{problem.target.baselineSha}</code></dd></dl>
        </section>
      </aside>
    </div>
  </main>
}

function ProofReuse({ problem, locale, copy }: { problem: ProblemDetail; locale: Locale; copy: Record<string, string> }) {
  const revision = problem.acceptedSolution?.mergeSha ?? problem.target.baselineSha
  return <div>
    <p>{copy.proofCredit}</p>
    <a href={problem.repository.url.replace(/\/$/, '') + '/blob/' + revision + '/LICENSE'}>{copy.proofLicense}</a>
    {' · '}<a href={contributionTermsHref(locale)}>{copy.contributionTerms}</a>
  </div>
}

function SolutionAcceptance({ problem, copy, locale }: { problem: ProblemDetail; copy: Record<string, string>; locale: Locale }) {
  const accepted = problem.acceptedSolution
  if (!accepted) return problem.status === 'unproved' ? null : <p className="solution-acceptance">{copy.unconfirmedMerge}</p>
  return <div className="solution-acceptance">
    <div className="solution-evidence">
      <strong>{fillTemplate(copy.firstAcceptedBy, 'author', <FirstAuthorLogin locale={locale} author={accepted} />)}</strong>
      <a className="catalog-text-link" href={accepted.pullRequestUrl}>{copy.pullRequest} #{accepted.pullRequestNumber}</a>
      <ProblemTime locale={locale} label={copy.pullRequestCreatedAt} value={accepted.pullRequestCreatedAt} />
      <a className="catalog-text-link" href={accepted.mergeUrl} title={accepted.mergeSha}>
        {copy.mergeCommit} <code>{accepted.mergeSha.slice(0, 12)}</code>
      </a>
    </div>
    <p>{copy.updateAccess}</p>
  </div>
}

function ProofContribution({ locale, problem }: { locale: Locale; problem: ProblemDetail }) {
  const t = messages(locale, 'problems')
  const prompt = contributionPrompt(problem, t)
  const cloneCommands = [
    'git clone YOUR_FORK_URL lean4human-proof',
    'cd lean4human-proof',
    'git remote add upstream ' + problem.repository.url,
    'git fetch upstream',
    'git remote set-head upstream --auto',
    'git switch -c feat/lean-proof upstream/HEAD',
  ].join('\n')
  return <main className="catalog-frame catalog-article">
    <a className="catalog-back" href={problemHref(locale, problem.problemId)}>
      <ArrowLeft size={15} aria-hidden="true" />{t.backToProblem}
    </a>
    <header className="problem-title">
      <h1>{problem.acceptedSolution ? t.updateSolution : t.contributeProof}</h1>
      <p className="contribution-problem-name">{problem.title}</p>
      <OriginByline locale={locale} origin={problem.literature?.origin} articleHref={problemHref(locale, problem.problemId)} />
      <span className="catalog-identifier">{problem.problemId}</span>
      <SolutionAcceptance problem={problem} copy={t} locale={locale} />
          <a className="catalog-text-link" rel="noreferrer" href={attributionCorrectionHref(
            problem, import.meta.env.VITE_SOURCE_URL, t.attributionReportTitle, t.attributionReportPrompt,
          )}>{t.reportAttribution}<ArrowUpRight size={14} aria-hidden="true" /></a>
    </header>
    <section className="contribution-stakes" aria-labelledby="stakes-heading">
      <h2 id="stakes-heading"><Award size={16} aria-hidden="true" />{t.stakesTitle}</h2>
      <p>{problem.status === 'unproved' ? t.stakesOpen : t.stakesSettled}</p>
      <InlineInscriptionBadge locale={locale} status={problem.status} inscription={problem.inscription} />
      <p className="contribution-stakes-note">{t.stakesHonesty}</p>
      <ProofReuse problem={problem} locale={locale} copy={t} />
    </section>
    <div className="contribution-grid">
      <section className="contribution-panel" aria-labelledby="agent-heading">
        <h2 id="agent-heading">{t.agentHeading}</h2>
        <p>{t.agentDescription}</p>
        <SkillInvocation locale={locale} label={t.agentHeading} prompt={prompt} />
      </section>
      <section className="contribution-panel" aria-labelledby="local-heading">
        <h2 id="local-heading">{t.localHeading}</h2>
        <a className="catalog-text-link" href={problem.repository.url}>
          {t.repository}<ArrowUpRight size={15} aria-hidden="true" />
        </a>
        <ol className="contribution-steps">
          <li>{t.cloneStep}<pre tabIndex={0}><code>{cloneCommands}</code></pre></li>
          <li>{t.solutionStep} <code>{problem.target.proofPath}</code></li>
          <li>{t.pushStep}<pre tabIndex={0}><code>git push -u origin HEAD</code></pre><p>{t.pullRequestStep}</p></li>
        </ol>
      </section>
    </div>
  </main>
}

function UsedDeclarations({ use, t }: { use: Proof['libraryUse']; t: Record<string, string> }) {
  const { declarations, unlisted } = citedDeclarations(use)
  if (declarations.length === 0) return null
  return <div className="evidence-declarations">
    <span>{t.usedDeclarations}</span>
    {declarations.map(declaration => declaration.url
      ? <a className="catalog-text-link" key={declaration.name} href={declaration.url}>
        <code translate="no">{declaration.name}</code><ArrowUpRight size={14} aria-hidden="true" />
      </a>
      : <code translate="no" key={declaration.name}>{declaration.name}</code>)}
    {unlisted > 0 && <span>{t.unlistedDeclarations.replace('{count}', String(unlisted))}</span>}
  </div>
}

function ProofHistory({ locale, problem, disproof = false }: { locale: Locale; problem: ProblemDetail; disproof?: boolean }) {
  const t = messages(locale, 'problems')
  const [proofs, setProofs] = useState<Proof[]>(disproof ? problem.disproofs : problem.proofs)
  const [cursor, setCursor] = useState(disproof ? problem.nextDisproofBefore : problem.nextProofBefore)
  const [loading, setLoading] = useState(false)
  const [failed, setFailed] = useState(false)
  const active = useRef<AbortController | null>(null)
  useEffect(() => () => active.current?.abort(), [])
  async function more() {
    if (!cursor || active.current) return
    const request = new AbortController()
    active.current = request
    setLoading(true)
    setFailed(false)
    try {
      const next = await readProblem(locale, problem.problemId, request.signal,
        disproof ? { disproofBefore: cursor } : { proofBefore: cursor })
      if (request.signal.aborted) return
      setProofs(previous => [...previous, ...(disproof ? next.disproofs : next.proofs)])
      setCursor(disproof ? next.nextDisproofBefore : next.nextProofBefore)
    } catch {
      if (!request.signal.aborted) setFailed(true)
    } finally {
      if (!request.signal.aborted) setLoading(false)
      active.current = null
    }
  }
  return <section>
    <h2 id={disproof ? 'disproofs' : 'proofs'} tabIndex={-1}>{disproof ? t.disproofHistory : t.history}</h2>
    <a className="catalog-text-link evidence-return" href="#statement">{t.backToStatement}</a>
    {proofs.length === 0 ? <p>{t.evidenceEmpty}</p> : <ul className="problem-history">
      {proofs.map(proof => {
        const role = solutionHistoryRole(Boolean(problem.inscription?.proofSha), proof.proofSha === problem.inscription?.proofSha)
        return <li key={proof.proofSha} data-role={role}>
        {role !== 'unsettled' && <span className="evidence-role" data-role={role}>
          {role === 'first' ? <Award size={13} aria-hidden="true" /> : <BadgeCheck size={13} aria-hidden="true" />}
          {role === 'first' ? t.historyRoleFirst : t.historyRoleFollowup}
        </span>}
        {proof.pullRequestUrl && <div className="evidence-pr">
          <a className="catalog-text-link" href={proof.pullRequestUrl}>
            {t.pullRequest}{proof.pullRequestNumber && ' #' + proof.pullRequestNumber}<ArrowUpRight size={14} aria-hidden="true" />
          </a>
          {/* Later provers may have no accepted first solution, so no profile link. */}
          {proof.author && <span>{t.prBy} <bdi translate="no">@{proof.author.login}</bdi></span>}
          <ProblemTime locale={locale} label={t.pullRequestCreatedAt} value={proof.pullRequestCreatedAt} />
        </div>}
        <a className="catalog-text-link" href={proof.commitUrl} title={proof.proofSha} aria-label={t.commit + ' ' + proof.proofSha}>
          <GitCommitHorizontal size={16} aria-hidden="true" /><code>{proof.proofSha.slice(0, 12)}</code><ArrowUpRight size={14} aria-hidden="true" />
        </a>
        {proof.trureturingRevision && <a className="catalog-text-link" href={'https://github.com/the-omega-institute/trureturing/commit/' + proof.trureturingRevision}
          title={proof.trureturingRevision} aria-label={t.upstreamCommit + ' ' + proof.trureturingRevision}>
          {t.upstreamCommit} <code>{proof.trureturingRevision.slice(0, 12)}</code><ArrowUpRight size={14} aria-hidden="true" />
        </a>}
        <UsedDeclarations use={proof.libraryUse} t={t} />
        {proof.runUrl && <a className="catalog-text-link evidence-run" href={proof.runUrl}>
          {t.run}{proof.runId && ' ' + proof.runId}{proof.runAttempt && ' · ' + t.attempt.replace('{number}', String(proof.runAttempt))}
          <ArrowUpRight size={14} aria-hidden="true" />
        </a>}
      </li>
      })}
    </ul>}
    {failed && <p role="alert">{t.unavailable}</p>}
    {cursor && <button className="catalog-more" onClick={() => void more()} disabled={loading}>
      {loading ? t.loading : failed ? t.retry : disproof ? t.moreDisproofs : t.more}
    </button>}
  </section>
}
