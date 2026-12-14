import {
  ArrowUpRight, Award, BadgeCheck, Diamond, GitCommitHorizontal, GitPullRequest, Pickaxe, PlayCircle,
} from 'lucide-react'
import type { ReactNode } from 'react'
import { contributorLinkAllowed, inscriptionDisplay } from './browserPolicy.ts'
import type { HonorCategory } from './leaderboard'
import { contributorHref, validGitHubId, type Locale } from './locale'
import { messages } from './messages'
import { OriginByline, ProblemContext, TagIcon } from './ProblemContext'
import { inscriptionDate, problemHref, shortSha } from './problems'
import type { Literature, ProblemSummary, ProofInscription, ProofStatus } from './problems'
import { ShareHonorBar } from './ShareHonorBar'
import { canonicalSiteUrl, resolveFirstSolutionCategoryLabel, resolveProblemLiteratureOrigin } from './trophyCard'
import './inscription.css'
import './contributor.css'

// The permanent identifier without its title slug, e.g. L4H-20261202-120102-ABCD.
export function stampOf(problemId: string) {
  return problemId.split('-').slice(0, 4).join('-')
}

// Places an element where a message has its {key} placeholder.
export function fillTemplate(template: string, key: string, value: ReactNode) {
  const [before, after = ''] = template.split('{' + key + '}')
  return <>{before}{value}{after}</>
}

function VerifiedDate({ inscription, template }: { inscription: ProofInscription; template: string }) {
  return <span className="inscription-date">
    {fillTemplate(template, 'date', <time dateTime={inscription.verifiedAt}>{inscriptionDate(inscription)}</time>)}
  </span>
}

function Login({ login }: { login: string }) {
  return <bdi translate="no">@{login}</bdi>
}

// The author of a confirmed first accepted solution. Only such authors have a
// public contributor profile, so later provers must keep a plain handle.
export function FirstAuthorLogin({ locale, author }: { locale: Locale; author: { githubId: string; login: string } }) {
  const name = <Login login={author.login} />
  return contributorLinkAllowed(validGitHubId(author.githubId), true)
    ? <a className="contributor-link" href={contributorHref(locale, author.githubId)}>{name}</a>
    : name
}

const categoryLabels = {
  formalization: 'formalizations', 'open-resolution': 'openResolutions', uncategorized: 'uncategorized',
} as const satisfies Record<HonorCategory, string>

export function HonorCategoryPill({ locale, category, otherSourceForm }: { locale: Locale; category: HonorCategory; otherSourceForm?: boolean }) {
  const label = category === 'uncategorized'
    ? (otherSourceForm === undefined ? 'outsideBoards' : otherSourceForm ? 'otherSourceForms' : 'uncategorized')
    : categoryLabels[category]
  return <span className="honor-pill" data-category={category}>{messages(locale, 'leaderboard')[label]}</span>
}

export function VerdictBadge({ locale, verdict }: { locale: Locale; verdict: ProofInscription['verdict'] }) {
  const copy = messages(locale, 'problems')
  return <span className="honor-verdict" data-verdict={verdict}>
    <TagIcon category="status" tagKey={verdict} />{copy[verdict === 'proved' ? 'verdictProved' : 'verdictDisproved']}
  </span>
}

export function InlineInscriptionBadge({ locale, status, inscription }: {
  locale: Locale; status: ProofStatus; inscription?: ProofInscription
}) {
  const display = inscriptionDisplay(status !== 'unproved', Boolean(inscription), Boolean(inscription?.author))
  if (display === 'hidden' || !inscription) return null
  const copy = messages(locale, 'problems')
  if (display === 'commit') {
    return <span className="inscription-badge" data-display={display}>
      <BadgeCheck size={14} aria-hidden="true" />
      <span>{fillTemplate(copy.verifiedBadge, 'sha', <code>{shortSha(inscription.proofSha)}</code>)}</span>
    </span>
  }
  return <span className="inscription-badge" data-display={display}>
    <Award size={14} aria-hidden="true" />
    <span>{fillTemplate(copy.inscribedBadge, 'login', <span className="inscription-badge-name"><FirstAuthorLogin locale={locale} author={inscription.author!} /></span>)}</span>
    <time className="inscription-badge-date" dateTime={inscription.verifiedAt}>{inscriptionDate(inscription)}</time>
  </span>
}

