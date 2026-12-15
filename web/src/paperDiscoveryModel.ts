import { z } from 'zod'
import { paperWorkDetail, paperWorks } from './papers.ts'
import { discoveryFacets, type PaperDirectoryRoute } from './paperRoutes.ts'

const text = z.string()
const link = z.url({ protocol: /^https?$/ })
const count = z.int().nonnegative()
const values = z.array(text).nullish()
const metadata = z.object({
  title: text.nullish(), abstract: text.nullish(), journal: text.nullish(), language: text.nullish(), doi: text.nullish(),
  submittedDate: text.nullish(), revisedDate: text.nullish(), genre: text.nullish(), evidenceUrl: link.nullish(),
  authors: z.array(z.object({ name: text, orcid: text.nullish() })).nullish(),
  categories: values, subjects: values, objects: values, methods: values, msc: values,
  references: z.array(z.object({ citation: text, url: link.nullish() })).nullish(),
})
export type Bibliography = z.infer<typeof metadata>
const origin = z.object({ roundId: text.nullish(), treeId: text.nullish(), revision: count.nullish() })
const source = origin.extend({
  workId: text, sourceUrl: link.nullish(), locator: text.nullish(), sourceSha256: text.nullish(),
  supersedes: text.nullish(), contributor: text.nullish(),
})
const work = paperWorkDetail.shape.work.extend({
  metadata, metadataSource: origin.nullish(), matchedProblemCount: count, matchSource:source.nullish(),
  collectedAt:text.nullish(), progressAt:text.nullish(),
  matchedProblemIds: z.array(text), missing: z.array(text), matchKind: text, requestedVersion: text.nullish(),
})
const tag = z.object({ key: text, en: text, zh: text })
export const discoveredWorks = paperWorks.extend({
  works: z.array(work),
  facets: z.record(text, z.object({ options: z.array(tag.extend({count})), nextCursor: text.nullish() })),
})
export const discoveredDetail = paperWorkDetail.extend({
  work, sources: z.array(source),
  supplements: z.array(origin.extend({workId: text, metadata})),
  problems: z.array(paperWorkDetail.shape.problems.element.extend({
    tags: z.array(tag.extend({category:text})), sources: z.array(source),
  })),
})
export type DiscoveryList = z.infer<typeof discoveredWorks>
export type DiscoveryDetail = z.infer<typeof discoveredDetail>
export type DiscoveryWork = z.infer<typeof work>
export type DiscoveryRoute = Exclude<PaperDirectoryRoute, {view:'rounds'}>

export function discoveryError(code:string, copy:Record<string,string>) {
  if (code==='paper_search_index_unavailable' || code==='paper_supplement_index_unavailable') return copy.discoverIndexUnavailable
  if (code==='invalid_paper_discovery_query' || code==='invalid_paper_update_query') return copy.discoverInvalid
  return copy.unavailable
}

export function currentFacet(fields: URLSearchParams) {
  return discoveryFacets.find(key => key === fields.get('group')) ?? 'category'
}

export function selection(route: DiscoveryRoute) {
  const params = new URLSearchParams(route.discovery)
  for (const key of ['group','facetCursor','facetQ','panel','kind','day']) params.delete(key)
  if (route.q) params.set('q', route.q)
  return params
}

export const feedPage = z.object({
  total: count, nextCursor: text.nullish(), version:count.optional(), readThrough:text.nullish(),
  events:z.array(z.object({
    id:text, position:text, kind:z.enum(['collected','problem','proved','disproved']), occurredAt:text.nullish(),
    works:z.array(z.object({id:text,title:text,sourceUrl:link.nullish()})),title:text,problemId:text.nullish(),receiptId:text.nullish(),
  })),
})
export const savedFilters = z.object({version:count, filters:z.array(text), readThrough:text.nullable()})
export type SavedFilters = z.infer<typeof savedFilters>
export type FeedPage = z.infer<typeof feedPage>

