import { useEffect, useState } from 'react'
import { BookCheck } from 'lucide-react'
import { honorEvidenceHref, readContributions, type ContributionPage } from './account'
import type { Locale } from './locale'
import { messages } from './messages'
import { problemHref } from './problems'
import { ProblemTime } from './ProblemContext'
import { HonorCategoryPill, VerdictBadge } from './DiscoveryInscription'
import './honors.css'

export function AccountContributions({ locale, subject, githubId, bindingChanged }: {
  locale: Locale; subject: string; githubId: string; bindingChanged: () => void
}) {
  const copy = messages(locale, 'account')
  const prTimeLabel = messages(locale, 'problems').pullRequestCreatedAt
  const [cursors, setCursors] = useState<(string | undefined)[]>([undefined])
  const [result, setResult] = useState<{ locale: Locale; page: ContributionPage | null } | null>(null)
  const page = result?.locale === locale ? result.page : null
  const failed = result?.locale === locale && result.page === null
  const [attempt, setAttempt] = useState(0)
  const cursor = cursors.at(-1)
  const next = page?.nextCursor

  useEffect(() => {
    const controller = new AbortController()
    void readContributions(subject, githubId, { locale, cursor, signal: controller.signal }).then(page => {
      if (!controller.signal.aborted) setResult({ locale, page })
    }).catch(cause => {
      if (controller.signal.aborted) return
      if (cause instanceof Error && cause.message === 'github_binding_changed') {
        bindingChanged()
      } else {
        setResult({ locale, page: null })
      }
    })
    return () => controller.abort()
  }, [subject, githubId, locale, cursor, attempt, bindingChanged])

  function goTo(nextCursors: (string | undefined)[]) {
    setResult(null)
    setCursors(nextCursors)
  }

  return <section className="account-card account-contributions" aria-labelledby="account-contributions-heading">
    <h2 id="account-contributions-heading"><BookCheck aria-hidden="true" />{copy.contributionsTitle}</h2>
    <div className="account-body">
      <p>{copy.contributionsIntro}</p>
      {failed ? <>
        <p role="alert">{copy.contributionsError}</p>
        <button className="secondary-button" onClick={() => { setResult(null); setAttempt(value => value + 1) }}>
          {copy.contributionsRetry}
        </button>
      </> : !page ? <p role="status">{copy.contributionsLoading}</p>
        : page.contributions.length === 0 ? <p>{copy.contributionsEmpty}</p>
          : <ul className="account-contribution-list">
            {page.contributions.map(row => <li key={row.repositoryId + ':' + row.pullRequestNumber}>
              <a className="account-proof-link" href={problemHref(locale, row.problemId)}>
                <strong>{row.problemTitle}</strong>
                <code>{row.problemId}</code>
              </a>
              <div className="account-contribution-tags">
                <p>{row.firstAccepted ? copy.firstAccepted : copy.verifiedContribution}</p>
                {row.verdict ? <VerdictBadge locale={locale} verdict={row.verdict} /> : <p>{copy.contributionVerdictUnknown}</p>}
                {row.category && <HonorCategoryPill locale={locale} category={row.category} otherSourceForm={row.otherSourceForm} />}
              </div>
              <div className="account-contribution-links">
                <a href={row.pullRequestUrl}>{copy.contributionPr.replace('{number}', row.pullRequestNumber)}</a>
                <ProblemTime locale={locale} label={prTimeLabel} value={row.pullRequestCreatedAt} />
              </div>
              <div className="account-contribution-links">
                <a href={row.commitUrl}>{copy.contributionCommit} <code>{row.proofSha}</code></a>
                <a href={row.runUrl}>{copy.contributionRun}</a>
                {row.verdict && <a href={honorEvidenceHref(locale, {
                  targetKind: 'problem', targetId: row.problemId, verdict: row.verdict,
                }) ?? undefined}>{row.verdict === 'proved' ? copy.contributionProofs : copy.contributionDisproofs}</a>}
              </div>
            </li>)}
          </ul>}
      {(cursors.length > 1 || next) && <nav className="account-contribution-links" aria-label={copy.contributionsTitle}>
        {cursors.length > 1 && <button className="secondary-button" onClick={() => goTo(cursors.slice(0, -1))}>
          {copy.contributionsPrevious}
        </button>}
        {next && <button className="secondary-button" onClick={() => goTo([...cursors, next])}>
          {copy.contributionsNext}
        </button>}
      </nav>}
    </div>
  </section>
}
