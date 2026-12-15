import { useEffect, useRef, useState } from 'react'
import { BookOpenText, Check, ChevronDown, ChevronRight, ChevronUp, FilePlus2, FileText, FolderOpen, Lock, Plus, Save, Scissors, Trash2, Undo2 } from 'lucide-react'
import { z } from 'zod'
import type en from './messages/en/papers.json'
import type { Locale } from './locale'
import { contributionTermsHref, paperHref, type PaperRoute } from './paperRoutes'
import { paperRequest } from './papers'
import { MathText } from './MathText'
import { PaperLocationEditor } from './PaperLocationEditor'
import { PaperPdf } from './PaperPdf'
import {
  base, descendants, forms, heads, limit, manuscriptEdits, moveSection, outlineOf, pdfDigest, pendingRequest, pointBatches, readChapter,
  recover, rememberRequest, requestBytes, resolveResults, snapshot, treeId,
  type Batch, type Outline, type Point, type Section, type Snapshot, type TreeWrite,
} from './paperTree'
import './paperEditor.css'

type Copy = typeof en & Record<string, string>
type Props = { locale: Locale; subject: string; copy: Copy; route: NonNullable<PaperRoute['draft']> }
const draftLink = (locale: Locale, treeId?: string, revision?: number) => paperHref(locale, { draft: { treeId, revision } })
type Chapter = Awaited<ReturnType<typeof readChapter>>
type Write = TreeWrite | Batch
const initial: Outline = { nodes: [{ key: 'root', title: '', children: [] }] }

function diagnostic(copy: Copy, error: unknown) {
  const err = error as { message?: string; path?: string; diagnostic?: string; status?: number; missing?: number[][] }
  const hint = err.message && Object.hasOwn(copy, err.message) ? copy[err.message] : copy.unavailable
  return [err.status === 413 ? copy.draftLimit : hint, err.path, err.diagnostic, err.missing?.map(p => p.join('–')).join(', ')].filter(Boolean).join(' ')
}

function Drafts({ locale, subject, copy }: Props) {
  const [page, setPage] = useState<z.infer<typeof heads>>()
  const [cursor, setCursor] = useState('')
  const [retry, setRetry] = useState(0)
  const [error, setError] = useState(false)
  useEffect(() => {
    const controller = new AbortController()
    setPage(undefined)
    setError(false)
    paperRequest(base + (cursor ? '?after=' + cursor : ''), subject, { signal: controller.signal }).then(v => {
      if (!controller.signal.aborted) setPage(heads.parse(v))
    }).catch(() => { if (!controller.signal.aborted) setError(true) })
    return () => controller.abort()
  }, [subject, cursor, retry])
  return <>
    <header className="paper-catalog-heading">
      <h1>{copy.drafts}</h1>
      <a className="primary-button" href={draftLink(locale, 'new')}><FilePlus2 size={18} />{copy.draftNew}</a>
    </header>
    {error ? <p role="alert">{copy.unavailable} <button onClick={() => setRetry(retry + 1)}>{copy.retry}</button></p>
      : !page ? <p role="status">{copy.loading}</p>
      : page.trees.length === 0 ? <p>{copy.draftEmpty}</p>
      : <ul className="paper-list">{page.trees.map(row => <li key={row.treeId}>
        <a className="paper-record" href={draftLink(locale, row.treeId)}>
          <BookOpenText size={20} aria-hidden="true" />
          <span className="paper-record-text"><span className="paper-record-title">{row.title || copy.draftUntitled}</span>
            <span className="paper-record-meta">{row.frozen ? copy.draftFrozen : copy.draftEditing} · {copy.draftVersion} {row.revision}</span>
          </span>
        </a>
      </li>)}</ul>}
    {cursor && <button className="secondary-button" onClick={() => setCursor('')}>{copy.firstPage}</button>}
    {page?.nextCursor && <button className="secondary-button" onClick={() => setCursor(page.nextCursor!)}>{copy.nextPage}</button>}
  </>
}

