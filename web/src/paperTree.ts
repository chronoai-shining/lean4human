import { z } from 'zod'
import { paperRequest } from './papers.ts'

export const base = '/api/v1/account/paper-trees'
export const limit = 1_048_576
export const treeId = z.string().regex(/^[a-f0-9]{24}$/)
const key = z.string().regex(/^[A-Za-z0-9_-]{1,96}$/)
const revision = z.number().int().positive()
const receipt = z.object({ treeId, revision, requestId: z.uuid() })
const section = z.object({ key, title: z.string(), children: z.array(key), pages: z.tuple([z.number(), z.number()]).nullish() })
const source = z.object({
  sourceUrl: z.string(), sourceSha256: z.string(), edition: z.string().nullish(), authorization: z.string().nullish(),
})
export const heads = z.object({
  trees: z.array(z.object({ treeId, revision, title: z.string(), frozen: z.boolean() })),
  nextCursor: treeId.nullish(),
})
export const snapshot = receipt.extend({
  nodes: z.array(section).min(1), author: z.string().nullish(), origin: z.string().nullish(),
  paperIdentity: z.string().nullish(), source: source.nullish(), frozen: z.boolean(),
  pdfSha256: z.string().regex(/^[a-f0-9]{64}$/).nullish(),
  material: z.object({ node: key, text: z.string().nullish() }).nullish(),
  pins: z.record(key, z.object({ revision, digest: z.string() })),
  pointPins: z.record(key, z.object({ count: z.number().int().nonnegative() })).nullish(),
})
export const forms = ['conjecture', 'open-question', 'proved-in-source', 'definition', 'other'] as const
// Keep fields supplied by richer clients (evidence, dependencies and publication plans).
const point = z.looseObject({
  key, locator: z.string(), statement: z.object({ zh: z.string(), en: z.string() }),
  form: z.enum(forms), origin: z.string(), reason: z.string(), disposition: z.string(),
  assumptions: z.string().nullish(), quote: z.string().nullish(),
})
const pointPage = z.object({ points: z.array(point), nextOffset: z.number().int().nonnegative().nullish() })
const results = receipt.extend({
  results: z.array(z.object({ index: z.number().int().nonnegative(), key: z.string(),
    status: z.enum(['saved', 'rejected', 'conflict']), error: z.string().nullish() })),
})
export type Section = z.infer<typeof section>
export type Snapshot = z.infer<typeof snapshot>
export type Outline = Pick<Snapshot, 'nodes' | 'author' | 'origin' | 'paperIdentity' | 'source' | 'pdfSha256'>
export type Point = z.infer<typeof point>
export type Batch = {
  node: string; expectedRevision: number; contentLicense: 'CC-BY-4.0'; points: Point[]; requestId: string
}
export type TreeWrite = Outline & {
  treeId?: string; expectedRevision: number; requestId: string; freeze: boolean
  edit?: { node: string; text?: string }; contentLicense?: 'CC-BY-4.0'
  clearContent?: true
}

export function outlineOf({ nodes, author, origin, source, paperIdentity, pdfSha256 }: Outline): Outline {
  return { nodes, author, origin, source, paperIdentity, pdfSha256:pdfSha256 ?? undefined }
}

export function manuscriptEdits(head: Snapshot | undefined, texts: Map<string, string>, pdf: boolean):
  Pick<TreeWrite, 'edit' | 'clearContent'>[] {
  if (pdf) return [head && Object.keys(head.pins).length ? {clearContent:true} : {}]
  if (!texts.size) return [{}]
  return Array.from(texts, ([node, value]) => ({edit:{node, text:value || undefined}})).reverse()
}

export async function pdfDigest(file: File, expected?: string) {
  if (file.size > 12 * 1024 * 1024) throw new Error('pdfTooLarge')
  if (await file.slice(0,5).text() !== '%PDF-') throw new Error('pdfError')
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()))
  const value = [...digest].map(b => b.toString(16).padStart(2, '0')).join('')
  if (expected && value !== expected) throw new Error('pdfMismatch')
  return value
}

