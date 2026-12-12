import { lazy, Suspense, useEffect, useState } from 'react'
import type { ComponentType } from 'react'
import {
  ArrowRight, Award, Ban, CornerDownRight, EyeOff, FilePlus, FileSearch, Fingerprint, Gavel, Library, Link2, ListChecks,
  Lock, Orbit, Pickaxe, ScanLine, Scale, Share2, Trophy, UserRound,
} from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { InscriptionPlate } from './DiscoveryInscription'
import { EdgeBreakdown } from './EdgeBreakdown'
import { shownEdges } from './knowledgeEdges'
import type { EdgeCounts } from './papers'
import { LedgerTelemetry } from './HomePage'
import { MathObservatory3D } from './MathObservatory3D'
import { pageHref } from './locale'
import type { Locale } from './locale'
import { messages } from './messages'
import { paperHref } from './paperRoutes'
import { ProblemContext, TagIcon } from './ProblemContext'
import { useCatalogRequest } from './ProblemsPage'
import { allProblems, browseProblems, catalogHref, isActiveSubject, problemHref, readTags } from './problems'
import type { ProblemSummary } from './problems'
import './story.css'

const LogicSpectrumAtlas = lazy(() => import('./LogicSpectrumAtlas'))

function FrontierAtlas({ locale }: { locale: Locale }) {
  const [load] = useState(() => (signal: AbortSignal) => readTags(locale, allProblems, signal))
  const { result, retry } = useCatalogRequest(load)
  const skeleton = <div className="logic-atlas-skeleton" aria-hidden="true" />
  if (!result) return skeleton
  if ('error' in result) {
    const copy = messages(locale, 'story')
    return <p className="story-ledger-message" role="alert">
      {copy.atlasTagsError} <button className="home-retry" type="button" onClick={retry}>{copy.retry}</button>
    </p>
  }
  if (!result.data.some(isActiveSubject)) return null
  return <Suspense fallback={skeleton}>
    <LogicSpectrumAtlas locale={locale} tags={result.data} />
  </Suspense>
}

const settledFilters = { ...allProblems, tags: [{ category: 'status' as const, key: 'proved' }, { category: 'status' as const, key: 'disproved' }] }
const unprovedFilters = { ...allProblems, tags: [{ category: 'status' as const, key: 'unproved' }] }
const shownPlates = 6
const shownRounds = 3

function newestFirst(left: ProblemSummary, right: ProblemSummary) {
  const time = (problem: ProblemSummary) => problem.inscription ? Date.parse(problem.inscription.verifiedAt) : 0
  return time(right) - time(left)
}

function LedgerPlates({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'story')
  const problemCopy = messages(locale, 'problems')
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<{ locale: Locale; attempt: number; problems: ProblemSummary[] | 'error' }>()
  useEffect(() => {
    const request = new AbortController()
    void browseProblems(locale, settledFilters, request.signal).then(
      page => { if (!request.signal.aborted) setLoaded({ locale, attempt, problems: page.problems }) },
      () => { if (!request.signal.aborted) setLoaded({ locale, attempt, problems: 'error' }) },
    )
    return () => request.abort()
  }, [locale, attempt])
  const problems = loaded?.locale === locale && loaded.attempt === attempt ? loaded.problems : undefined

  let body
  if (problems === undefined) body = <p className="story-ledger-message" role="status">{copy.liveLoading}</p>
  else if (problems === 'error') body = <p className="story-ledger-message" role="alert">
    {copy.liveError} <button type="button" className="home-retry" onClick={() => setAttempt(value => value + 1)}>{copy.retry}</button>
  </p>
  else if (problems.length === 0) body = <p className="story-ledger-message">{copy.liveEmpty}</p>
  else {
    const inscribed = problems.filter(problem => problem.inscription).sort(newestFirst).slice(0, shownPlates)
    const receiptsPending = problems.filter(problem => !problem.inscription).slice(0, shownPlates)
    body = <>
      {inscribed.length > 0 && <ul className="story-plates">
        {inscribed.map(problem => <li key={problem.problemId}><InscriptionPlate locale={locale} problem={problem} /></li>)}
      </ul>}
      {receiptsPending.length > 0 && <ul className="story-settled">
        {receiptsPending.map(problem => <li key={problem.problemId}>
          <span className="story-settled-verdict"><TagIcon category="status" tagKey={problem.status} />
            {problemCopy[problem.status === 'proved' ? 'verdictProved' : 'verdictDisproved']}</span>
          <a href={problemHref(locale, problem.problemId)}>{problem.title}</a>
          <ProblemContext literature={problem.literature} locale={locale} status={problem.status} />
        </li>)}
      </ul>}
    </>
  }

  return <section className="story-ledger-block" aria-labelledby="ledger-plates-heading">
    <h3 id="ledger-plates-heading" className="story-ledger-subtitle">{copy.livePlatesTitle}</h3>
    {body}
    <a className="catalog-text-link story-ledger-all" href={catalogHref(locale, settledFilters)}>
      {copy.liveAll}<ArrowRight size={15} aria-hidden="true" />
    </a>
  </section>
}

