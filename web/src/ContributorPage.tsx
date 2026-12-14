import { outsideBoardCounts } from './leaderboard'
import { useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowUpRight, BookOpen, GitCommitHorizontal, GitPullRequest, PlayCircle, ShieldCheck } from 'lucide-react'
import { contributorView } from './browserPolicy.ts'
import { readContributorProfile, type ContributorWork, type PublicContributorProfile } from './contributors'
import { HonorCategoryPill, VerdictBadge, fillTemplate, stampOf } from './DiscoveryInscription'
import { contributorHref, formatEventTime, pageHref, validGitHubId, type Locale } from './locale'
import { messages } from './messages'
import { OriginByline, ProblemContext } from './ProblemContext'
import { problemHref, shortSha } from './problems'
import { ShareHonorBar } from './ShareHonorBar'
import { canonicalSiteUrl } from './trophyCard'
import './contributor.css'

type Copy = Record<string, string>
type Feed = { profile: PublicContributorProfile; works: ContributorWork[]; nextBefore?: string }
type Loaded = { id: string; locale: Locale; attempt: number; result: 'invalid' | 'not_found' | 'error' | Feed }

function appendWorks(current: ContributorWork[], next: ContributorWork[]) {
  const seen = new Set(current.map(work => work.problemId))
  return [...current, ...next.filter(work => !seen.has(work.problemId))]
}

function WorkPlaque({ work, locale, copy }: { work: ContributorWork; locale: Locale; copy: Copy }) {
  const problemCopy = messages(locale, 'problems')
  const { inscription } = work
  const href = problemHref(locale, work.problemId)
  const verified = formatEventTime(locale, inscription.verifiedAt)
  const run = inscription.runAttempt && inscription.runAttempt > 0
    ? problemCopy.inscriptionRunAttempt.replace('{number}', String(inscription.runAttempt)) : problemCopy.inscriptionRun
  return <article className="contributor-plaque" data-verdict={work.status} aria-labelledby={'work-' + work.problemId}>
    <div className="contributor-plaque-bar">
      <VerdictBadge locale={locale} verdict={work.status} />
      <HonorCategoryPill locale={locale} category={work.category} otherSourceForm={work.otherSourceForm} />
      <span className="contributor-plaque-id" title={work.problemId} translate="no">{stampOf(work.problemId)}</span>
    </div>
    <a className="contributor-plaque-title" id={'work-' + work.problemId} href={href}>{work.title}</a>
    <OriginByline locale={locale} literature={work.literature} articleHref={href} />
    <ProblemContext literature={work.literature} locale={locale} status={work.status} />
    {verified && <span className="contributor-plaque-time">
      {fillTemplate(copy.verifiedAt, 'date', <time dateTime={inscription.verifiedAt}>{verified}</time>)}
    </span>}
    <ul className="contributor-evidence">
      <li><a href={inscription.commitUrl} title={inscription.proofSha}>
        <GitCommitHorizontal size={14} aria-hidden="true" />{problemCopy.inscriptionCommit} <code>{shortSha(inscription.proofSha)}</code>
        <ArrowUpRight size={12} aria-hidden="true" />
      </a></li>
      {inscription.pullRequestUrl && inscription.pullRequestNumber && <li><a href={inscription.pullRequestUrl}>
        <GitPullRequest size={14} aria-hidden="true" />{problemCopy.inscriptionPr.replace('{number}', inscription.pullRequestNumber)}
        <ArrowUpRight size={12} aria-hidden="true" />
      </a></li>}
      {inscription.runUrl && <li><a href={inscription.runUrl}>
        <PlayCircle size={14} aria-hidden="true" />{run}<ArrowUpRight size={12} aria-hidden="true" />
      </a></li>}
    </ul>
  </article>
}

function Identity({ profile, copy }: { profile: PublicContributorProfile; copy: Copy }) {
  return <>
    <div className="contributor-identity">
      <span className="contributor-id" translate="no">{copy.contributorGitHubId.replace('{id}', profile.githubId)}</span>
      <a className="contributor-external" href={'https://github.com/' + encodeURIComponent(profile.login)} target="_blank" rel="noreferrer">
        {copy.contributorGitHub}<ArrowUpRight size={13} aria-hidden="true" />
      </a>
    </div>
    <p className="contributor-lede">{copy.contributorLede}</p>
  </>
}

