import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { ArrowUpRight } from 'lucide-react'
import '@fontsource-variable/mona-sans/wght.css'
import '@fontsource-variable/geist/wght.css'
import '@fontsource-variable/inter/wght.css'
import '@fontsource-variable/inter-tight/wght.css'
import { ProblemsPage } from './ProblemsPage'
import { catalogHref, problemRoute } from './problems'
import { LeaderboardPage } from './LeaderboardPage'
import { ResearchOrganizations } from './ResearchOrganizationPages'
import { PaperContributorPage } from './PaperContributors'
import { ContributorPage } from './ContributorPage'
import { HomePage } from './HomePage'
import { StoryPage } from './StoryPage'
import { BrandMark } from './BrandMark'
import { LanguageSwitcher } from './LanguageSwitcher'
import { useAccountShell } from './useAccountShell'
import { requestSession } from './account'
import type { Portal } from './portalTools'
import { Assistant } from './Assistant'
import { isAppConfig } from './config'
import type { AppConfig } from './config'
import { isPortalPath, languageLocation, navigateTo, navigationEvent, pageHref, portalPages, resolveRoute, transparencyHref } from './locale'
import { contributionTermsHref } from './paperRoutes'
import type { Locale, Page } from './locale'
import { messages } from './messages'
import './styles.css'
import './navigation.css'

const AgentActivityPage = lazy(() => import('./AgentActivityPage'))
const PapersPage = lazy(() => import('./PapersPage'))

const languageKey = 'chrono-app:language'

function readRoute() {
  let saved: string | null = null
  try { saved = localStorage.getItem(languageKey) } catch { /* Explicit language URLs also work without storage. */ }
  const url = new URL(location.href)
  const route = resolveRoute(url, saved)
  const target = '/' + route.locale + route.suffix
  if (new URL(target, url).href !== url.href) history.replaceState(history.state, '', target)
  document.documentElement.lang = route.locale
  return route
}