// An archival plaque for one settled proposition; nothing when it has no inscription.
export function InscriptionPlate({ locale, problem: specimen }: { locale: Locale; problem: ProblemSummary }) {
  const inscription = specimen.inscription
  if (!inscription || inscriptionDisplay(specimen.status !== 'unproved', true, Boolean(inscription.author)) === 'hidden') return null
  const copy = messages(locale, 'problems')
  const verdict = inscription.verdict
  return <figure className="inscription-plate" data-verdict={verdict}>
    <div className="plate-bar">
      <span className="plate-eyebrow"><Diamond size={12} aria-hidden="true" />{copy.inscribedDiscovery}</span>
      <span className="plate-verdict"><TagIcon category="status" tagKey={verdict} />{copy[verdict === 'proved' ? 'verdictProved' : 'verdictDisproved']}</span>
    </div>
    <div className="plate-body">
      <span className="plate-id" title={specimen.problemId} translate="no">{stampOf(specimen.problemId)}</span>
      <a className="plate-title" href={problemHref(locale, specimen.problemId)}>{specimen.title}</a>
      <OriginByline locale={locale} literature={specimen.literature} articleHref={problemHref(locale, specimen.problemId)} />
      <ProblemContext literature={specimen.literature} locale={locale} status={specimen.status} />
    </div>
    <div className="plate-nameplate">
      <span className="plate-role">{copy[verdict === 'proved' ? 'firstProver' : 'firstDisprover']}</span>
      {inscription.author
        ? <strong className="plate-name"><FirstAuthorLogin locale={locale} author={inscription.author} /></strong>
        : <strong className="plate-name plate-name-pending">{copy.attributionPending}</strong>}
      {!inscription.author && <span className="plate-note">{copy.attributionPendingNote}</span>}
      <VerifiedDate inscription={inscription} template={copy.verifiedOn} />
    </div>
    <figcaption className="plate-evidence">
      <a href={inscription.commitUrl} title={inscription.proofSha}>
        <GitCommitHorizontal size={14} aria-hidden="true" />
        <span className="visually-hidden">{copy.inscriptionCommit} </span><code>{shortSha(inscription.proofSha)}</code>
      </a>
      {inscription.pullRequestUrl && inscription.pullRequestNumber && <a href={inscription.pullRequestUrl}>
        <GitPullRequest size={14} aria-hidden="true" />{copy.inscriptionPr.replace('{number}', inscription.pullRequestNumber)}
      </a>}
    </figcaption>
  </figure>
}

// The first verified solution of a settled proposition, shown in the detail header.
// With the problem context it also offers the trophy card, citation and voluntary share.
// The source and references let the card fall back when the literature has no origin.
export function DetailInscriptionPlaque({ locale, status, inscription, sourcesHref, problem }: {
  locale: Locale; status: ProofStatus; inscription?: ProofInscription; sourcesHref?: string
  problem?: {
    problemId: string; title: string; literature?: Literature
    source?: string | null; references?: readonly { citation: string; locator?: string | null }[]
  }
}) {
  const display = inscriptionDisplay(status !== 'unproved', Boolean(inscription), Boolean(inscription?.author))
  if (display === 'hidden' || !inscription) return null
  const copy = messages(locale, 'problems')
  const verdict = inscription.verdict
  const run = inscription.runAttempt && inscription.runAttempt > 0
    ? copy.inscriptionRunAttempt.replace('{number}', String(inscription.runAttempt)) : copy.inscriptionRun
  return <section className="inscription-plaque" data-verdict={verdict} aria-labelledby="inscription-heading">
    <h2 id="inscription-heading" className="plaque-role">
      <Award size={16} aria-hidden="true" />{copy[verdict === 'proved' ? 'firstProver' : 'firstDisprover']}
    </h2>
    {inscription.author ? <p className="plaque-name"><FirstAuthorLogin locale={locale} author={inscription.author} /></p>
      : <p className="plaque-name plaque-name-pending">{copy.attributionPending}</p>}
    <p className="plaque-meta">
      <VerifiedDate inscription={inscription} template={copy.verifiedOn} />
      {inscription.author
        ? <span translate="no">{copy.githubIdLabel.replace('{id}', inscription.author.githubId)}</span>
        : <span>{copy.attributionPendingNote}</span>}
    </p>
    <ul className="plaque-links">
      {inscription.pullRequestUrl && inscription.pullRequestNumber && <li><a href={inscription.pullRequestUrl}>
        <GitPullRequest size={15} aria-hidden="true" />{copy.inscriptionPr.replace('{number}', inscription.pullRequestNumber)}<ArrowUpRight size={13} aria-hidden="true" />
      </a></li>}
      <li><a href={inscription.commitUrl} title={inscription.proofSha}>
        <GitCommitHorizontal size={15} aria-hidden="true" />{copy.inscriptionCommit} <code>{shortSha(inscription.proofSha)}</code><ArrowUpRight size={13} aria-hidden="true" />
      </a></li>
      {inscription.runUrl && <li><a href={inscription.runUrl}>
        <PlayCircle size={15} aria-hidden="true" />{run}<ArrowUpRight size={13} aria-hidden="true" />
      </a></li>}
    </ul>
    <p className="plaque-note">
      {copy.inscriptionHonesty}{sourcesHref && <> <a href={sourcesHref}>{copy.inscriptionSources}</a></>}
    </p>
    {problem && <ShareHonorBar variant="compact" subject={{
      kind: 'problem', locale, problemId: problem.problemId, title: problem.title, status: verdict, inscription,
      categoryLabel: resolveFirstSolutionCategoryLabel({
        literature: problem.literature, status: verdict, inscriptionProofSha: inscription.proofSha, copy,
      }),
      literatureOriginText: resolveProblemLiteratureOrigin({
        locale, literature: problem.literature, source: problem.source, references: problem.references, copy,
      }),
      canonicalUrl: canonicalSiteUrl(problemHref(locale, problem.problemId)),
    }} />}
  </section>
}

export function UnclaimedVeinBanner({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'problems')
  return <section className="vein-banner" aria-labelledby="vein-heading">
    <h2 id="vein-heading"><Pickaxe size={16} aria-hidden="true" />{copy.unclaimedVein}</h2>
    <p>{copy.unclaimedVeinNote}</p>
    <span className="vein-slot" aria-hidden="true">@</span>
  </section>
}