function Profile({ feed, locale, copy, more }: {
  feed: Feed; locale: Locale; copy: Copy; more: { state: 'idle' | 'loading' | 'error'; announcement: string; load: () => void }
}) {
  const number = new Intl.NumberFormat(locale)
  const { profile, works, nextBefore } = feed
  const summary = [
    ['summaryAccepted', profile.summary.acceptedSolutions],
    ['formalizations', profile.summary.formalizations],
    ['openResolutions', profile.summary.openResolutions],
    ...outsideBoardCounts(profile.summary),
    ['summaryProved', profile.summary.proved],
    ['summaryDisproved', profile.summary.disproved],
  ] as const
  return <>
    <dl className="contributor-ledger" aria-label={copy.contributorSummary}>
      {summary.map(([key, value]) => <div key={key}><dt>{copy[key]}</dt><dd>{number.format(value)}</dd></div>)}
    </dl>
    <ShareHonorBar variant="featured" subject={{
      kind: 'contributor', locale, githubId: profile.githubId, login: profile.login, summary: profile.summary,
      featured: works[0] ? { problemId: works[0].problemId, title: works[0].title, verdict: works[0].status } : undefined,
      canonicalUrl: canonicalSiteUrl(contributorHref(locale, profile.githubId)),
    }} />
    <h2 className="contributor-works-heading" id="contributor-works-heading" tabIndex={-1}>{copy.contributorWorks}</h2>
    <ol className="contributor-works" aria-labelledby="contributor-works-heading">
      {works.map(work => <li key={work.problemId}><WorkPlaque work={work} locale={locale} copy={copy} /></li>)}
    </ol>
    {/* Mounted with the list, so the polite announcement of appended works is read. */}
    <p className="visually-hidden" role="status">{more.announcement}</p>
    {nextBefore && <div className="contributor-more">
      {/* aria-disabled, not disabled: a disabled button would drop keyboard focus to the page body. */}
      <button type="button" className="secondary-button" onClick={more.load}
        aria-disabled={more.state === 'loading' || undefined} aria-busy={more.state === 'loading'}>
        {more.state === 'loading' ? copy.contributorLoadingMore : more.state === 'error' ? copy.retry : copy.contributorLoadMore}
      </button>
      {more.state === 'error' && <p role="alert">{copy.contributorMoreError}</p>}
    </div>}
    <aside className="contributor-disclosure" aria-labelledby="contributor-disclosure-heading">
      <h2 id="contributor-disclosure-heading" className="engraved-label"><ShieldCheck size={13} aria-hidden="true" /> {copy.contributorDisclosureTitle}</h2>
      <p>{copy.contributorDisclosure}</p>
    </aside>
  </>
}

