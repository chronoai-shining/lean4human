import { z } from 'zod'
import { workProblemStatuses } from './paperRoutes.ts'

const key = z.string().regex(/^[a-zA-Z0-9_-]{1,96}$/)
const integer = z.number().int().nonnegative()
const span = z.object({ start: integer, end: integer }).refine(r => r.end > r.start)
const unit = z.number().min(0).max(1)
const rect = z.tuple([unit,unit,unit,unit]).refine(([a,b,c,d]) => c > a && d > b)
const position = z.object({
  id: key,
  text: span.nullish(),
  pdf: z.array(z.object({ page: integer.positive(), rects: z.array(rect).default([]) })).nullish(),
})
const reference = z.object({problemId: z.string(), refIndex: integer, refDigest: z.string()})
export function paperFileUrl(value: string) {
  const local = /^\/api\/paper-files\/([a-f0-9]{64})$/.exec(value)
  if (local) return '/api/paper-files/' + local[1]
  const cdn = /^https:\/\/cdn\.unidrop\.io\/([a-z0-9-]+)\/lean4human\/papers\/([a-f0-9]{64})\.pdf$/.exec(value)
  if (cdn) return 'https://cdn.unidrop.io/' + cdn[1] + '/lean4human/papers/' + cdn[2] + '.pdf'
}
const file = z.object({
  uploadId: key.optional(),
  url: z.string().refine(url => paperFileUrl(url) !== undefined),
  sha256: z.string().regex(/^[0-9a-f]{64}$/), pageCount: integer.positive(),
}).refine(f => f.url.endsWith('/' + f.sha256 + '.pdf') || f.url === '/api/paper-files/' + f.sha256)
export const privateLocations = z.object({
  treeId: key, revision: integer, node: key, locationRevision: integer,
  pdfUploadEnabled: z.boolean().default(false),
  pdf: file.nullish(),
  locations: z.array(position.extend({target: z.union([reference, z.object({ pointKey: key })])})),
  references: z.array(z.object({target: reference, title: z.string(), locator: z.string().nullish()})).default([]),
})
export const locationReceipt = z.object({
  treeId: key, revision: integer, node: key, locationRevision: integer, requestId: z.uuid(), count: integer,
})
export const fileReceipt = z.object({
  uploadId: key, requestId: z.uuid(), revision: integer, status: z.enum(['pending','transferring','ready','withdrawn']),
  sha256: z.string(), pdf: file.nullish(),
})
export const reading = z.object({
  locationRevision: integer, pdf: file.nullish(),
  locations: z.array(position.extend({problemId: z.string(), pointKey: key.nullish(), locator: z.string()})),
  problems: z.array(z.object({problemId: z.string(), title: z.string(), status: z.enum(workProblemStatuses)})),
}).refine(r => {
  const ids = new Set(r.problems.map(p => p.problemId))
  return ids.size === r.problems.length && r.locations.every(l => ids.has(l.problemId))
    && new Set(r.locations.map(l => l.id)).size === r.locations.length
})
export type Reading = z.infer<typeof reading>
export type ReadingLocation = Reading['locations'][number]
const archivedFile = z.object({
  sourceUrl: z.string().min(1), authors: z.string().min(1),
  license: z.string().regex(/^https:\/\/creativecommons\.org\/(?:licenses\/by(?:-sa|-nd)?|publicdomain\/(?:zero|mark))\/[0-9.]+\/$/),
  sha256: z.string().regex(/^[a-f0-9]{64}$/), pageCount: integer.positive(),
})
type Work = {id:string;sourceUrl?:string|null}

export function catalogUrl(base: string, work: Work) {
  if (!/^[a-zA-Z0-9_-]/.test(work.id) ||
      !/^https:\/\/cdn\.unidrop\.io\/[a-z0-9-]+\/lean4human\/$/.test(base)) return
  return base + 'papers/catalog/' + work.id.charCodeAt(0)%8 + '.json'
}