type PaperRound = { id: string; title: string; status: string; pointCount: number; edgeCounts?: EdgeCounts }
type LoadedRounds = {
  copy: Record<string, string>
  Status: ComponentType<{ status: string; copy: Record<string, string> }>
  rounds: PaperRound[]
}

// Paper copy and the paper modules stay in the lazily loaded papers chunk;
// this strip fetches them with its data rather than growing the main bundle.
const paperCopies: Record<string, () => Promise<{ default: Record<string, string> }>> = {
  en: () => import('./messages/en/papers.json'),
  zh: () => import('./messages/zh/papers.json'),
}

function readPaperRounds(locale: Locale, signal: AbortSignal): Promise<LoadedRounds> {
  return Promise.all([
    (paperCopies[locale] ?? paperCopies.en)(),
    import('./PaperProgress'),
    // Anonymous (credentials: 'omit') and uncached, outside the 10-minute
    // leaderboard snapshot: a round that leaves the public catalog leaves here too.
    import('./papers').then(({ paperList, paperRequest }) => paperRequest('/api/v1/papers', null, { signal }).then(paperList.parse)),
  ]).then(([copy, { PaperStatus }, page]) => ({ copy: copy.default, Status: PaperStatus, rounds: page.papers.slice(0, shownRounds) }))
}

function RoundEdges({ counts, locale }: { counts?: EdgeCounts; locale: Locale }) {
  const edges = shownEdges(counts)
  return edges ? <EdgeBreakdown counts={edges} locale={locale} variant="pills" /> : null
}

// A tab that becomes visible again or returns from the back-forward cache reads
// the rounds anew, so a round withdrawn or restricted meanwhile leaves the strip.
function LedgerPaperRounds({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'story')
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<{ locale: Locale; attempt: number; result: LoadedRounds | 'error' }>()
  useEffect(() => {
    const request = new AbortController()
    void readPaperRounds(locale, request.signal).then(
      result => { if (!request.signal.aborted) setLoaded({ locale, attempt, result }) },
      () => { if (!request.signal.aborted) setLoaded({ locale, attempt, result: 'error' }) },
    )
    return () => request.abort()
  }, [locale, attempt])
  useEffect(() => {
    const visible = () => { if (document.visibilityState === 'visible') setAttempt(value => value + 1) }
    const restored = (event: PageTransitionEvent) => { if (event.persisted) setAttempt(value => value + 1) }
    document.addEventListener('visibilitychange', visible)
    window.addEventListener('pageshow', restored)
    return () => {
      document.removeEventListener('visibilitychange', visible)
      window.removeEventListener('pageshow', restored)
    }
  }, [])
  const result = loaded?.locale === locale && loaded.attempt === attempt ? loaded.result : undefined

  let body
  if (result === undefined) body = <p className="story-ledger-message" role="status">{copy.livePapersLoading}</p>
  else if (result === 'error') body = <p className="story-ledger-message" role="alert">
    {copy.livePapersError} <button type="button" className="home-retry" onClick={() => setAttempt(value => value + 1)}>{copy.retry}</button>
  </p>
  else if (result.rounds.length === 0) body = <p className="story-ledger-message">{copy.livePapersEmpty}</p>
  else {
    const { copy: paperCopy, Status, rounds } = result
    body = <ul className="story-rounds">
      {rounds.map(round => <li key={round.id}>
        <a className="story-round" href={paperHref(locale, { id: round.id })}>
          <span className="story-round-title">{round.title}</span>
          <span className="story-round-meta">
            <Status status={round.status} copy={paperCopy} />
            <span>{round.pointCount} {round.pointCount === 1 ? paperCopy.point : paperCopy.points}</span>
          </span>
          <RoundEdges counts={round.edgeCounts} locale={locale} />
        </a>
      </li>)}
    </ul>
  }

  return <section className="story-ledger-block" aria-labelledby="ledger-papers-heading">
    <h3 id="ledger-papers-heading" className="story-ledger-subtitle">{copy.livePapersTitle}</h3>
    <p className="story-ledger-note">{copy.livePapersNote}</p>
    {body}
    <a className="catalog-text-link story-ledger-all" href={pageHref(locale, 'papers')}>
      {copy.livePapersAll}<ArrowRight size={15} aria-hidden="true" />
    </a>
  </section>
}

