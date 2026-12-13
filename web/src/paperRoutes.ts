import type { Locale } from './locale.ts'

export const dispositions = ['create', 'local', 'external', 'derived', 'uncertain'] as const
export type DispositionKind = typeof dispositions[number]

export const roundStatuses = ['pending', 'adjudicating', 'changes-requested', 'verified', 'materializing', 'completed', 'blocked'] as const
export const workProblemStatuses = ['unproved', 'proved', 'disproved', 'unknown'] as const
export type PaperDirectoryRoute =
  | { view: 'works'; q?: string; cursor?: string }
  | { view: 'rounds'; status?: typeof roundStatuses[number]; before?: string }
  | { view: 'work'; workId: string; status?: typeof workProblemStatuses[number]; problemCursor?: string; roundCursor?: string; q?: string; cursor?: string }

export type PaperRoute = {
  directory?: PaperDirectoryRoute
  from?: PaperDirectoryRoute
  mine?: boolean
  id?: string
  commentId?: string
  disposition?: DispositionKind
}

function directoryPath(route: PaperDirectoryRoute): string {
  const params = new URLSearchParams()
  const path = route.view === 'rounds' ? '/papers/rounds'
    : route.view === 'work' ? '/papers/works/' + encodeURIComponent(route.workId) : '/papers'
  for (const [key, value] of Object.entries(route)) {
    if (value && key !== 'view' && key !== 'workId') params.set(key, value)
  }
  const query = params.toString()
  return path + (query ? '?' + query : '')
}

export function paperPath({ directory, mine, id, commentId, disposition, from }: PaperRoute): string {
  if (directory) return directoryPath(directory)
  const parts = ['papers']
  if (mine) parts.push('mine')
  if (id) {
    parts.push(encodeURIComponent(id))
    if (commentId) parts.push('comments', encodeURIComponent(commentId))
    if (disposition) parts.push('disposition', disposition)
  }
  const source = from && !mine && id ? '?from=' + encodeURIComponent(directoryPath(from)) : ''
  return '/' + parts.join('/') + source
}

export const paperHref = (locale: Locale, route: PaperRoute) => '/' + locale + paperPath(route)
export const contributionTermsHref = (locale: Locale) => paperHref(locale, {}) + '#contribution-terms'

export function paperReturnHref(locale: Locale, route: PaperRoute) {
  if (route.id && route.from && !route.mine) return paperHref(locale, { directory: route.from }) + '#paper-title-' + route.id
  return paperHref(locale, { mine: route.mine })
}

function parseDirectory(path: string, params: URLSearchParams): PaperRoute | null {
  if (path === 'papers/rounds') {
    const status = roundStatuses.find(value => value === params.get('status'))
    if (params.has('status') && !status) return null
    return { directory: { view: 'rounds', status, before: params.get('before') || undefined } }
  }
  const work = /^papers\/works\/([A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*)$/.exec(path)
  if (work) {
    const status = workProblemStatuses.find(value => value === params.get('status'))
    if (params.has('status') && !status) return null
    return { directory: { view: 'work', workId: work[1], status,
      problemCursor: params.get('problemCursor') || undefined, roundCursor: params.get('roundCursor') || undefined,
      q: params.get('q')?.trim() || undefined, cursor: params.get('cursor') || undefined } }
  }
  return null
}

export function parsePaperRoute(path: string, search: string): PaperRoute | null {
  const params = new URLSearchParams(search)
  if (path === 'papers/rounds' || path.startsWith('papers/works/')) return parseDirectory(path, params)
  if (path === 'papers' && !params.has('id') && !params.has('view') && (params.has('q') || params.has('cursor'))) {
    return { directory: { view: 'works', q: params.get('q')?.trim() || undefined, cursor: params.get('cursor') || undefined } }
  }
  // Older bookmarks identify a round, private list or correction in the query.
  const query = new URLSearchParams(path === 'papers' ? search : '')
  const match = /^papers(?:\/(mine))?(?:\/([^/]+)(?:\/comments\/([^/]+))?(?:\/disposition\/([^/]+))?)?$/.exec(path)
  if (!match) return null
  const mine = Boolean(match[1]) || query.get('view') === 'mine'
  let id = query.get('id')
  let commentId = query.get('comment') || undefined
  try {
    if (match[2]) id = decodeURIComponent(match[2])
    if (match[3]) commentId = decodeURIComponent(match[3])
  } catch { return null }
  if (!id) return { mine }
  // The API publishes ObjectIds for rounds and URL-safe base64 digests for corrections.
  if (!/^[\da-f]{24}$/i.test(id) || (commentId && !/^[A-Za-z0-9_-]+$/.test(commentId))) return null
  const requested = match[4] || query.get('disposition')
  const [source, filters] = params.get('from')?.split('?', 2) ?? []
  const from = !mine && source?.startsWith('/') ? parseDirectory(source.slice(1), new URLSearchParams(filters))?.directory : undefined
  return { mine, id: id.toLowerCase(), commentId, disposition: dispositions.find(kind => kind === requested), ...(from && { from }) }
}
