import type { Locale } from './locale.ts'

export const dispositions = ['create', 'local', 'external', 'derived', 'uncertain'] as const
export type DispositionKind = typeof dispositions[number]

export const roundStatuses = ['pending', 'adjudicating', 'changes-requested', 'verified', 'materializing', 'completed', 'blocked'] as const
export const workProblemStatuses = ['unproved', 'proved', 'disproved', 'unknown'] as const
export const discoveryFacets = ['category','workSubject','problemSubject','problemStatus','form','collection',
  'background','contribution','missing','source','genre','msc','object','method','language'] as const
const discoveryFields = new Set<string>([...discoveryFacets, 'title','author','authorId','abstract','primaryOnly',
  'from','to','dateField','sort','workId','roundId','treeId','revision','facetQ','facetCursor','group','panel','kind','day'])

function discoverySelection(params: URLSearchParams) {
  if (params.get('discover') !== '1') return {}
  const fields = new URLSearchParams()
  for (const [key,value] of params) if (discoveryFields.has(key) && value.trim()) fields.append(key,value.trim())
  return { discovery: fields.toString() }
}

export type PaperDirectoryRoute =
  | { view: 'works'; q?: string; cursor?: string; discovery?: string }
  | { view: 'rounds'; status?: typeof roundStatuses[number]; before?: string }
  | { view: 'work'; workId: string; status?: typeof workProblemStatuses[number]; problemCursor?: string; roundCursor?: string; treeCursor?: string; q?: string; cursor?: string; discovery?: string }

export type PaperTreeRoute = {
  workId: string; treeId: string; revision: number; node?: string; point?: string; after?: number
  disposition?: DispositionKind; pending?: 'true' | 'false'
  from?: Extract<PaperDirectoryRoute, { view: 'work' }>
}

export type PaperRoute = {
  tree?: PaperTreeRoute
  draft?: { treeId?: string; revision?: number }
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
    if (key === 'discovery' && value !== undefined) {
      params.set('discover','1')
      for (const [field, entry] of new URLSearchParams(value)) if (discoveryFields.has(field)) params.append(field, entry)
    } else if (value && key !== 'view' && key !== 'workId') params.set(key, value)
  }
  const query = params.toString()
  return path + (query ? '?' + query : '')
}

export function treePath(tree: PaperTreeRoute, api = false): string {
  const prefix = api ? '/api/v1/paper-works/' : '/papers/works/'
  const path = prefix + encodeURIComponent(tree.workId) + '/trees/' + tree.treeId + '/' + tree.revision
  const params = new URLSearchParams()
  if (tree.point) params.set('point', tree.point)
  else {
    if (tree.node) params.set('node', tree.node)
    if (tree.after) params.set('after', String(tree.after))
  }
  if (tree.disposition) params.set('disposition', tree.disposition)
  if (tree.pending) params.set('pending', tree.pending)
  if (!api && tree.from) params.set('from', directoryPath(tree.from))
  return path + (params.size ? '?' + params : '')
}

export function paperPath({ directory, mine, id, commentId, disposition, from, draft, tree }: PaperRoute): string {
  if (tree) return treePath(tree)
  if (draft) return '/papers/mine/drafts' + (draft.treeId ? '/' + draft.treeId : '') + (draft.revision ? '/' + draft.revision : '')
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

export function workStatusHref(locale: Locale, work: Extract<PaperDirectoryRoute, { view: 'work' }>, status: typeof workProblemStatuses[number]) {
  // The counts cover the entire work, even when discovery matched a subset.
  const directory = work.discovery === undefined ? work : { view: 'work', workId: work.workId } as const
  return paperHref(locale, { directory: { ...directory, status } }) + '#work-problems'
}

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
    return { directory: { view: 'work', workId: work[1], status, ...discoverySelection(params),
      treeCursor: params.get('treeCursor') || undefined,
      problemCursor: params.get('problemCursor') || undefined, roundCursor: params.get('roundCursor') || undefined,
      q: params.get('q')?.trim() || undefined, cursor: params.get('cursor') || undefined } }
  }
  return null
}

export function parsePaperRoute(path: string, search: string): PaperRoute | null {
  const draft = /^papers\/mine\/drafts(?:\/(new|[a-f\d]{24})(?:\/([1-9]\d*))?)?$/.exec(path)
  if (draft) {
    if (draft[2] && (draft[1] === 'new' || !Number.isSafeInteger(Number(draft[2])))) return null
    return { mine: true, draft: { treeId: draft[1], revision: draft[2] ? Number(draft[2]) : undefined } }
  }
  const params = new URLSearchParams(search)
  const tree = /^papers\/works\/([A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*)\/trees\/([0-9a-f]{24})\/([1-9]\d*)$/.exec(path)
  if (tree) {
    const [, workId, treeId, version] = tree
    const revision = Number(version)
    const node = params.get('node') ?? undefined
    const point = params.get('point') ?? undefined
    const after = Number(params.get('after') ?? 0)
    const pending = params.get('pending') ?? undefined
    const disposition = dispositions.find(kind => kind === params.get('disposition'))
    if (!Number.isSafeInteger(revision) || !Number.isSafeInteger(after) || after < 0
      || [node, point].some(v => v !== undefined && !/^[A-Za-z0-9_-]{1,96}$/.test(v))
      || (pending !== undefined && pending !== 'true' && pending !== 'false')
      || (params.has('disposition') && !disposition)) return null
    const [source, filters] = params.get('from')?.split('?', 2) ?? []
    const directory = source?.startsWith('/') ? parseDirectory(source.slice(1), new URLSearchParams(filters))?.directory : undefined
    const from = directory?.view === 'work' && directory.workId === workId ? directory : undefined
    return { tree: { workId, treeId, revision, node, point, after: after || undefined, disposition, pending, from } }
  }
  if (path === 'papers/rounds' || path.startsWith('papers/works/')) return parseDirectory(path, params)
  if (path === 'papers' && !params.has('id') && !params.has('view') && (params.has('q') || params.has('cursor') || params.get('discover') === '1')) {
    return { directory: { view: 'works', ...discoverySelection(params), q: params.get('q')?.trim() || undefined, cursor: params.get('cursor') || undefined } }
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