export function ContributorPage({ locale, contributorId }: { locale: Locale; contributorId?: string }) {
  const copy = messages(locale, 'leaderboard')
  const id = contributorId ?? ''
  const validId = validGitHubId(id)
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<Loaded | null>(null)
  const [more, setMore] = useState<'idle' | 'loading' | 'error'>('idle')
  const [announcement, setAnnouncement] = useState('')
  const moreRequest = useRef<AbortController | null>(null)
  // Set when the last page arrives and the button leaves: the appended work to focus,
  // or '' for the list heading when every received work was already shown.
  const focusAfterMore = useRef<string | null>(null)

  useEffect(() => {
    if (!validId) return
    const request = new AbortController()
    void readContributorProfile(id, { locale, signal: request.signal }).then(result => {
      if (request.signal.aborted) return
      setLoaded({
        id, locale, attempt,
        result: result.status === 'ok'
          ? { profile: result.profile, works: result.profile.works, nextBefore: result.profile.nextBefore } : result.status,
      })
    })
    return () => {
      request.abort()
      moreRequest.current?.abort()
      moreRequest.current = null
      focusAfterMore.current = null
      setMore('idle')
      setAnnouncement('')
    }
  }, [id, locale, validId, attempt])

  useEffect(() => {
    const target = focusAfterMore.current
    if (target === null) return
    focusAfterMore.current = null
    document.getElementById(target ? 'work-' + target : 'contributor-works-heading')?.focus()
  }, [loaded])

  // Ignore a result that belongs to another contributor, language or attempt.
  const current = loaded?.id === id && loaded.locale === locale && loaded.attempt === attempt ? loaded.result : null
  const view = contributorView(validId && current !== 'invalid', validId && current === null, current === 'error', current === 'not_found')

  async function loadMore() {
    if (!current || typeof current !== 'object' || !current.nextBefore || moreRequest.current) return
    const request = new AbortController()
    moreRequest.current = request
    setMore('loading')
    setAnnouncement('')
    const next = await readContributorProfile(id, { locale, before: current.nextBefore, signal: request.signal })
    if (request.signal.aborted) return
    moreRequest.current = null
    if (next.status !== 'ok') {
      setMore('error')
      return
    }
    // Only one page request runs at a time, and a new contributor, language or
    // attempt aborts it, so the shown list is still current.works here.
    const works = appendWorks(current.works, next.profile.works)
    const nextBefore = next.profile.nextBefore
    const number = new Intl.NumberFormat(locale)
    setMore('idle')
    setLoaded(previous => previous && typeof previous.result === 'object' && previous.result.nextBefore === current.nextBefore
      ? { ...previous, result: { ...previous.result, works: appendWorks(previous.result.works, next.profile.works), nextBefore } }
      : previous)
    setAnnouncement(copy.contributorMoreLoaded
      .replace('{count}', number.format(works.length - current.works.length))
      .replace('{total}', number.format(works.length)))
    if (!nextBefore) focusAfterMore.current = works[current.works.length]?.problemId ?? ''
  }

  const back = <nav className="contributor-nav" aria-label={copy.contributorTitle}>
    <a className="back-link" href={pageHref(locale, 'leaderboard')}><ArrowLeft size={15} aria-hidden="true" /> {copy.contributorBackHall}</a>
    <a className="back-link" href={pageHref(locale, 'problems')}><BookOpen size={15} aria-hidden="true" /> {copy.contributorProblems}</a>
  </nav>
  const links = <div className="contributor-state-links">
    <a className="primary-button" href={pageHref(locale, 'leaderboard')}>{copy.contributorBackHall}</a>
    <a className="secondary-button" href={pageHref(locale, 'problems')}>{copy.contributorProblems}</a>
  </div>

  const feed = view === 'profile' && current && typeof current === 'object' ? current : null
  // The heading stays the same element in every state, so focus moved here survives loading.
  return <main className="shell contributor" aria-labelledby="contributor-heading">
    {back}
    <header className={feed ? 'contributor-masthead' : 'contributor-state'} aria-busy={view === 'loading'}>
      {feed && <span className="contributor-eyebrow engraved-label">{copy.contributorEyebrow}</span>}
      <h1 id="contributor-heading" tabIndex={-1}>
        {feed ? <bdi translate="no">@{feed.profile.login}</bdi>
          : view === 'invalid' ? copy.contributorInvalidTitle : view === 'missing' ? copy.contributorMissingTitle : copy.contributorTitle}
      </h1>
      {feed ? <Identity profile={feed.profile} copy={copy} />
        : view === 'loading' ? <p role="status">{copy.contributorLoading}</p>
        : view === 'error' ? <>
          <p role="alert">{copy.contributorError}</p>
          <button type="button" className="secondary-button" onClick={() => setAttempt(value => value + 1)}>{copy.retry}</button>
        </>
        : <><p>{view === 'invalid' ? copy.contributorInvalid : copy.contributorMissing}</p>{links}</>}
    </header>
    {feed && <Profile feed={feed} locale={locale} copy={copy} more={{ state: more, announcement, load: () => void loadMore() }} />}
  </main>
}