function LiveLedger({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'story')
  return <section className="story-section story-ledger" aria-labelledby="ledger-proof-heading">
    <header className="story-section-heading">
      <p className="engraved-label">{copy.liveEyebrow}</p>
      <h2 id="ledger-proof-heading">{copy.liveTitle}</h2>
      <p>{copy.liveIntro}</p>
    </header>
    <LedgerTelemetry locale={locale} />
    <LedgerPlates locale={locale} />
    <LedgerPaperRounds locale={locale} />
  </section>
}

type Fact = { term: string; detail: string }

function FourActs({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'story')
  const ordinal = new Intl.NumberFormat(locale, { minimumIntegerDigits: 2 })
  const branches: { kind: string; icon: LucideIcon; label: string; text: string }[] = [
    { kind: 'create', icon: FilePlus, label: copy.branchCreate, text: copy.branchCreateText },
    { kind: 'local', icon: Link2, label: copy.branchLocal, text: copy.branchLocalText },
    { kind: 'external', icon: Library, label: copy.branchExternal, text: copy.branchExternalText },
    { kind: 'derived', icon: CornerDownRight, label: copy.branchDerived, text: copy.branchDerivedText },
  ]
  const acts: { key: string; icon: LucideIcon; name: string; kicker: string; text: string; facts?: Fact[] }[] = [
    { key: 'chart', icon: FileSearch, name: copy.actChartName, kicker: copy.actChartKicker, text: copy.actChartText },
    { key: 'review', icon: EyeOff, name: copy.actReviewName, kicker: copy.actReviewKicker, text: copy.actReviewText, facts: [
      { term: copy.actReviewObjection, detail: copy.actReviewObjectionText },
      { term: copy.actReviewCredit, detail: copy.actReviewCreditText },
    ] },
    { key: 'assay', icon: ScanLine, name: copy.actAssayName, kicker: copy.actAssayKicker, text: copy.actAssayText, facts: [
      { term: copy.actAssayFrozen, detail: copy.actAssayFrozenText },
      { term: copy.actAssayRejected, detail: copy.actAssayRejectedText },
    ] },
    { key: 'inscribe', icon: Award, name: copy.actInscribeName, kicker: copy.actInscribeKicker, text: copy.actInscribeText, facts: [
      { term: copy.actInscribeLater, detail: copy.actInscribeLaterText },
      { term: copy.actInscribeReview, detail: copy.actInscribeReviewText },
    ] },
  ]

  return <section className="story-section" aria-labelledby="acts-heading">
    <header className="story-section-heading">
      <p className="engraved-label">{copy.actsEyebrow}</p>
      <h2 id="acts-heading">{copy.actsTitle}</h2>
      <p>{copy.actsIntro}</p>
    </header>
    <ol className="story-acts">
      {acts.map(({ key, icon: Icon, name, kicker, text, facts }, index) => <li className="story-act" key={key}>
        <span className="story-act-node"><Icon size={20} strokeWidth={1.75} aria-hidden="true" /></span>
        <div className="story-act-heading">
          <p className="engraved-label">{copy.actLabel.replace('{n}', ordinal.format(index + 1))}</p>
          <h3 id={'act-' + key}>{name}</h3>
          <p className="story-act-kicker">{kicker}</p>
        </div>
        <div className="story-act-body">
          <p>{text}</p>
          {key === 'chart' && <div className="story-branches">
            <p className="story-branches-title" id="act-chart-branches">{copy.actChartBranches}</p>
            <ul aria-labelledby="act-chart-branches">
              {branches.map(({ kind, icon: BranchIcon, label, text }) => <li key={kind} data-kind={kind}>
                <BranchIcon size={16} strokeWidth={1.75} aria-hidden="true" />
                <p><strong>{label}</strong><span>{text}</span></p>
              </li>)}
            </ul>
            <p className="story-branches-note">{copy.actChartNote}</p>
          </div>}
          {facts && <dl className="story-act-facts">
            {facts.map(({ term, detail }) => <div key={term}><dt>{term}</dt><dd>{detail}</dd></div>)}
          </dl>}
        </div>
      </li>)}
    </ol>
  </section>
}

