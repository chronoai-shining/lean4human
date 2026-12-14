import { useEffect, useRef, useState } from 'react'
import { Highlighter, Plus, Save, Trash2, Upload } from 'lucide-react'
import { base, pendingRequest, readChapter, rememberRequest, type Point, type Snapshot } from './paperTree'
import { paperRequest } from './papers'
import { byteRange, excerpt, fileReceipt, locationReceipt, privateLocations, type LocationData, type Rect } from './paperLocations'
import { PaperPdf } from './PaperPdf'
import './paperReading.css'

type Props = {
  node: string; head: Snapshot; text: string; rows: Point[]; subject: string
  copy: Record<string,string>; onDirty: (dirty:boolean) => void
}
type Location = LocationData['locations'][number]

export function PaperLocationEditor({node, head, text, rows, subject, copy, onDirty}: Props) {
  const {treeId, revision} = head
  const prefix = base + '/' + treeId
  const [open, setOpen] = useState(false)
  const [data,setData] = useState<LocationData>()
  const [locations,setLocations] = useState<Location[]>([])
  const [retry,setRetry] = useState(0)
  const [notice,setNotice] = useState('')
  const [error,setError] = useState('')
  const [busy,setBusy] = useState(false)
  const [unknown,setUnknown] = useState('')
  const [active,setActive] = useState('')
  const [choice,setChoice] = useState(0)
  const [file,setFile] = useState<File>()
  const [grant,setGrant] = useState(false)
  const fileScope = subject + ':pdf:' + treeId + ':' + revision
  const [upload,setUpload] = useState(() => pendingRequest(fileScope) ?? '')
  const [pendingFile,setPendingFile] = useState('')
  const [page,setPage] = useState(1)
  const [draw,setDraw] = useState(false)
  const selection = useRef<HTMLTextAreaElement>(null)
  const selected = locations.find(l => l.id===active)
  const candidates = [
    ...rows.map(p => ({target:{pointKey:p.key}, title:p.locator})),
    ...(data?.references ?? []).map(r => ({target:r.target, title:[r.title,r.locator].filter(Boolean).join(' · ')})),
  ]
  const isDirty = data && locations !== data.locations
  const filePath = prefix + '/pdf'
  const path = prefix + '/locations'
  useEffect(() => {
    if (!open) return
    const controller = new AbortController()
    const {signal} = controller
    paperRequest(path + '?revision=' + revision + '&node=' + node, subject, {signal}).then(result => {
      if (signal.aborted) return
      const next = privateLocations.parse(result)
      if (next.treeId !== treeId || next.revision !== revision || next.node !== node) throw Error()
      setData(next)
      setLocations(next.locations)
      const pending = pendingRequest(fileScope)
      if (pending && !next.pdf && next.pdfUploadEnabled) {
        paperRequest(filePath + '/requests/' + pending, subject, {signal}).then(result => {
          const receipt = fileReceipt.parse(result)
          if (signal.aborted || receipt.requestId !== pending || receipt.revision !== revision) return
          if (receipt.status === 'withdrawn' || receipt.status === 'ready') {
            rememberRequest(fileScope,pending,true)
            setUpload('')
            if (receipt.pdf) setData({...next,pdf:receipt.pdf})
          } else {
            setPendingFile(receipt.uploadId)
            setNotice(copy.pdfPending)
          }
        }).catch(() => { if (!signal.aborted) setError(copy.pdfPending) })
      }
      setError('')
    }).catch(() => { if (!signal.aborted) setError(copy.unavailable) })
    return () => controller.abort()
  }, [open, retry, path, node, revision, subject, treeId, filePath, fileScope, copy])

  function update(next: Location[]) {
    setLocations(next)
    onDirty(next !== data?.locations)
    setNotice('')
    setError('')
  }
  function choose(id:string) {
    setActive(id)
    const pdf = locations.find(p => p.id === id)?.pdf
    if (pdf?.length) setPage(pdf[0].page)
  }
  function assign(partial:Partial<Pick<Location,'text'|'pdf'>>) {
    const item = selected ?? {id:crypto.randomUUID(), target:candidates[choice].target}
    update(selected ? locations.map(l => l.id === active ? {...l,...partial} : l) : [...locations,{...item,...partial}])
    setActive(item.id)
  }
  function markText() {
    const textarea = selection.current
    if (!textarea || textarea.selectionStart === textarea.selectionEnd) { setError(copy.locationsChoose); return }
    assign({text: byteRange(text,textarea.selectionStart,textarea.selectionEnd)})
  }
  function markPage(page:number, rect?: Rect) {
    const areas = selected?.pdf ?? []
    const old = areas.find(area => area.page === page)
    const rects = rect ? [...(old?.rects ?? []),rect] : []
    assign({ pdf: [...areas.filter(area => area.page !== page),{page,rects}].sort((a,b) => a.page-b.page) })
  }
  async function save() {
    if (!data || busy) return
    const requestId = unknown || crypto.randomUUID()
    setBusy(true)
    setError('')
    try {
      const request = {node, requestId, revision, expectedLocationRevision: data.locationRevision, locations}
      const raw = await paperRequest(path,subject,{method:'POST',receipt:true,body:JSON.stringify(request)})
      const result = locationReceipt.parse(raw)
      if (result.treeId !== treeId || result.revision !== revision || result.node !== node || result.requestId !== requestId
        || result.count !== locations.length || result.locationRevision !== data.locationRevision+1) throw Error()
      setData({...data, locationRevision:result.locationRevision, locations})
      setUnknown('')
      onDirty(false)
      setNotice(copy.locationsSaved)
    } catch (e) {
      const { status, diagnostic, path } = e as {status?:number; diagnostic?:string;path?:string}
      const pending = !status || status >= 500 || status === 408
      setUnknown(pending ? requestId : '')
      setError(pending ? copy.locationsUnknown : status === 409 ? copy.locationsConflict
        : [copy.unavailable, path, diagnostic].filter(Boolean).join(' '))
    } finally {setBusy(false)}
  }
  async function reuse() {
    if (revision <= 1 || !data || busy) return
    setBusy(true)
    setError('')
    try {
      const previous = await readChapter(subject,treeId,node,revision-1)
      if (previous.data.material?.text !== text || JSON.stringify(head.source) !== JSON.stringify(previous.data.source)
        || head.paperIdentity !== previous.data.paperIdentity || JSON.stringify(rows) !== JSON.stringify(previous.rows)) {
        setError(copy.locationsChanged)
        return
      }
      const old = privateLocations.parse(await paperRequest(path + '?revision=' + (revision-1) + '&node=' + node,subject))
      if (old.treeId !== treeId || old.revision !== revision-1 || old.node !== node) throw Error()
      const next = old.locations.filter(l => l.text && candidates.some(c => JSON.stringify(c.target) === JSON.stringify(l.target)))
        .map(l => ({id:l.id, target:l.target, text:l.text}))
      if (next.length) update(next)
      else setError(copy.locationsChanged)
    } catch { setError(copy.unavailable) } finally {setBusy(false)}
  }

  async function publish() {
    if (!file || !grant || !data?.pdfUploadEnabled || busy) return
    setBusy(true)
    setError('')
    const requestId = upload || crypto.randomUUID()
    let submitted = false
    try {
      const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()))
      const sha256 = [...digest].map(b=>b.toString(16).padStart(2,'0')).join('')
      if (head.source && head.source.sourceSha256 !== sha256) { setError(copy.pdfMismatch); return }
      const operation = {requestId, revision, size:file.size, sha256, authorization:copy.pdfGrant}
      rememberRequest(fileScope,requestId,false)
      const lookup = () => paperRequest(filePath + '/requests/' + requestId,subject)
      const start = () => paperRequest(filePath,subject,{method:'POST',receipt:true,body:JSON.stringify(operation)})
      const check = (value:unknown) => {
        const receipt = fileReceipt.parse(value)
        if (receipt.requestId !== requestId || receipt.revision !== revision || receipt.sha256 !== sha256) throw Error()
        return receipt
      }
      let receipt = check(await (upload ? lookup().catch(e => { if (e.status === 404) return start(); throw e }) : start()))
      submitted = true
      setPendingFile(receipt.uploadId)
      if (receipt.status === 'pending') {
        receipt = check(await paperRequest('/api/paper-files/' + receipt.uploadId,subject,{method:'PUT',body:file}))
      }
      if (receipt.status === 'withdrawn') {
        rememberRequest(fileScope,requestId,true)
        setUpload(''); setPendingFile(''); setNotice(copy.pdfWithdrawn)
        return
      }
      if (receipt.status !== 'ready' || receipt.pdf?.sha256 !== sha256) throw Error()
      setData({...data,pdf:receipt.pdf})
      setFile(undefined)
      setGrant(false)
      rememberRequest(fileScope,requestId,true)
      setPendingFile('')
      setUpload('')
      setNotice(copy.pdfDone)
    } catch (err) {
      const {status} = err as {status?:number}
      if (submitted || upload || !status || status >= 500 || status === 408) {
        setUpload(requestId); setError(copy.pdfPending)
      } else { rememberRequest(fileScope,requestId,true); setUpload(''); setError(status === 413 ? copy.pdfTooLarge : copy.unavailable) }
    } finally {setBusy(false)}
  }
  async function withdraw() {
    if (!window.confirm(copy.pdfWithdraw + '?')) return
    setBusy(true)
    setError('')
    try {
      const id = data?.pdf?.uploadId ?? data?.pdf?.url.split('/').at(-1)?.replace(/\.pdf$/, '') ?? pendingFile
      if (!id) throw Error()
      await paperRequest(filePath+'/'+id+'/withdraw',subject,{method:'POST',body:'{}'})
      if (upload) rememberRequest(fileScope,upload,true)
      setUpload('')
      setPendingFile('')
      setFile(undefined)
      setGrant(false)
      setPage(1)
      setData(undefined)
      setRetry(retry+1)
      setDraw(false)
      setNotice(copy.pdfWithdrawn)
    } catch { setError(copy.unavailable) } finally {setBusy(false)}
  }
  function title(l:Location) {
    const label = candidates.find(c => JSON.stringify(c.target) === JSON.stringify(l.target))?.title
    return label ?? copy.readingMissing
  }
  const preview = file ?? data?.pdf?.url
  return <details className="reading-location-editor" onToggle={e => { if (e.currentTarget.open) setOpen(true) }}>
    <summary>{copy.locationsEdit} · {copy.draftVersion} {revision}</summary>
    {!data && !error && <p role="status">{copy.loading}</p>}
    {data && <fieldset disabled={busy}>
      <fieldset disabled={Boolean(unknown)}>
        {locations.length > 0 && <ol>{locations.map(loc => <li key={loc.id}>
          <button onClick={() => choose(loc.id)} aria-pressed={active===loc.id}>{title(loc)}</button>
          {loc.text && <q>{excerpt(text,loc.text)}</q>}
          {loc.pdf?.length ? ' PDF ' + loc.pdf.map(p => p.page).join(', ') : null}
          <button title={copy.locationsClear} onClick={() => {
            if (active === loc.id) choose('')
            update(locations.filter(row => row !== loc))
          }}><Trash2 size={15} /></button>
        </li>)}</ol>}
        {candidates.length > 0 && <>
          {head.frozen && revision > 1 && !data.locationRevision && !isDirty && text &&
            <button onClick={reuse}>{copy.locationsReuse}</button>}
          {selected ? <div className="draft-tools">{title(selected)}
            <button onClick={() => choose('')}><Plus size={16} />{copy.locationsNew}</button></div>
          : <label>{copy.locationsTarget}<select value={choice} onChange={e => setChoice(Number(e.target.value))}>
            {candidates.map((c,i) => <option key={i} value={i}>{c.title}</option>)}
          </select></label>}
          {text && <>
            <label>{copy.readingText}<textarea ref={selection} readOnly value={text} rows={6} /></label>
            <button onClick={markText}><Highlighter size={16} />{copy.locationsText}</button>
          </>}
        </>}
        {data.pdf ? <div className="draft-tools">
          {candidates.length > 0 && <>
            <label className="draft-license"><input type="checkbox" checked={draw} onChange={e => setDraw(e.target.checked)} />{copy.locationsDraw}</label>
            <button onClick={() => markPage(page)}>{copy.locationsPage}</button>
          </>}
          <button disabled={isDirty} onClick={withdraw}>{copy.pdfWithdraw}</button>
        </div> : <label>{copy.pdfPreview}<input type="file" accept="application/pdf"
          onChange={e => { setFile(e.target.files?.[0]); setPage(1); setGrant(false); setError(''); setNotice('') }} /></label>}
        {pendingFile && !data.pdf && <button disabled={isDirty} onClick={withdraw}>{copy.pdfWithdraw}</button>}
        {preview && <PaperPdf key={file ? file.name + file.lastModified : data.pdf?.url} source={data.pdf?.url} file={file}
          copy={copy} page={page} changePage={setPage} positions={locations} active={active} select={choose}
          numbers={new Map(locations.map((r,i) => [r.id,i+1]))} draw={draw ? markPage : undefined} />}
        {file && head.frozen && data.pdfUploadEnabled && (file.size > 12*1024*1024 ? <p role="alert">{copy.pdfTooLarge}</p> : <>
          <label className="draft-license"><input type="checkbox" checked={grant}
            onChange={e => setGrant(e.target.checked)} />{copy.pdfGrant}</label>
          <button disabled={!grant || isDirty} onClick={publish}><Upload size={16}/>{upload ? copy.draftRecover : copy.pdfUpload}</button>
        </>)}
      </fieldset>
      {isDirty && <div className="draft-tools">
        <button onClick={save}><Save size={16}/>{unknown ? copy.retry : copy.locationsSave}</button>
        <button onClick={() => { update(data.locations); setActive(''); setUnknown(''); setRetry(retry+1) }}>{copy.draftDiscard}</button>
      </div>}
    </fieldset>}
    {notice && <p role="status">{notice}</p>}
    {error && <p role="alert">{error} {!data && <button onClick={() => setRetry(retry+1)}>{copy.retry}</button>}</p>}
  </details>
}