function Contents({ nodes, active, head, copy, select }: {
  nodes: Section[]; active: string; head?: Snapshot; copy: Copy; select: (node: string) => void
}) {
  const [search, setSearch] = useState('')
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set())
  const index = new Map(nodes.map(n => [n.key, n]))
  function branch(key: string, number: string, depth: number) {
    const node = index.get(key)!
    const open = !collapsed.has(key)
    const visible = !search || node.title.toLowerCase().includes(search.toLowerCase())
    const count = head?.pointPins?.[key]?.count ?? 0
    return <li key={key}>
      {visible && <div className="draft-branch" style={{ paddingInlineStart: Math.min(depth, 6) * 11 }}>
        {node.children.length > 0 && !search ? <button aria-label={open ? copy.draftClose : copy.draftOpen}
          aria-expanded={open} onClick={() => {
            const next = new Set(collapsed)
            if (open) next.add(key)
            else next.delete(key)
            setCollapsed(next)
          }}>{open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}</button> : <span />}
        <button aria-current={key === active ? 'location' : undefined} onClick={() => select(key)}>
          {number} {node.title || copy.draftUntitled}
          <small>{node.pages && node.pages.join('–') + ' · '}{node.children.length > 0
            ? copy.draftChildren + ' ' + node.children.length : copy.draftPoints + ' ' + count}
            {head?.pins[key] && <Check size={14} aria-label={copy.draftSaved} />}</small>
        </button>
      </div>}
      {(open || search) && node.children.length > 0 && <ol>
        {node.children.map((child, i) => branch(child, number ? number + '.' + (i + 1) : String(i + 1), depth + 1))}
      </ol>}
    </li>
  }
  return <aside className="draft-contents">
    <h2>{copy.draftOutline}</h2>
    <input type="search" aria-label={copy.draftFind} placeholder={copy.draftFind} value={search} onChange={e => setSearch(e.target.value)} />
    <ol>{branch('root', '', 0)}</ol>
  </aside>
}

function PointFields({ item, copy, change, undo, error }: {
  item: Point; copy: Copy; change: (point: Point) => void; undo?: () => void; error?: string
}) {
  return <details className="draft-point" open={(!item.locator || error) ? true : undefined}>
    <summary>{item.locator || copy.draftLocator} · {copy[item.form]} · {copy['kind-' + item.disposition] ?? item.disposition}</summary>
    {error && <p role="alert">{error}</p>}
    <div className="draft-pair">
      <label>{copy.draftLocator}<input value={item.locator} onChange={e => change({ ...item, locator: e.target.value })} /></label>
      <label>{copy.draftForm}<select value={item.form} onChange={e => change({ ...item, form: e.target.value as Point['form'] })}>
        {forms.map(f => <option key={f} value={f}>{copy[f]}</option>)}
      </select></label>
    </div>
    <label>{copy.draftOrigin}<input value={item.origin} onChange={e => change({ ...item, origin: e.target.value })} /></label>
    <label>{copy.draftQuote}<textarea value={item.quote ?? ''} onChange={e => change({ ...item, quote: e.target.value || undefined })} /></label>
    <label>{copy.draftAssumptions}<textarea value={item.assumptions ?? ''} onChange={e => change({ ...item, assumptions: e.target.value || undefined })} /></label>
    {item.assumptions && <MathText text={item.assumptions} confidential />}
    {(['zh', 'en'] as const).map(lang => <div key={lang}>
      <label>{lang === 'zh' ? copy.draftStatementZh : copy.draftStatementEn}
        <textarea value={item.statement[lang]} onChange={e => change({ ...item, statement: { ...item.statement, [lang]: e.target.value } })} />
      </label>
      <MathText text={item.statement[lang]} confidential />
    </div>)}
    <label>{copy.draftReason}<input value={item.reason} onChange={e => change({ ...item, reason: e.target.value })} /></label>
    {undo && <button onClick={undo}><Undo2 size={15} />{copy.draftDiscard}</button>}
  </details>
}