function CommunityRoles({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'story')
  const roles: { visibility: string; icon: LucideIcon; name: string; badge: string; shown: string; record: string }[] = [
    { visibility: 'public-named', icon: Award, name: copy.roleProver, badge: copy.roleProverBadge, shown: copy.roleProverPublic, record: copy.roleProverRecord },
    { visibility: 'public-pseudonymous', icon: FileSearch, name: copy.roleCharter, badge: copy.roleCharterBadge, shown: copy.roleCharterPublic, record: copy.roleCharterRecord },
    { visibility: 'private-only', icon: EyeOff, name: copy.roleReviewer, badge: copy.roleReviewerBadge, shown: copy.roleReviewerPublic, record: copy.roleReviewerRecord },
    { visibility: 'role-bound', icon: Gavel, name: copy.roleSteward, badge: copy.roleStewardBadge, shown: copy.roleStewardPublic, record: copy.roleStewardRecord },
  ]
  return <section className="story-section" aria-labelledby="roles-heading">
    <header className="story-section-heading">
      <p className="engraved-label">{copy.rolesEyebrow}</p>
      <h2 id="roles-heading">{copy.rolesTitle}</h2>
      <p>{copy.rolesIntro}</p>
    </header>
    <ul className="story-roles">
      {roles.map(({ visibility, icon: Icon, name, badge, shown, record }) => <li className="story-role" key={visibility} data-visibility={visibility}>
        <span className="story-role-icon"><Icon size={18} strokeWidth={1.75} aria-hidden="true" /></span>
        <h3>{name}</h3>
        <p className="story-role-badge">{badge}</p>
        <dl>
          <div><dt>{copy.rolePublicLabel}</dt><dd>{shown}</dd></div>
          <div><dt>{copy.roleRecordLabel}</dt><dd>{record}</dd></div>
        </dl>
      </li>)}
    </ul>
  </section>
}