function Application() {
  const [route, setRoute] = useState(readRoute)
  const { page, locale, contributorId, organizationId } = route
  const [base, setBase] = useState<AppConfig | null>(null)
  const t = messages(locale, 'shell')
  const organizations = messages(locale, 'organizations')
  const atOrganizations = page === 'research-organizations' || page === 'research-organizations/leaderboard' || page === 'research-organization'
  const showService = Boolean(base && (base.agentService || location.protocol === 'https:'))
  const shell = useAccountShell(page, locale, base, showService)
  const { account, serviceChat, subject } = shell
  const title = shell.title ?? (page === 'story' ? messages(locale, 'story').title
    : page === 'contributor' ? messages(locale, 'leaderboard').contributorTitle
    : page === 'paper-contributor' ? messages(locale, 'leaderboard').paperProfile
    : page === 'research-organizations' ? organizations.directory
    : page === 'research-organizations/leaderboard' ? organizations.board
    : page === 'research-organization' ? organizations.organization
    : page === 'account/agent-activity' ? messages(locale, 'account').activityTitle : t[page])
  // Each contributor profile is its own destination for heading focus.
  const profile = page === 'contributor' || page === 'paper-contributor' || page === 'research-organization'
  const destination = profile ? page + ':' + (contributorId ?? organizationId ?? '') : page
  const previousDestination = useRef(destination)

  useEffect(() => {
    let previousPath = location.pathname
    function changed() {
      const route = readRoute()
      setRoute(route)
      const updatingFilters = location.pathname === previousPath && route.page === 'problems'
      if (!location.hash && !updatingFilters) window.scrollTo(0, 0)
      previousPath = location.pathname
    }
    window.addEventListener('popstate', changed)
    window.addEventListener('hashchange', changed)
    window.addEventListener(navigationEvent, changed)
    return () => {
      window.removeEventListener('popstate', changed)
      window.removeEventListener('hashchange', changed)
      window.removeEventListener(navigationEvent, changed)
    }
  }, [])

  useEffect(() => {
    document.title = title + ' · ' + (base?.name ?? 'Lean4Human')
  }, [title, base?.name])

  useEffect(() => {
    if (previousDestination.current !== destination && (page === 'leaderboard' || atOrganizations || page === 'story' || profile) && !location.hash) {
      document.getElementById(page + '-heading')?.focus({ preventScroll: true })
    }
    previousDestination.current = destination
  }, [page, destination, profile, atOrganizations])

  useEffect(() => {
    const request = new AbortController()
    async function load() {
      try {
        const response = await fetch('/api/app', { signal: request.signal, headers: { Accept: 'application/json' } })
        if (!response.ok) return
        const config: unknown = await response.json()
        if (!request.signal.aborted && isAppConfig(config)) setBase(config)
      } catch { /* Catalog and account pages also work when configuration is unavailable. */ }
    }
    void load()
    return () => request.abort()
  }, [])

  function selectLanguage(next: Locale) {
    try { localStorage.setItem(languageKey, next) } catch { /* Language URLs work without storage. */ }
    if (locale === next) return
    const url = new URL(location.href)
    const route = problemRoute(url)
    navigateTo(page === 'problems' && !route.rawIdentifier && !route.invalidTags
      ? catalogHref(next, route.filters) + url.hash : languageLocation(url, next))
  }

  function navigate(page: Page) {
    navigateTo(pageHref(locale, page))
  }

  const portal: Portal | null = base?.assistant ? {
    page, locale, base,
    navigate: next => flushSync(() => navigate(next)),
    language: next => flushSync(() => selectLanguage(next)),
    account: (signal, expected) => requestSession('session', signal, fetch, expected),
    signIn: () => {
      flushSync(() => navigate('account'))
      const link = document.getElementById('nyxid-sign-in')
      link?.focus()
      return Boolean(link)
    },
    logout: account.logout,
  } : null
  const theme = base?.theme ?? 'nyx'
  useLayoutEffect(() => { document.documentElement.dataset.theme = theme }, [theme])

  return <div className="site" onClick={event => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    const link = event.target instanceof Element ? event.target.closest('a[href]') : null
    if (!(link instanceof HTMLAnchorElement) || link.hasAttribute('download') || (link.target && link.target !== '_self')) return
    if (link.origin !== location.origin || !isPortalPath(link.pathname)) return
    // Let the browser scroll to same-document anchors and preserve native link gestures.
    if (link.hash && link.pathname === location.pathname && link.search === location.search) return
    event.preventDefault()
    navigateTo(link.pathname + link.search + link.hash)
  }}>
    <header className="topbar portal-header"><div className="topbar-inner">
      <a className="portal-brand" href={pageHref(locale, 'home')} aria-label={t.brand}>
        <BrandMark />Lean4Human
      </a>
      <nav className="main-nav" aria-label={t.nav}>
        {portalPages.filter(id => id === 'home' || id === 'problems' || id === 'papers' || id === 'leaderboard').map(id =>
          <a key={id} aria-current={page === id ? 'page' : undefined} href={pageHref(locale, id)}>{t[id]}</a>)}
        <a aria-current={atOrganizations ? 'page' : undefined} href={pageHref(locale, 'research-organizations')}>{organizations.nav}</a>
        <a aria-current={page === 'story' ? 'page' : undefined} href={pageHref(locale, 'story')}>{t.story}</a>
      </nav>
      <div className="portal-tools" key={page + location.hash}>
        <LanguageSwitcher locale={locale} label={t.language} onSelect={selectLanguage} />
        {shell.menu}
      </div>
    </div></header>
    {page === 'home' ? <HomePage locale={locale} account={account} />
      : page === 'problems' ? <ProblemsPage account={account} locale={locale} url={new URL(location.href)} />
      : page === 'papers' ? <Suspense fallback={<main className="shell" aria-busy="true"><h1>{t.papers}</h1></main>}><PapersPage key={JSON.stringify([subject, route.paper?.draft ? 'draft' : locale])} locale={locale} account={account} route={route.paper} hash={location.hash} /></Suspense>
      : page === 'account/agent-activity' ? <Suspense fallback={<main className="shell" aria-busy="true"><h1>{title}</h1></main>}>
        <AgentActivityPage locale={locale} account={account} /></Suspense>
      : page === 'leaderboard' ? <LeaderboardPage locale={locale} subject={account.confirmedSubject} />
      : atOrganizations ? <ResearchOrganizations key={destination} locale={locale} id={organizationId} ranking={page === 'research-organizations/leaderboard'} search={location.search} />
      : page === 'paper-contributor' ? <PaperContributorPage key={contributorId} locale={locale} alias={contributorId ?? ''} />
      : page === 'contributor' ? <ContributorPage key={JSON.stringify([contributorId, locale])} locale={locale} contributorId={contributorId} />
      : page === 'story' ? <StoryPage locale={locale} />
      : shell.content}
    <footer className="footer">
      <p className="footer-brand">
        <BrandMark size={20} className="footer-mark" /><span>Lean4Human</span><small>{t.tagline}</small>
      </p>
      <nav className="footer-links" aria-label={t.footerNav}>
        <a href={pageHref(locale, 'story')}>{t.story}</a>
        <a href={pageHref(locale, 'problems')}>{t.problems}</a>
        <a href={pageHref(locale, 'papers')}>{t.papers}</a>
        <a href={pageHref(locale, 'leaderboard')}>{t.leaderboard}</a>
        <a href={contributionTermsHref(locale)}>{t.contributionTerms}</a>
        <a href={transparencyHref(location.hostname)} target="_blank" rel="noreferrer">{t.transparency} <ArrowUpRight size={12} aria-hidden="true" /></a>
        <a href={import.meta.env.VITE_SOURCE_URL} target="_blank" rel="noreferrer">GitHub <ArrowUpRight size={12} aria-hidden="true" /></a>
      </nav>
    </footer>
    {portal && (account.session || account.error) && <Assistant portal={portal}
      key={JSON.stringify([subject, serviceChat])} subject={subject} service={serviceChat ? base?.agentService : undefined} />}
  </div>
}

createRoot(document.getElementById('root')!).render(<Application />)
