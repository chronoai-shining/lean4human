import { localeSource, permissionBookmark, restoreBookmark } from './browserPolicy.ts'
import { paperPath, parsePaperRoute } from './paperRoutes.ts'
import registry from '../../locales.json' with { type: 'json' }

export type Locale = string
export const { defaultLocale, locales } = registry
const eventTimeFormats = new Map<string, Intl.DateTimeFormat>()

export function formatEventTime(locale: Locale, value?: string | null) {
  if (typeof value !== 'string' || !/(?:Z|[+-]\d{2}:\d{2})$/.test(value)) return
  const instant = Date.parse(value)
  if (!Number.isFinite(instant)) return
  let formatter = eventTimeFormats.get(locale)
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(locale, {
      year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'short',
    })
    eventTimeFormats.set(locale, formatter)
  }
  return formatter.format(instant)
}

export const portalPages = ['home', 'problems', 'papers', 'leaderboard', 'story', 'account', 'account/agent-activity', 'admin', 'permission-guide'] as const
export type Page = typeof portalPages[number]
type OrganizationPage = 'research-organizations' | 'research-organizations/leaderboard'
export type RoutePage = Page | 'contributor' | 'paper-contributor' | 'admin/papers' | OrganizationPage | 'research-organization'
export const agentQuickstartId = 'agent-quickstart'

export function pageHref(locale: Locale, page: Page | 'admin/papers' | OrganizationPage): string {
  return '/' + locale + '/' + (page === 'home' ? '' : page)
}

export function transparencyHref(hostname: string): string {
  const production = ['lean4human.org', 'www.lean4human.org', 'lean4human-lean4human.apps.nyxid.ai'].includes(hostname)
  return production ? 'https://transparency.lean4human.org/explorer/' : 'https://transparency-staging.lean4human.org/explorer/'
}

const contributorPath = /^(paper-)?contributors\/([^/]+)$/
const organizationPath = /^research-organizations\/([a-f0-9]{24})$/

export function organizationHref(locale: Locale, id: string) {
  return pageHref(locale, 'research-organizations') + '/' + encodeURIComponent(id)
}

export function validGitHubId(value: string): boolean {
  return /^[1-9][0-9]{0,19}$/.exec(value)?.[0] === value && BigInt(value) <= 18446744073709551615n
}

export function contributorHref(locale: Locale, githubId: string): string {
  return '/' + locale + '/contributors/' + encodeURIComponent(githubId)
}

export function paperContributorHref(locale: Locale, alias: string): string {
  return '/' + locale + '/paper-contributors/' + encodeURIComponent(alias)
}

export function parseContributorId(path: string): string | undefined {
  const segment = contributorPath.exec(path)?.[2]
  if (segment === undefined) return
  try { return decodeURIComponent(segment) } catch { return segment }
}

function pageAt(path: string): RoutePage | undefined {
  if (!path) return 'home'
  if (path === 'honors') return 'leaderboard'
  if (path === 'admin/papers' || path === 'research-organizations' || path === 'research-organizations/leaderboard') return path
  if (organizationPath.test(path)) return 'research-organization'
  if (path.startsWith('problems/')) return 'problems'
  if (path.startsWith('papers/')) return 'papers'
  const profile = contributorPath.exec(path)
  if (profile) return profile[1] ? 'paper-contributor' : 'contributor'
  return portalPages.find(page => page !== 'home' && page === path)
}

export function isPortalPath(pathname: string): boolean {
  const [code, ...segments] = pathname.slice(1).split('/')
  return locales.some(locale => locale.code === code) && pageAt(segments.join('/').replace(/\/$/, '')) !== undefined
}

export function resolveRoute(url: URL, saved: string | null, languages = registry) {
  const segments = url.pathname.slice(1).split('/')
  const explicit = languages.locales.find(item => item.code === segments[0])
  if (explicit) segments.shift()
  const remembered = languages.locales.find(item => item.code === saved)
  const source = localeSource(Boolean(explicit), Boolean(remembered))
  const locale = source === 'url' ? explicit!.code : source === 'saved' ? remembered!.code : languages.defaultLocale
  let path = segments.join('/').replace(/\/$/, '')
  let hash = url.hash
  let search = url.search
  const fragmentRoute = !path && Boolean(hash) && hash !== '#' + agentQuickstartId
  if (fragmentRoute) {
    // Previously published bookmarks stored the route in the fragment on the locale home.
    const [oldPath, filters] = hash.slice(1).split('?', 2)
    const eligible = Boolean(oldPath) && (filters === undefined || oldPath === 'problems')
    const known = Boolean(pageAt(oldPath))
    const canonical = eligible && known && new URL('/' + oldPath, url).pathname === '/' + oldPath
    if (restoreBookmark(eligible, known, canonical)) {
      path = oldPath
      if (filters) search += (search ? '&' : '?') + filters
    }
    hash = ''
  }
  if (permissionBookmark(path === 'admin', hash === '#permission-guide')) {
    path = 'permission-guide'
    hash = ''
  }
  const page = fragmentRoute && !path ? undefined : pageAt(path)
  if (page === 'leaderboard') return { locale, page, suffix: '/leaderboard' + search + hash }
  if (page === 'papers') {
    const paper = parsePaperRoute(path, search)
    const suffix = (paper ? paperPath(paper) : '/papers/unavailable') + hash
    return { locale, page, suffix, paper }
  }
  const suffix = '/' + (page ? path : 'problems') + search + (page ? hash : '')
  if (page === 'research-organization') return { locale, page, suffix, organizationId: organizationPath.exec(path)?.[1] }
  if (page === 'contributor' || page === 'paper-contributor') return { locale, page, suffix, contributorId: parseContributorId(path) }
  return { locale, page: page ?? 'problems', suffix }
}

export function languageLocation(url: URL, locale: Locale): string {
  return '/' + locale + resolveRoute(url, null).suffix
}

export const navigationEvent = 'chrono-portal-navigate'

export function navigateTo(href: string) {
  if (href === location.pathname + location.search + location.hash) return
  history.pushState(null, '', href)
  window.dispatchEvent(new Event(navigationEvent))
}
