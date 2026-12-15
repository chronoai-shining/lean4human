import { useCallback, useEffect, useRef, useState } from 'react'
import { CircleStop, Link2, RefreshCw, Unlink2 } from 'lucide-react'
import { accountChannelName, requestGitHubAccount, type GitHubAccountStatus, type GitHubGrantChoice } from './account'
import { AccountContributions } from './AccountContributions'
import type { Locale } from './locale'
import { messages } from './messages'

type GitHubIdentity = GitHubAccountStatus['identity']

// onIdentity reports the binding so the account page can refresh honors after a link change:
// undefined while the binding is (re)checked or failed to load, null when the server
// confirmed no link, and the identity when the server confirmed one.
export function GitHubAccount({ locale, subject, onIdentity }: {
  locale: Locale; subject: string; onIdentity?: (subject: string, identity: GitHubIdentity | undefined) => void
}) {
  const copy = messages(locale, 'account')
  const [status, setStatus] = useState<GitHubAccountStatus | null>(null)
  const [error, setError] = useState('')
  const [working, setWorking] = useState<'start' | 'unlink' | 'stop' | null>(null)
  const [choice, setChoice] = useState<GitHubGrantChoice>('none')
  const [attempt, setAttempt] = useState(0)
  const channel = useRef<BroadcastChannel | null>(null)

  useEffect(() => {
    // The account page mounts this section only after checking the session.
    if (location.hash === '#github-heading' && window.scrollY === 0) {
      document.getElementById('github-heading')?.scrollIntoView({ block: 'start' })
    }
  }, [])

  useEffect(() => {
    const controller = new AbortController()
    void requestGitHubAccount('status', subject, { signal: controller.signal }).then(next => {
      if (!controller.signal.aborted) setStatus(next)
    }).catch(cause => {
      if (!controller.signal.aborted) {
        setError(cause instanceof Error && cause.message === 'reauthentication_required' ? 'githubReauth' : 'githubLoadError')
      }
    })
    return () => controller.abort()
  }, [attempt, subject])

  useEffect(() => {
    onIdentity?.(subject, status ? status.identity : undefined)
  }, [status, subject, onIdentity])

  const refresh = useCallback(() => {
    setStatus(null)
    setChoice('none')
    setError('')
    setAttempt(previous => previous + 1)
  }, [])

  useEffect(() => {
    try { channel.current = new BroadcastChannel(accountChannelName) } catch { /* Visibility also rechecks the link. */ }
    if (channel.current) channel.current.onmessage = refresh
    const visible = () => { if (document.visibilityState === 'visible') refresh() }
    const restored = (event: PageTransitionEvent) => { if (event.persisted) refresh() }
    document.addEventListener('visibilitychange', visible)
    window.addEventListener('pageshow', restored)
    return () => {
      channel.current?.close()
      channel.current = null
      document.removeEventListener('visibilitychange', visible)
      window.removeEventListener('pageshow', restored)
    }
  }, [refresh])

  async function change(action: 'start' | 'unlink' | 'stop') {
    if (!status) return
    setWorking(action)
    setError('')
    try {
      if (action === 'start') {
        location.assign(await requestGitHubAccount('start', subject, { locale, delegation: choice }))
        return
      }
      await requestGitHubAccount(action, subject)
      refresh()
      channel.current?.postMessage('refresh')
    } catch {
      setError(action === 'start' ? 'githubStartError' : action === 'stop' ? 'githubStopError' : 'githubUnlinkError')
      if (action !== 'start') setStatus(null)
    } finally {
      setWorking(null)
    }
  }

  const grant = status?.delegation
  const deadline = grant === 'renewable' ? status?.refreshExpiresAt : grant === 'temporary' ? status?.accessExpiresAt : null
  const grantText = {
    none: copy.githubOff, unavailable: copy.githubUnknown, expired: copy.githubExpired,
    temporary: status?.renewRequested ? copy.githubNoRefresh : copy.githubTemporary,
    renewable: copy.githubRenewable,
  }
  return <><section className="account-card" aria-labelledby="github-heading">
    <h2 id="github-heading"><Link2 aria-hidden="true" />{copy.githubTitle}</h2>
    <div className="account-body">
      {error && <p role="alert">{copy[error]}</p>}
      {!status ? (error === 'githubReauth'
        ? <a className="primary-button" href={'/api/auth/nyxid/login?' + new URLSearchParams({ lang: locale })}>{copy.signIn}</a>
        : error
          ? <button className="secondary-button" onClick={refresh}><RefreshCw size={15} /> {copy.githubRetry}</button>
          : <p role="status">{copy.githubChecking}</p>)
        : status.identity ? <>
          <p>{copy.githubLinked}</p>
          <dl className="account-details">
            <dt>{copy.githubLogin}</dt><dd>@{status.identity.login}</dd>
            <dt>{copy.githubId}</dt><dd><code>{status.identity.githubId}</code></dd>
          </dl>
          <p role="status">{grantText[status.delegation]} {deadline && <time dateTime={new Date(deadline * 1000).toISOString()}>
            {new Date(deadline * 1000).toLocaleString(locale, { dateStyle: 'medium', timeStyle: 'short' })}
          </time>}</p>
          <div className="account-links">
            {grant !== 'none' && grant !== 'expired' && <button className="secondary-button" disabled={working !== null} aria-busy={working === 'stop'} onClick={() => void change('stop')}><CircleStop size={15} /> {copy.githubStop}</button>}
            <button className="secondary-button" disabled={working !== null} aria-busy={working === 'unlink'} onClick={() => void change('unlink')}><Unlink2 size={15} /> {copy.githubUnlink}</button>
          </div>
        </> : <p>{status.enabled ? copy.githubDescription : copy.githubUnavailable}</p>}
      {status?.enabled && <>
        <fieldset className="github-grant" disabled={working !== null}>
          <legend>{copy.githubChoose}</legend>
          {(['none', 'temporary', 'renewable'] as const).map(option =>
            <label key={option}>
              <input type="radio" name="github-grant" checked={choice === option} onChange={() => setChoice(option)} />
              {option === 'none' ? copy.githubLinkOnly : option === 'temporary' ? copy.githubOnce : copy.githubRenew}
            </label>)}
        </fieldset>
        {choice !== 'none' && <p>{copy.githubDelegation} {choice === 'renewable' && copy.githubRenewTerms}</p>}
        <button className="primary-button" disabled={working !== null} aria-busy={working === 'start'} onClick={() => void change('start')}>
          {status.identity ? <RefreshCw size={15} /> : <Link2 size={15} />} {status.identity ? copy.githubRefreshLogin : copy.githubConnect}
        </button>
      </>}
    </div>
  </section>
    {status?.identity && working !== 'unlink' && <AccountContributions
      key={status.identity.githubId} githubId={status.identity.githubId} subject={subject}
      locale={locale} bindingChanged={refresh}
    />}
  </>
}