function Editor({ locale, subject, copy, route }: Props) {
  const id = route.treeId === 'new' ? undefined : route.treeId
  const pinned = Boolean(route.revision)
  const [head, setHead] = useState<Snapshot>()
  const [outline, setOutline] = useState(initial)
  const [pdfMode, setPdfMode] = useState(false)
  const [local, setLocal] = useState<{ file: File; sha256: string }>()
  const [previewed, setPreviewed] = useState<File>()
  const [page, setPage] = useState(1)
  const [active, setActive] = useState('root')
  const [original, setOriginal] = useState('')
  const [texts, setTexts] = useState(new Map<string, string>())
  const [rows, setRows] = useState<Point[]>([])
  const [edits, setEdits] = useState(new Map<string, Point>())
  const [previewKey, setPreviewKey] = useState('')
  const [rejected, setRejected] = useState(new Map<string, string>())
  const [licensed, setLicensed] = useState(false)
  const [busy, setBusy] = useState(Boolean(id))
  const [editingLocations, setEditingLocations] = useState(false)
  const [message, setMessage] = useState('')
  const [error, setError] = useState('')
  const [remote, setRemote] = useState<Chapter>()
  const [unknown, setUnknown] = useState<Write>()
  const [retry, setRetry] = useState(0)
  const body = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  const alive = useRef(new AbortController())
  function show(chapter: Chapter) {
    setHead(chapter.data)
    setOutline(outlineOf(chapter.data))
    setPdfMode(Boolean(chapter.data.pdfSha256 || (chapter.data.frozen && !Object.keys(chapter.data.pins).length)))
    setLocal(prev => prev?.sha256 === chapter.data.pdfSha256 ? prev : undefined)
    setOriginal(chapter.data.material?.text ?? '')
    setRows(chapter.rows)
  }
  useEffect(() => {
    const controller = new AbortController()
    alive.current = controller
    if (id) {
      setBusy(true)
      setError('')
      readChapter(subject, id, 'root', route.revision, controller.signal).then(data => {
        if (!controller.signal.aborted) show(data)
      }).catch(() => { if (!controller.signal.aborted) setError('unavailable') })
        .finally(() => { if (!controller.signal.aborted) setBusy(false) })
    }
    return () => controller.abort()
  }, [id, route.revision, subject, retry])

  const { nodes } = outline
  const node = nodes.find(n => n.key === active)!
  const parent = nodes.find(n => n.children.includes(active))
  const index = parent?.children.indexOf(active) ?? -1
  const blocked = descendants(nodes, active)
  const isLeaf = !node.children.length
  const text = pdfMode ? '' : texts.get(active) ?? original
  const hasText = Boolean(head && Object.keys(head.pins).length)
  const legacyFile = head?.frozen && !hasText && !head.pdfSha256
  const pdfSha256 = pdfMode ? local?.sha256 ?? outline.pdfSha256 : undefined
  const manuscript = outlineOf({ ...outline, pdfSha256 })
  const dirty = !head || texts.size > 0 || (pdfMode && hasText)
    || JSON.stringify(legacyFile && !edits.size ? outlineOf(outline) : manuscript) !== JSON.stringify(outlineOf(head))
  const changed = dirty || edits.size > 0
  const hasPoints = rows.length > 0 || edits.size > 0
  const items = new Map(rows.map(row => [row.key, row]))
  for (const [key, point] of edits) items.set(key, point)
  const preview = items.get(previewKey) ?? items.values().next().value
  const saved = head?.revision ?? 0
  const missing = !text.trim() && !(pdfMode && outline.source) && !hasPoints && isLeaf
  const awaitingPreview = pdfMode && local && local.file !== previewed
  const saves: TreeWrite[] = dirty ? manuscriptEdits(head, texts, pdfMode).map((part, i) => ({
    ...manuscript, treeId: head?.treeId, expectedRevision: saved + i, requestId: crypto.randomUUID(),
    freeze: false, contentLicense: licensed ? 'CC-BY-4.0' : undefined, ...part,
  })) : []
  let batches: Batch[] = []
  let issue = ''
  try { batches = pointBatches(active, saved + saves.length, Array.from(edits.values())) }
  catch (e) { issue = copy.draftItemLimit + ' ' + items.get((e as Error).message)?.locator }
  if (saves.some(s => requestBytes({ ...s, treeId: s.expectedRevision > 0 ? s.treeId ?? '0'.repeat(24) : undefined }) > limit)
    || items.size > 512 || requestBytes({ node, text, points: Array.from(items.values()) }) > limit) issue = copy.draftLimit
  if (nodes.some(n => n.pages && (n.pages[0] <= 0 || n.pages[1] < n.pages[0]))) issue = copy.draftRange
  if (pdfMode && !pdfSha256 && (changed || !legacyFile)) issue = copy.draftFileNeeded
  if (pdfSha256 && outline.source && outline.source.sourceSha256 !== pdfSha256) issue = copy.pdfMismatch

  async function selectFile(file: File) {
    setBusy(true)
    setMessage('')
    setError('')
    try {
      const sha256 = await pdfDigest(file, outline.source?.sourceSha256)
      setPage(1)
      setLocal({ file, sha256 })
    } catch (err) { setError(diagnostic(copy, err)) }
    finally { setBusy(false) }
  }

  useEffect(() => {
    if ((!changed && !editingLocations) || pinned || (!head && outline === initial && !texts.size && !edits.size)) return
    function leave(event: BeforeUnloadEvent) { event.preventDefault() }
    function navigate(event: MouseEvent) {
      const link = event.target instanceof Element && event.target.closest('a')
      if (link && link.target !== '_blank' && !event.metaKey && !event.ctrlKey && !window.confirm(copy.draftLeave)) event.preventDefault()
    }
    window.addEventListener('beforeunload', leave)
    document.addEventListener('click', navigate, true)
    return () => {
      window.removeEventListener('beforeunload', leave)
      document.removeEventListener('click', navigate, true)
    }
  }, [changed, editingLocations, pinned, head, outline, texts, edits, copy])

  function changeNode(delta: Partial<Section>) {
    setOutline({ ...outline, nodes: nodes.map(n => n.key === active ? { ...n, ...delta } : n) })
  }
  async function select(key: string) {
    if (key === active || busy) return
    if (edits.size) { setError(copy.draftBeforeSwitch); return }
    setBusy(true)
    setError('')
    setMessage('')
    try {
      const chapter = head?.nodes.some(n => n.key === key)
        ? await readChapter(subject, head.treeId, key, head.revision, alive.current.signal) : undefined
      setActive(key)
      setRows(chapter?.rows ?? [])
      setOriginal(chapter?.data.material?.text ?? '')
      setRejected(new Map())
    } catch (err) { setError(diagnostic(copy, err)) } finally { setBusy(false) }
  }
  function add(split?: number) {
    const key = crypto.randomUUID()
    const child = { key, title: '', children: [] }
    setOutline({ ...outline, nodes: [...nodes.map(n => n === node ? { ...n, children: [...n.children, key] } : n), child] })
    if (split !== undefined) setTexts(new Map(texts).set(active, text.slice(0, split)).set(key, text.slice(split)))
    void select(key)
  }
  function move(to: string, at?: number) {
    setOutline({ ...outline, nodes: moveSection(nodes, active, to, at) })
  }
  function changePoint(p: Point) {
    setPreviewKey(p.key)
    setEdits(new Map(edits).set(p.key, p))
    setRejected(prev => { const next = new Map(prev); next.delete(p.key); return next })
  }
  async function save(freeze: boolean, resume?: Write, replay = false) {
    if (busy) return
    if (!resume && pdfMode && (hasText || texts.size) && !window.confirm(copy.draftReplaceText)) return
    setBusy(true)
    setError('')
    setMessage('')
    let latest = head
    let current: Write | undefined
    const signal = alive.current.signal
    try {
      const operations: Write[] = resume ? [resume] : freeze ? [{
        ...manuscript, treeId: head?.treeId, expectedRevision: saved, requestId: crypto.randomUUID(),
        freeze: true, contentLicense: 'CC-BY-4.0',
      }] : [...saves, ...batches]
      const confirmed = new Map(rows.map(row => [row.key, row]))
      const failures = new Map<string, string>()
      for (const op of operations) {
        signal.throwIfAborted()
        const request = resume ? resume : { ...op, ...('points' in op ? {} : { treeId: latest?.treeId }), expectedRevision: latest?.revision ?? 0 }
        const path = 'points' in request ? base + '/' + latest!.treeId + '/points' : base
        current = request
        rememberRequest(subject, request.requestId, false)
        const data = resume && !replay
          ? await paperRequest(base + '/requests/' + request.requestId, subject, { signal })
          : await paperRequest(path, subject, { method: 'POST', receipt: true, signal, body: JSON.stringify(request) })
        if ('points' in request) {
          const result = resolveResults(request, data)
          if (!latest || result.treeId !== latest.treeId) throw new Error('pending')
          latest = { ...latest, revision: result.revision, frozen: false }
          for (const failure of result.rejected) failures.set(failure.key, failure.error || failure.status)
          for (const p of request.points) if (!failures.has(p.key)) confirmed.set(p.key, p)
          setRows(Array.from(confirmed.values()))
          setEdits(prev => {
            const next = new Map(prev)
            for (const p of request.points) if (!failures.has(p.key)) next.delete(p.key)
            return next
          })
          setRejected(new Map(failures))
        } else {
          const next = snapshot.parse(data)
          if (next.requestId !== request.requestId || (latest && latest.treeId !== next.treeId)
            || (next.pdfSha256 ?? undefined) !== request.pdfSha256) throw new Error('pending')
          latest = next
          setOutline(outlineOf(next))
          if (next.pdfSha256) {
            setTexts(new Map())
            setOriginal('')
          } else {
            setLocal(undefined)
            setPreviewed(undefined)
          }
          const edit = request.edit
          if (edit) {
            setTexts(prev => { const values = new Map(prev); values.delete(edit.node); return values })
            if (edit.node === active) setOriginal(edit.text ?? '')
          }
        }
        setHead(latest)
        rememberRequest(subject, request.requestId, true)
        setUnknown(undefined)
        current = undefined
      }
      if (latest && operations.some(op => 'points' in op)) {
        show(await readChapter(subject, latest.treeId, active, latest.revision, signal))
      }
      if (failures.size) setError(copy.draftPartial)
      else setMessage(latest?.frozen ? copy.draftFrozen : copy.draftSaved)
    } catch (err) {
      const status = (err as { status?: number }).status
      if (current && (resume && !replay || !status || status >= 500 || status === 408)) {
        setUnknown(current)
        setError(copy.draftPending)
      } else {
        if (current) rememberRequest(subject, current.requestId, true)
        setUnknown(undefined)
        setError(diagnostic(copy, err))
        if (status === 409 && latest) {
          try {
            const remote = await readChapter(subject, latest.treeId, 'root', undefined, signal)
            setRemote(active !== 'root' && remote.data.nodes.some(n => n.key === active)
              ? await readChapter(subject, latest.treeId, active, remote.data.revision, signal) : remote)
          } catch { setError(copy.unavailable) }
        }
      }
    } finally { setBusy(false) }
  }

  if (id && !head) return busy ? <p role="status">{copy.loading}</p>
    : <p role="alert">{copy.unavailable} <button onClick={() => setRetry(retry + 1)}>{copy.retry}</button></p>
  return <section className="draft-editor">
    <header>
      <h1>{nodes[0].title || copy.draftNew}</h1>
      {head && <div className="draft-tools">
        <span>{head.frozen ? copy.draftFrozen : copy.draftEditing} · {copy.draftVersion} {saved}</span>
        <a href={draftLink(locale, head.treeId, pinned ? undefined : saved)}>{pinned ? copy.draftCurrent : copy.draftPinned}</a>
      </div>}
    </header>
    {pinned && <p>{copy.draftReadOnly}</p>}
    <fieldset disabled={busy || Boolean(unknown) || Boolean(remote)} className="draft-grid">
      <fieldset disabled={editingLocations}><Contents nodes={nodes} active={active} head={head} copy={copy} select={select} /></fieldset>
      <div className="draft-work">
        <fieldset disabled={pinned || editingLocations}>
          <label>{copy.draftTitle}<input value={node.title} onChange={e => changeNode({ title: e.target.value })} /></label>
          <div className="draft-pair">
            {[copy.draftFirst, copy.draftLast].map((label, i) => <label key={label}>{label}
              <input type="number" min="1" value={node.pages?.[i] || ''} onChange={e => {
                const pages: [number, number] = node.pages ? [...node.pages] : [0, 0]
                pages[i] = Number(e.target.value)
                changeNode({ pages: pages.some(Boolean) ? pages : undefined })
              }} /></label>)}
          </div>
          {!pinned && <div className="draft-tools">
            {parent && <>
              <label>{copy.draftParent}
                <select value={parent.key} onChange={e => move(e.target.value)}>
                  {nodes.filter(n => !blocked.has(n.key) && !head?.pointPins?.[n.key]?.count).map(n =>
                    <option key={n.key} value={n.key}>{n.title || copy.draftUntitled}</option>)}
                </select>
              </label>
              <button aria-label={copy.draftUp} title={copy.draftUp} disabled={index <= 0} onClick={() => move(parent.key, index - 1)}><ChevronUp size={18} /></button>
              <button aria-label={copy.draftDown} title={copy.draftDown} disabled={index + 1 >= parent.children.length} onClick={() => move(parent.key, index + 1)}><ChevronDown size={18} /></button>
              {isLeaf && !text && !hasPoints && !head?.pins[active] && <button title={copy.draftRemove} aria-label={copy.draftRemove} onClick={() => {
                setOutline({ ...outline, nodes: nodes.filter(n => n !== node).map(n => n === parent ? { ...n, children: n.children.filter(k => k !== active) } : n) })
                setTexts(prev => { const next = new Map(prev); next.delete(active); return next })
                void select(parent.key)
              }}><Trash2 size={17} /></button>}
            </>}
            {!hasPoints && <button onClick={() => add()}><Plus size={16} />{copy.draftAdd}</button>}
          </div>}
          <details className="draft-source">
            <summary>{copy.draftSource}</summary>
            {(['author', 'origin', 'paperIdentity'] as const).map((key, i) => <label key={key}>
              {[copy.draftAuthor, copy.draftOrigin, copy.draftIdentity][i]}
              <input value={outline[key] ?? ''} onChange={e => setOutline({ ...outline, [key]: e.target.value || undefined })} />
            </label>)}
            {(['sourceUrl', 'sourceSha256', 'edition', 'authorization'] as const).map((key, i) => <label key={key}>
              {[copy.draftUrl, copy.draftHash, copy.draftEdition, copy.draftAuthorization][i]}
              <input value={outline.source?.[key] ?? ''} onChange={e => {
                const value = { sourceUrl: '', sourceSha256: '', ...outline.source,
                  [key]: e.target.value || (i < 2 ? '' : undefined) }
                setOutline({ ...outline, source: Object.values(value).some(Boolean) ? value : undefined })
              }} />
            </label>)}
            {head?.source && head.source.sourceSha256 !== outline.source?.sourceSha256 && <p role="status">{copy.draftSourceChanged}</p>}
          </details>
          <div className="draft-original">
            <strong>{copy.draftOriginal}</strong>
            <div role="group" aria-label={copy.draftOriginal}>
              <button aria-pressed={!pdfMode} onClick={() => { setPdfMode(false); setError(''); setMessage('') }}>
                <BookOpenText size={16} />{copy.readingText}</button>
              <button aria-pressed={pdfMode} onClick={() => { setPdfMode(true); setError(''); setMessage('') }}>
                <FileText size={16} />PDF</button>
            </div>
          </div>
          {pdfMode ? <>
            {!pinned && <div className="draft-tools">
              <button onClick={() => picker.current?.click()}><FolderOpen size={16} />{copy.pdfPreview}</button>
              <input ref={picker} hidden type="file" accept="application/pdf,.pdf" onChange={e => {
                const file = e.target.files?.[0]
                e.target.value = ''
                if (file) void selectFile(file)
              }} />
              {local && <strong>{local.file.name}</strong>}
            </div>}
            {pdfSha256 && <small><span>SHA‑256</span><code>{pdfSha256}</code></small>}
            {!pinned && (changed || !head?.frozen) && <small>{copy.draftPdfLocal}</small>}
          </> : (!pinned || text) && <label>{isLeaf ? copy.draftBody : copy.draftIntro}
            <textarea ref={body} rows={8} value={text} onChange={e => setTexts(new Map(texts).set(active, e.target.value))} />
          </label>}
          {!pinned && !hasPoints && text && <button onClick={() => add(body.current?.selectionStart ?? text.length)}>
            <Scissors size={15} />{copy.draftSplit}</button>}
        </fieldset>
        {pdfMode && local && (changed || !head?.frozen) && <PaperPdf key={local.sha256} file={local.file} onPreview={setPreviewed}
          copy={copy} page={page} changePage={setPage} positions={[]} active="" select={() => {}} numbers={new Map()} />}
        {!pinned && head && (changed ? <small>{copy.locationsReady}</small>
          : (pdfMode ? head.frozen : Boolean(text)) && <PaperLocationEditor
            key={head.revision + ':' + active + ':' + pdfMode + ':' + local?.sha256}
            node={active} head={head} rows={rows} pdfMode={pdfMode} file={pdfMode ? local?.file : undefined}
            subject={subject} copy={copy} text={text} onDirty={setEditingLocations} />)}
        <section className="draft-preview">
          <h2>{copy.draftPreview}</h2>
          {text && <MathText text={text} confidential />}
          {outline.source && <p>{outline.source.sourceUrl} · {outline.source.sourceSha256}</p>}
          {isLeaf && preview && <>
            {items.size > 1 ? <label>{copy.draftPoints}
              <select value={preview.key} onChange={e => setPreviewKey(e.target.value)}>
                {Array.from(items.values(), (point, i) => <option key={point.key} value={point.key}>
                  {i + 1}. {point.locator || copy.draftLocator}
                </option>)}
              </select>
            </label> : <p>{preview.locator || copy.draftLocator}</p>}
            {preview.assumptions && <MathText text={preview.assumptions} confidential />}
            <MathText text={locale === 'zh' ? preview.statement.zh || preview.statement.en
              : preview.statement.en || preview.statement.zh} confidential />
          </>}
          {!isLeaf && <ol>{node.children.map(key => <li key={key}><button onClick={() => select(key)}>
            {nodes.find(n => n.key === key)?.title || copy.draftUntitled}</button></li>)}</ol>}
          {missing && <p>{pdfMode ? copy.draftPdfReview : copy.draftNoMaterial}</p>}
        </section>
        {isLeaf && <fieldset disabled={pinned || editingLocations}>
          <h2>{copy.draftPoints} · {items.size}/512</h2>
          {Array.from(items.values(), p => <PointFields key={p.key} item={p} copy={copy} error={rejected.get(p.key)}
            change={changePoint} undo={edits.has(p.key) ? () => {
              const next = new Map(edits)
              next.delete(p.key)
              setEdits(next)
            } : undefined} />)}
          {!pinned && <button disabled={items.size >= 512} onClick={() => changePoint({ key: crypto.randomUUID(),
            locator: '', form: 'conjecture', origin: outline.origin ?? '', reason: '', disposition: 'uncertain', statement: { zh: '', en: '' } })}>
            <Plus size={15} />{copy.draftAddPoint}</button>}
        </fieldset>}
        {!pinned && <div className="draft-save">
          <label className="draft-license"><input type="checkbox" checked={licensed} onChange={e => setLicensed(e.target.checked)} />
            <span>{copy.draftLicense} <a href={contributionTermsHref(locale)} target="_blank" rel="noreferrer">{copy.contributionTerms}</a></span>
          </label>
          {saves.map((s, i) => <small key={i}>{nodes.find(n => n.key === s.edit?.node)?.title ?? nodes[0].title} · {requestBytes({
            ...s, treeId: s.expectedRevision > 0 ? s.treeId ?? '0'.repeat(24) : undefined,
          })} {copy.draftBytes}</small>)}
          {batches.map((b, i) => <small key={i}>{copy.draftBatch} {b.points[0].locator} – {b.points.at(-1)?.locator}
            {' · '}{b.points.length} · {requestBytes(b)} {copy.draftBytes}</small>)}
          {issue && <p role="alert">{issue}</p>}
          <div className="draft-tools">
            <button className="primary-button" disabled={!changed || awaitingPreview || Boolean(issue) || (edits.size > 0 && !licensed)} onClick={() => save(false)}>
              <Save size={16} />{copy.draftSave}</button>
            <button disabled={changed || awaitingPreview || editingLocations || !licensed || Boolean(issue) || (!pdfSha256 && !hasText) || Boolean(head?.frozen)} onClick={() => save(true)}>
              <Lock size={16} />{copy.draftFreeze}</button>
          </div>
          {!changed && !head?.frozen && !pdfSha256 && !hasText && <small>{copy.draftMissingOriginal}</small>}
        </div>}
        {head?.frozen && !changed && <Review key={active + ':' + saved} node={active} version={head}
          subject={subject} copy={copy} locale={locale} />}
      </div>
    </fieldset>
    <div aria-live="polite" className="draft-status">
      {busy ? copy.draftWaiting : message}
      {error && <p role="alert">{error}</p>}
      {unknown && <div className="draft-tools">
        <button disabled={busy} onClick={() => save(false, unknown)}>{copy.draftRecover}</button>
        <button disabled={busy} onClick={() => save(false, unknown, true)}>{copy.draftReplay}</button>
      </div>}
    </div>
    {remote && <section>
      <h2>{copy.draftConflict}</h2>
      <details><summary>{copy.draftRemote} · {remote.data.revision}</summary>
        <pre>{JSON.stringify({ ...outlineOf(remote.data), text: remote.data.material?.text, points: remote.rows }, null, 2)}</pre>
      </details>
      <div className="draft-tools">
        <button onClick={() => {
          if (!remote.data.nodes.some(n => n.key === active)) setActive('root')
          show(remote)
          setEdits(new Map())
          setTexts(new Map())
          setRemote(undefined)
          setError('')
        }}>{copy.draftReload}</button>
        {texts.size > 0 && !pdfMode && !remote.data.pdfSha256 && !edits.size && Array.from(texts.keys()).every(key => remote.data.nodes.some(n => n.key === key))
          && <button onClick={() => { show(remote); setRemote(undefined); setError('') }}>{copy.draftAdopt}</button>}
      </div>
    </section>}
  </section>
}

