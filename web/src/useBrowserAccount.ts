import { useCallback, useEffect, useReducer, useRef, useState } from 'react'
import { resolveRoute } from './locale'
import { accountChannelName, requestSession, updateBrowserAccount } from './account'
import type { BrowserSession } from './account'
import { startBrowserPresence } from './browserPresence'
import { checkManagementAccess } from './permissions'

export function useBrowserAccount(checkPermissions: boolean) {
  const [{ session, displayIdentity }, updateAccount] = useReducer(updateBrowserAccount, { session: null })
  const [checkingSession, setCheckingSession] = useState(false)
  const [adminSession, setAdminSession] = useState<BrowserSession | null>(null)
  const [error, setError] = useState('')
  const [leaving, setLeaving] = useState(false)
  const current = useRef<AbortController | null>(null)
  const logoutPending = useRef(false)
  const channel = useRef<BroadcastChannel | null>(null)
  const refresh = useCallback(async () => {
    if (logoutPending.current) return
    current.current?.abort()
    const request = new AbortController()
    current.current = request
    setError('')
    setCheckingSession(true)
    try {
      const next = await requestSession('session', request.signal)
      if (!request.signal.aborted) {
        updateAccount(next)
        setError('')
      }
    } catch {
      if (!request.signal.aborted) { updateAccount('unavailable'); setError('sessionError') }
    } finally {
      if (!request.signal.aborted) setCheckingSession(false)
    }
  }, [])

  const observedSubject = !leaving && !error && !checkingSession ? session?.user?.subject : undefined
  useEffect(() => {
    if (observedSubject) return startBrowserPresence(observedSubject)
  }, [observedSubject])

  const accessSession = checkPermissions && !checkingSession && !leaving && !error ? session : null
  useEffect(() => {
    setAdminSession(null)
    if (!accessSession?.user) return
    const request = new AbortController()
    void checkManagementAccess(accessSession.user.subject, request.signal).then(allowed => {
      if (allowed && !request.signal.aborted) setAdminSession(accessSession)
    })
    return () => request.abort()
  }, [accessSession])

  useEffect(() => {
    void refresh()
    try { channel.current = new BroadcastChannel(accountChannelName) } catch { /* Focus also rechecks the session. */ }
    if (channel.current) {
      channel.current.onmessage = () => {
        updateAccount('changed')
        void refresh()
      }
      // OAuth returns to a new document. Other open tabs may hold the previous account.
      const { page } = resolveRoute(new URL(location.href), null)
      if (page === 'account' || page === 'account/agent-activity') channel.current.postMessage('refresh')
    }
    const visible = () => { if (document.visibilityState === 'visible') void refresh() }
    const restored = (event: PageTransitionEvent) => { if (event.persisted) void refresh() }
    document.addEventListener('visibilitychange', visible)
    window.addEventListener('pageshow', restored)
    window.addEventListener('online', refresh)
    return () => {
      current.current?.abort()
      channel.current?.close()
      channel.current = null
      document.removeEventListener('visibilitychange', visible)
      window.removeEventListener('pageshow', restored)
      window.removeEventListener('online', refresh)
    }
  }, [refresh])

  async function logout(expectedSubject: string, signal?: AbortSignal) {
    if (logoutPending.current) throw new Error('Sign-out is already in progress.')
    logoutPending.current = true
    setLeaving(true)
    current.current?.abort()
    try {
      const next = await requestSession('logout', signal, fetch, expectedSubject)
      updateAccount(next)
      setError('')
      try { channel.current?.postMessage('refresh') } catch { /* Other tabs also recheck on return. */ }
      return next
    } catch (cause) {
      updateAccount('changed')
      setError('logoutError')
      throw cause
    } finally {
      logoutPending.current = false
      setCheckingSession(false)
      setLeaving(false)
    }
  }

  const canManagePermissions = accessSession !== null && adminSession === accessSession
  const notice = error === 'sessionError' && displayIdentity ? 'lastSessionError' : error
  return { session, confirmedSubject: observedSubject, displayIdentity, error: notice, checkingSession, canManagePermissions, refresh, logout, leaving }
}

export type BrowserAccount = ReturnType<typeof useBrowserAccount>
