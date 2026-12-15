import { useCallback, useEffect, useRef, useState } from 'react'
import { ArrowUp, Check, LoaderCircle, LogIn } from 'lucide-react'
import { ProblemVoteError, readProblemVote, voteForProblem, type ProblemVote } from './hotProblems'
import { pageHref, type Locale } from './locale'
import { messages } from './messages'
import type { BrowserAccount } from './useBrowserAccount'

export function VoteCount({ count, locale }: { count: number; locale: Locale }) {
  const copy = messages(locale, 'home')
  const label = new Intl.PluralRules(locale).select(count) === 'one' ? copy.voteCountOne : copy.voteCountOther
  return <span className="problem-vote-count">{label.replace('{count}', new Intl.NumberFormat(locale).format(count))}</span>
}

export function VoteButton({ locale, title, voted, pending, disabled, onVote }: {
  locale: Locale; title: string; voted: boolean; pending: boolean; disabled: boolean; onVote: () => void
}) {
  const copy = messages(locale, 'home')
  const Icon = pending ? LoaderCircle : voted ? Check : ArrowUp
  const label = pending ? copy.voting : voted ? copy.votedFor : copy.voteFor
  const unavailable = disabled || pending || voted
  return <button type="button" className="secondary-button problem-vote-button"
    aria-disabled={unavailable} aria-pressed={voted} aria-label={label.replace('{title}', () => title)}
    onClick={() => { if (!unavailable) onVote() }}>
    <Icon size={16} aria-hidden="true" />{pending ? copy.pending : voted ? copy.voted : copy.vote}
  </button>
}

export function DetailVote({ locale, problemId, title, account }: {
  locale: Locale; problemId: string; title: string; account: BrowserAccount
}) {
  const copy = messages(locale, 'home')
  const subject = account.session?.user?.subject ?? null
  const refreshAccount = account.refresh
  const [vote, setVote] = useState<ProblemVote>()
  const [phase, setPhase] = useState<'loading' | 'ready' | 'voting' | 'voteError' | 'voteLoadError' | 'voteSignIn' | 'problemUnavailable'>('loading')
  const active = useRef<AbortController | null>(null)

  const sync = useCallback(async (cast: boolean) => {
    if (active.current || (cast && !subject)) return
    const request = new AbortController()
    active.current = request
    setPhase(cast ? 'voting' : 'loading')
    try {
      const recovered = cast && subject ? await voteForProblem(problemId, subject, request.signal) : undefined
      const next = recovered ?? await readProblemVote(problemId, subject, request.signal)
      if (request.signal.aborted) return
      setVote(next)
      setPhase('ready')
    } catch (error) {
      if (request.signal.aborted) return
      if (error instanceof ProblemVoteError && (error.status === 401 || error.code === 'account_changed')) {
        setPhase('voteSignIn')
        void refreshAccount()
      } else if (error instanceof ProblemVoteError && (error.status === 404 || error.code === 'problem_resolved')) {
        setPhase('problemUnavailable')
      } else {
        setPhase(cast ? 'voteError' : 'voteLoadError')
      }
    } finally {
      if (active.current === request) active.current = null
    }
  }, [problemId, subject, refreshAccount])

  useEffect(() => {
    void sync(false)
    return () => {
      active.current?.abort()
      active.current = null
    }
  }, [sync])

  if (phase === 'problemUnavailable') return <span role="status">{copy.problemUnavailable}</span>
  if (phase === 'voteError' || phase === 'voteLoadError') return <span role="alert">
    {copy[phase]} <button type="button" className="home-retry" onClick={() => void sync(false)}>{copy.retry}</button>
  </span>
  if (phase === 'voteSignIn') return <a href={pageHref(locale, 'account')} className="catalog-text-link">
    <LogIn size={16} aria-hidden="true" />{copy.voteSignIn}
  </a>

  return <div className="detail-vote">
    <span role="status">{vote && <VoteCount count={vote.voteCount} locale={locale} />}</span>
    {phase === 'loading' && <span role="status">{copy.loadingVotes}</span>}
    {subject && vote && <VoteButton locale={locale} title={title} voted={vote.voted}
      pending={phase === 'voting'} disabled={phase === 'loading' || account.leaving} onVote={() => void sync(true)} />}
    {!subject && account.session?.enabled && <a className="secondary-button" href={pageHref(locale, 'account')}>
      <LogIn size={16} aria-hidden="true" />{copy.signIn}
    </a>}
    {account.error && <span role="alert">{copy.sessionError} <button type="button" className="home-retry"
      onClick={refreshAccount}>{copy.retry}</button></span>}
  </div>
}