export function StoryPage({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'story')
  const tenets = [
    { name: copy.tenetChart, text: copy.tenetChartText },
    { name: copy.tenetAssay, text: copy.tenetAssayText },
    { name: copy.tenetName, text: copy.tenetNameText },
  ]
  const holds = [
    { icon: Fingerprint, title: copy.holdsCoordinates, text: copy.holdsCoordinatesText },
    { icon: Link2, title: copy.holdsEdges, text: copy.holdsEdgesText },
    { icon: Share2, title: copy.holdsShared, text: copy.holdsSharedText },
    { icon: ScanLine, title: copy.holdsKernel, text: copy.holdsKernelText },
  ]
  const stops = [
    { icon: Ban, title: copy.stopsCoverage, text: copy.stopsCoverageText },
    { icon: Scale, title: copy.stopsHistory, text: copy.stopsHistoryText },
    { icon: ListChecks, title: copy.stopsStages, text: copy.stopsStagesText },
    { icon: Orbit, title: copy.stopsDisposition, text: copy.stopsDispositionText },
    { icon: Lock, title: copy.stopsAnonymity, text: copy.stopsAnonymityText },
  ]
  const paths = [
    { icon: Pickaxe, title: copy.pathVeins, text: copy.pathVeinsText, href: catalogHref(locale, unprovedFilters) },
    { icon: FileSearch, title: copy.pathPapers, text: copy.pathPapersText, href: pageHref(locale, 'papers') },
    { icon: Trophy, title: copy.pathHonors, text: copy.pathHonorsText, href: pageHref(locale, 'leaderboard') },
    { icon: UserRound, title: copy.pathAccount, text: copy.pathAccountText, href: pageHref(locale, 'account') },
  ]
  const ordinal = new Intl.NumberFormat(locale, { minimumIntegerDigits: 2 })

  return <main className="shell story-page">
    <header className="story-hero">
      <MathObservatory3D className="hero-backdrop-3d" />
      <div className="story-hero-text">
        <p className="engraved-label story-eyebrow">{copy.eyebrow}</p>
        <h1 id="story-heading" tabIndex={-1}>{copy.manifestoTitle}</h1>
        <p className="story-lead">{copy.manifestoLead}</p>
      </div>
    </header>

    <section className="story-section story-manifesto" aria-labelledby="manifesto-heading">
      <h2 id="manifesto-heading" className="story-belief">{copy.manifestoBelief}</h2>
      <ol className="story-tenets">
        {tenets.map(({ name, text }, index) => <li key={index}>
          <span className="story-tenet-number" aria-hidden="true">{ordinal.format(index + 1)}</span>
          <p><strong>{name}</strong><span>{text}</span></p>
        </li>)}
      </ol>
      <p className="story-signoff">{copy.manifestoClose}</p>
    </section>

    <FrontierAtlas key={locale} locale={locale} />
    <FourActs locale={locale} />
    <CommunityRoles locale={locale} />

    <section className="story-section" aria-labelledby="metaphor-heading">
      <header className="story-section-heading">
        <p className="engraved-label">{copy.metaphorEyebrow}</p>
        <h2 id="metaphor-heading">{copy.metaphorTitle}</h2>
      </header>
      <div className="story-metaphor">
        <div className="story-ledger-column" data-kind="holds">
          <h3>{copy.holdsTitle}</h3>
          <ul>{holds.map(({ icon: Icon, title, text }) => <li key={title}>
            <Icon size={18} strokeWidth={1.75} aria-hidden="true" />
            <div><h4>{title}</h4><p>{text}</p></div>
          </li>)}</ul>
        </div>
        <div className="story-ledger-column" data-kind="stops">
          <h3>{copy.stopsTitle}</h3>
          <ul>{stops.map(({ icon: Icon, title, text }) => <li key={title}>
            <Icon size={18} strokeWidth={1.75} aria-hidden="true" />
            <div><h4>{title}</h4><p>{text}</p></div>
          </li>)}</ul>
        </div>
      </div>
    </section>

    <LiveLedger locale={locale} />

    <section className="story-closing" aria-labelledby="closing-heading">
      <h2 id="closing-heading">{copy.closingTitle}</h2>
      <p>{copy.closingText}</p>
      <nav className="story-paths" aria-label={copy.closingPaths}>
        <ul>
          {paths.map(({ icon: Icon, title, text, href }) => <li key={title}>
            <a className="story-path" href={href}>
              <span className="story-path-head">
                <Icon size={18} strokeWidth={1.75} aria-hidden="true" />
                <span className="story-path-title">{title}</span>
                <ArrowRight className="story-path-arrow" size={16} aria-hidden="true" />
              </span>
              <span className="story-path-text">{text}</span>
            </a>
          </li>)}
        </ul>
      </nav>
    </section>
  </main>
}