export function descendants(nodes: Section[], child: string) {
  const byKey = new Map(nodes.map(n => [n.key, n]))
  const blocked = new Set([child])
  for (const id of blocked) byKey.get(id)?.children.forEach(k => blocked.add(k))
  return blocked
}

export function moveSection(nodes: Section[], child: string, parent: string, index?: number) {
  if (child === 'root' || descendants(nodes, child).has(parent)
    || !nodes.some(n => n.key === parent) || !nodes.some(n => n.key === child)) return nodes
  return nodes.map(n => {
    const children = n.children.filter(k => k !== child)
    if (n.key === parent) children.splice(index ?? children.length, 0, child)
    return { ...n, children }
  })
}

const encoder = new TextEncoder()
export const requestBytes = (data: unknown) => encoder.encode(JSON.stringify(data)).byteLength

export function pointBatches(node: string, expectedRevision: number, rows: Point[]) {
  const batches: Batch[] = []
  let bytes = 0
  let batch: Batch | undefined
  for (const p of rows) {
    const size = requestBytes(p)
    if (size > 65_536) throw new RangeError(p.key)
    if (!batch || batch.points.length === 128 || bytes + 1 + size > limit) {
      batch = { requestId: crypto.randomUUID(), expectedRevision: expectedRevision + batches.length, node,
        contentLicense: 'CC-BY-4.0', points: [] }
      bytes = requestBytes(batch)
      batches.push(batch)
    }
    bytes += (batch.points.length ? 1 : 0) + size
    batch.points.push(p)
  }
  return batches
}

export function resolveResults(batch: Batch, response: unknown) {
  const reply = results.parse(response)
  if (reply.requestId !== batch.requestId || reply.results.length !== batch.points.length
    || reply.results.some((result, i) => result.index !== i || result.key !== batch.points[i].key)) {
    throw new Error('pending')
  }
  const rejected = reply.results.filter(r => r.status !== 'saved')
  return { ...reply, rejected }
}

export async function readPoints(subject: string, id: string, version: number, node: string, signal?: AbortSignal) {
  const rows: Point[] = []
  let offset = 0
  for (;;) {
    const query = new URLSearchParams({ revision: String(version), node, offset: String(offset) })
    const page = pointPage.parse(await paperRequest(base + '/' + id + '/points?' + query, subject, { signal }))
    for (const { node: scope, ...p } of page.points) {
      if (scope && scope !== node) throw new Error('unavailable')
      rows.push(p)
    }
    if (page.nextOffset == null) return rows
    if (page.nextOffset <= offset || rows.length > 512) throw new Error('unavailable')
    offset = page.nextOffset
  }
}

export async function readChapter(subject: string, id: string, node: string, version?: number, signal?: AbortSignal) {
  const query = new URLSearchParams({ node })
  if (version) query.set('revision', String(version))
  const data = snapshot.parse(await paperRequest(base + '/' + id + '?' + query, subject, { signal }))
  if (data.treeId !== id || (version && version !== data.revision)
    || (data.material && data.material.node !== node)) throw new Error('unavailable')
  const rows = data.pointPins?.[node]?.count ? await readPoints(subject, id, data.revision, node, signal) : []
  return { data, rows }
}

// Store only the random request handle. Neither text nor client notes survive sign-out.
export const pendingKey = (subject: string) => 'paper-tree:pending:' + subject

export function pendingRequest(subject: string) {
  try { return z.uuid().safeParse(sessionStorage.getItem(pendingKey(subject))).data } catch { return }
}

export function rememberRequest(subject: string, requestId: string, resolved: boolean) {
  try {
    if (!resolved) sessionStorage.setItem(pendingKey(subject), requestId)
    else if (requestId === pendingRequest(subject)) sessionStorage.removeItem(pendingKey(subject))
  } catch { /* Without tab storage the draft list is still recoverable from the server. */ }
}

export async function recover(subject: string, requestId: string, signal?: AbortSignal) {
  const row = receipt.parse(await paperRequest(base + '/requests/' + requestId, subject, { signal }))
  if (row.requestId !== requestId) throw new Error('pending')
  return row
}