export function archiveReading(base:string, work:Work, problems:(Reading['problems'][number] &
  {sourceUrl?:string|null; locator?:string|null})[], index:unknown) {
  if (!catalogUrl(base, work) || !index || typeof index !== 'object' || !Object.hasOwn(index,work.id)) return
  const entries = z.array(archivedFile).safeParse((index as Record<string,unknown>)[work.id])
  if (!entries.success) return
  const entry = entries.data.find(file => file.sourceUrl === work.sourceUrl?.split('#')[0])
  if (!entry) return
  const {sha256,pageCount,sourceUrl,authors,license} = entry
  const pdf = {sha256,pageCount,url:base+'papers/'+sha256+'.pdf'}
  const locations = problems.flatMap(({problemId,locator,sourceUrl:url}) => {
    if (!url || url.split('#')[0] !== sourceUrl) return []
    const page = Number(url.match(/#page=(\d+)(?:&|$)/)?.[1])
    if (!Number.isSafeInteger(page) || page < 1 || page > pageCount) return []
    return [{id:problemId,problemId,locator:locator || '#'+page,pdf:[{page,rects:[]}]}]
  })
  return {authors,license,sourceUrl,data:{pdf,locations,problems,locationRevision:0} satisfies Reading}
}
export type LocationData = z.infer<typeof privateLocations>
export type Position = z.infer<typeof position>
export type Rect = z.infer<typeof rect>

const utf8 = new TextEncoder()
const decode = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })

// The textarea uses UTF-16 with LF line endings. Addresses refer to the exact UTF-8 input.
export function byteRange(raw: string, first: number, last: number) {
  const normal = raw.replace(/\r\n?/g, '\n')
  for (const m of normal.matchAll(/(?<!\\)(\$\$?)(?:\\.|(?!\1)[^\\])*\1|\\\[[\s\S]*?\\\]|\\\([\s\S]*?\\\)/g)) {
    const end = m.index + m[0].length
    if (m.index < first && first < end) first = m.index
    if (m.index < last && last < end) last = end
  }
  const offset = (n: number) => {
    let at = n
    for (const crlf of raw.matchAll(/\r\n/g)) if (crlf.index < at) at++
    return utf8.encode(raw.slice(0, at)).length
  }
  return {start: offset(first), end: offset(last)}
}

export function excerpt(raw: string, range: z.infer<typeof span>) {
  const bytes = utf8.encode(raw)
  if (range.end > bytes.length || range.start >= range.end) throw new RangeError()
  return decode.decode(bytes.subarray(range.start,range.end))
}

export function fragments(text: string, locations: ReadingLocation[]) {
  const bytes = utf8.encode(text)
  const starts = new Map<number, ReadingLocation[]>()
  const ends = new Map<number, ReadingLocation[]>()
  for (const item of locations) {
    if (!item.text) continue
    const { start, end } = item.text
    if (end > bytes.length) throw new RangeError()
    if (!starts.has(start)) starts.set(start, [])
    if (!ends.has(end)) ends.set(end, [])
    starts.get(start)!.push(item)
    ends.get(end)!.push(item)
  }
  const boundaries = [...new Set([0, ...starts.keys(), ...ends.keys(), bytes.length])].sort((a,b) => a-b)
  const active = new Set<string>()
  return boundaries.slice(1).map((end, i) => {
    const start = boundaries[i]
    for (const item of ends.get(start) ?? []) active.delete(item.id)
    for (const item of starts.get(start) ?? []) active.add(item.id)
    return { start, body: decode.decode(bytes.subarray(start,end)), ids: [...active], markers: ends.get(end) ?? [] }
  })
}

export function rotateRect(rect: Rect, degrees: number): Rect {
  let [x,y,r,b] = rect
  for (let d = (degrees % 360 + 360) % 360; d > 0; d -= 90) [x,y,r,b] = [1-b,x,1-y,r]
  return [x,y,r,b]
}