export function panelRoute(route:DiscoveryRoute,panel:string): DiscoveryRoute {
  const params=new URLSearchParams(route.discovery)
  for (const k of ['panel','kind','day']) params.delete(k)
  if (panel) params.set('panel',panel)
  return {view:'works',discovery:params.toString(),q:route.q}
}

export function followFilter(route:DiscoveryRoute) {
  return route.view==='work' ? new URLSearchParams({workId:route.workId}).toString() : selection(route).toString()
}

export function updateUrl(route:DiscoveryRoute,locale:string,ext:''|'.rss'|'.atom'='') {
  const params=new URLSearchParams(route.discovery)
  const mine=params.get('panel')==='following'
  const query=mine?new URLSearchParams():selection(route)
  if(!mine) for(const k of ['kind','day']) if(params.get(k)) query.set(k,params.get(k)!)
  query.set('locale',locale)
  if(!ext && route.cursor) query.set('cursor',route.cursor)
  return (mine?'/api/v1/account/paper-follows/updates':'/api/v1/paper-discovery/updates'+ext)+'?'+query
}

export function discoveryUrl(route: DiscoveryRoute, locale: string) {
  const query = selection(route)
  query.set('locale', locale)
  const base = '/api/v1/paper-discovery'
  if (route.view === 'work') {
    for (const key of ['problemCursor','roundCursor','treeCursor','status'] as const) {
      if (route[key]) query.set(key, route[key])
    }
    return base + '/' + encodeURIComponent(route.workId) + '?' + query
  }
  const fields = new URLSearchParams(route.discovery)
  query.set('facet', currentFacet(fields))
  for (const key of ['facetQ','facetCursor']) if (fields.get(key)) query.set(key, fields.get(key)!)
  if (route.cursor) query.set('cursor', route.cursor)
  return base + '?' + query
}

export function changeFilter(route: DiscoveryRoute, key: string, value: string, multiple = false): DiscoveryRoute {
  const fields = new URLSearchParams(route.discovery)
  fields.delete('facetCursor')
  if (key === 'group') fields.delete('facetQ')
  if (!multiple) fields.delete(key)
  if (multiple && fields.getAll(key).includes(value)) fields.delete(key,value)
  else if (value) fields.append(key,value)
  return {view:'works', discovery:fields.toString(), q:route.q}
}

// Only use author-supplied, edition-specific fields. A catalogue label can include an entire citation.
export function referenceText(data: Bibliography, fallback: string, source?: string | null) {
  const authors = data.authors?.map(a => a.name) ?? []
  const date = data.submittedDate
  const url = data.evidenceUrl || source
  const plain = [data.title ? [authors.join(', '), data.title].filter(Boolean).join('. ') : fallback,
    data.journal, date, data.doi && 'https://doi.org/' + data.doi, url].filter(Boolean).join('. ')
  if (!data.title || !authors.length) return { plain }
  const escape = (s: string) => s.replace(/\s+/gu,' ').replace(/[\\{}&%#$~_^]/gu, c =>
    ({'\\':'\\textbackslash{}','~':'\\textasciitilde{}','^':'\\textasciicircum{}'}[c] ?? '\\' + c))
  const fields = [
    ['title', data.title], ['journal', data.journal], ['year', date?.slice(0,4)],
    ['doi', data.doi], ['url', url],
  ].flatMap(([key,v]) => v ? ['  '+key+' = {'+escape(v)+'}'] : [])
  // Double braces preserve the exact spelling and order of individual names.
  fields.unshift('  author = {'+authors.map(name => '{'+escape(name)+'}').join(' and ')+'}')
  const refKey = [authors[0], date?.slice(0,4), data.doi || data.title].join('_').normalize('NFKD')
    .replace(/[^A-Za-z0-9_-]/g,'').slice(0,90)
  return { plain, bibtex: '@'+(data.journal?'article':'misc')+'{'+refKey+',\n'+fields.join(',\n')+'\n}' }
}
