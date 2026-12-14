import { useCallback, useEffect, useRef, useState } from 'react'
import { Link2, RefreshCw, Unlink2 } from 'lucide-react'
import { accountChannelName, requestGitHubAccount, type GitHubAccountStatus } from './account'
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
  const [working, setWorking] = useState<'start' | 'unlink' | null>(null)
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

  async function change(action: 'start' | 'unlink') {
    if (!status) return
    setWorking(action)
    setError('')
    try {
      if (action === 'start') {
        location.assign(await requestGitHubAccount('start', subject, { locale }))
        return
      }
      await requestGitHubAccount('unlink', subject)
      setStatus({ ...status, identity: null })
      channel.current?.postMessage('refresh')
    } catch {
      setError(action === 'start' ? 'githubStartError' : 'githubUnlinkError')
      if (action === 'unlink') setStatus(null)
    } finally {
      setWorking(null)
    }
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
          {status.enabled && <p>{copy.githubDelegation}</p>}
          <div className="account-links">
            <button className="secondary-button" disabled={working !== null} aria-busy={working === 'unlink'} onClick={() => void change('unlink')}><Unlink2 size={15} /> {copy.githubUnlink}</button>
            {status.enabled && <button className="secondary-button" disabled={working !== null} onClick={() => void change('start')}><RefreshCw size={15} /> {copy.githubRefreshLogin}</button>}
          </div>
        </> : status.enabled ? <>
          <p>{copy.githubDescription}</p>
          <p>{copy.githubDelegation}</p>
          <button className="primary-button" disabled={working !== null} aria-busy={working === 'start'} onClick={() => void change('start')}><Link2 size={15} /> {copy.githubConnect}</button>
        </> : <p>{copy.githubUnavailable}</p>}
    </div>
  </section>
    {status?.identity && working !== 'unlink' && <AccountContributions
      key={status.identity.githubId} githubId={status.identity.githubId} subject={subject}
      locale={locale} bindingChanged={refresh}
    />}
  </>
}