const reviewReceipt = z.object({ id: treeId, treeScope: z.object({ public: z.boolean().optional() }) })
function Review({ version, node, subject, copy, locale }: Pick<Props, 'subject' | 'copy' | 'locale'> & {
  version: Snapshot; node: string
}) {
  const [publish, setPublish] = useState(false)
  const [round, setRound] = useState<z.infer<typeof reviewReceipt> | null>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [retry, setRetry] = useState(0)
  const [revoked, setRevoked] = useState(false)
  const url = base + '/' + version.treeId + '/reviews'
  const revision = version.revision
  useEffect(() => {
    const controller = new AbortController()
    setError('')
    paperRequest(url + '?revision=' + revision + '&node=' + node, subject, { signal: controller.signal })
      .then(data => { if (!controller.signal.aborted) setRound(reviewReceipt.parse(data)) })
      .catch(err => {
        if (controller.signal.aborted) return
        if (err?.status === 404) setRound(null)
        else setError('draftReviewUnavailable')
      })
    return () => controller.abort()
  }, [url, revision, node, subject, retry])
  async function submit() {
    setBusy(true)
    setError('')
    const payload = { revision, node, public: node === 'root' ? publish : undefined }
    try {
      if (round) {
        await paperRequest(url + '/' + round.id + '/unpublish', subject, { method: 'POST', body: '{}' })
        setRevoked(true)
      } else {
        const result = await paperRequest(url, subject, { method: 'POST', receipt: true, body: JSON.stringify(payload) })
        setRound(reviewReceipt.parse(result))
      }
    } catch (err) {
      setError((err as { status?: number }).status ? diagnostic(copy, err) : copy.draftLost)
    } finally { setBusy(false) }
  }
  return <section className="draft-save">
    {round === undefined && !error && <p role="status">{copy.loading}</p>}
    {round === null && <>
      <p>{copy.draftReviewHint}</p>
      {node === 'root' && <label className="draft-license"><input type="checkbox" checked={publish}
        onChange={e => setPublish(e.target.checked)} />{copy.draftPublish}</label>}
      <button disabled={busy} onClick={submit}>{copy.draftReview}</button>
    </>}
    {round && <>
      <a href={paperHref(locale, { mine: true, id: round.id })}>{copy.draftRounds}</a>
      {revoked ? <p role="status">{copy.draftWithdrawn}</p> : node === 'root' && round.treeScope.public &&
        <button disabled={busy} onClick={submit}>{copy.draftWithdraw}</button>}
    </>}
    {error && <p role="alert">{Object.hasOwn(copy, error) ? copy[error] : error}{' '}
      <button onClick={() => setRetry(retry + 1)}>{copy.retry}</button></p>}
  </section>
}

export default function PaperEditor(props: Props) {
  const { subject, route, copy, locale } = props
  const [pending] = useState(() => pendingRequest(subject))
  const [resolved, setResolved] = useState<{ treeId: string; revision: number }>()
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    if (!pending) return
    const controller = new AbortController()
    recover(subject, pending, controller.signal).then(receipt => {
      if (!controller.signal.aborted) {
        setResolved(receipt)
        rememberRequest(subject, pending, true)
      }
    }).catch(() => { /* The request remains unconfirmed until explicitly checked again. */ })
    return () => controller.abort()
  }, [pending, subject, attempt])
  return <>
    <a className="back-link" href={route.treeId ? draftLink(locale) : paperHref(locale, { mine: true })}>
      ← {route.treeId ? copy.drafts : copy.mine}</a>
    {pending && (resolved ? <p role="status"><a href={draftLink(locale, resolved.treeId)}>
      {copy.draftRecovered} · {copy.draftVersion} {resolved.revision}</a></p>
      : <p role="status">{copy.draftPending} <button onClick={() => setAttempt(attempt + 1)}>{copy.draftRecover}</button></p>)}
    {route.treeId ? <Editor {...props} /> : <Drafts {...props} />}
  </>
}
