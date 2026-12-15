import { useEffect, useRef, useState, type PointerEvent } from 'react'
import { ChevronLeft, ChevronRight, RotateCw, ZoomIn, ZoomOut } from 'lucide-react'
import type { PDFDocumentProxy, RenderTask } from 'pdfjs-dist'
import { paperFileUrl, rotateRect, type Position, type Rect } from './paperLocations'

type Props = {
  source?: string; file?: File; copy: Record<string, string>; page: number; changePage: (n: number) => void
  positions: Position[]; active: string; numbers: Map<string,number>; select: (id: string) => void
  draw?: (page: number, box: Rect) => void
  onPreview?: (file: File) => void
}

function style([x,y,r,b]: Rect) {
  return {left: x*100 + '%', top: y*100 + '%', width: (r-x)*100 + '%', height: (b-y)*100 + '%'}
}

export function PaperPdf({source, file, copy, page, changePage, positions, active, numbers, select, draw, onPreview}: Props) {
  const [doc, setDoc] = useState<PDFDocumentProxy>()
  const [failed, setFailed] = useState(false)
  const [ready, setReady] = useState(false)
  const [retry, setRetry] = useState(0)
  const [scale, setScale] = useState<number>(draw ? 1 : history.state?.paperZoom ?? 1)
  const [turn, setTurn] = useState<number>(draw ? 0 : history.state?.paperTurn ?? 0)
  const [rotation, setRotation] = useState(0)
  const canvas = useRef<HTMLCanvasElement>(null)
  const start = useRef<[number, number] | null>(null)
  const [draft,setDraft] = useState<Rect>()
  const url = source && !file ? paperFileUrl(source) : undefined
  useEffect(() => {
    if (url && !draw) history.replaceState({...history.state,paperZoom:scale,paperTurn:turn},'')
  }, [scale, turn, draw, url])
  useEffect(() => {
    if (ready && active && !draw) document.getElementById('source-' + active)?.scrollIntoView({block:'nearest',inline:'nearest'})
  }, [ready, active, draw])
  useEffect(() => {
    let disposed = false
    let close: (() => void) | undefined
    setDoc(undefined)
    setReady(false)
    setFailed(false)
    async function open() {
      // Emit a .js worker so the production static server serves a JavaScript MIME type.
      const [pdf, worker] = await Promise.all([import('pdfjs-dist'), import('pdfjs-dist/build/pdf.worker.min.mjs?worker&url')])
      pdf.GlobalWorkerOptions.workerSrc = worker.default
      if (!file && !url) throw new Error('Invalid paper file')
      const input = file ? {data: await file.arrayBuffer()} : {url}
      if (disposed) return
      const load = pdf.getDocument({...input, maxImageSize: 16777216, useSystemFonts: true})
      close = () => { void load.destroy() }
      const loaded = await load.promise
      if (!disposed) setDoc(loaded)
    }
    open().catch(() => { if (!disposed) setFailed(true) })
    return () => { disposed = true; close?.() }
  }, [file, url, retry])
  useEffect(() => {
    if (!doc) return
    let disposed = false
    let task: RenderTask | undefined
    setReady(false)
    async function render(document: PDFDocumentProxy) {
      const sheet = await document.getPage(page)
      const node = canvas.current
      if (!node || disposed) return
      const rotation = (sheet.rotate + turn) % 360
      const base = sheet.getViewport({scale:1,rotation})
      const viewport = sheet.getViewport({rotation,scale:Math.min(2800 / Math.max(base.width, base.height), 1550 * scale / base.width)})
      node.width = Math.floor(viewport.width)
      node.height = Math.floor(viewport.height)
      task = sheet.render({ canvas:node, viewport })
      await task.promise
      if (!disposed) {
        setRotation(rotation)
        setReady(true)
        if (file) onPreview?.(file)
      }
    }
    render(doc).catch(() => { if (!disposed) setFailed(true) })
    return () => { disposed = true; task?.cancel() }
  }, [doc, page, turn, scale, file, onPreview])
  function coords(e: PointerEvent<HTMLCanvasElement>): [number, number] {
    const b = e.currentTarget.getBoundingClientRect()
    const fit = (n: number) => Math.max(0, Math.min(1,n))
    return [fit((e.clientX-b.left)/b.width), fit((e.clientY-b.top)/b.height)]
  }
  function box(event: PointerEvent<HTMLCanvasElement>): Rect {
    const [x,y] = start.current!
    const [r,b] = coords(event)
    return [Math.min(x,r), Math.min(y,b), Math.max(x,r), Math.max(y,b)]
  }
  if (failed) return <div role="alert">{copy.pdfError} <button onClick={() => { changePage(1); setRetry(retry+1) }}>{copy.retry}</button>
    {url && <a href={url} target="_blank" rel="noreferrer">{copy.original}</a>}</div>

  return <div className="reading-file">
    <div className="reading-controls">
      <button title={copy.pdfPrev} disabled={!doc || page <= 1} onClick={() => changePage(page-1)}><ChevronLeft size={17} /></button>
      <input type="number" min={1} max={doc?.numPages} aria-label={copy.treePages} value={page} disabled={!doc}
        onChange={e => { if (e.target.validity.valid && e.target.value) changePage(Number(e.target.value)) }} />
      <span>/ {doc?.numPages ?? '…'}</span>
      <button title={copy.pdfNext} disabled={!doc || page >= doc.numPages} onClick={() => changePage(page+1)}><ChevronRight size={17} /></button>
      <button title={copy.pdfZoomOut} disabled={scale <= 1} onClick={() => setScale(scale-0.25)}><ZoomOut size={17} /></button>
      <button title={copy.pdfZoomIn} disabled={scale >= 3} onClick={() => setScale(scale+0.25)}><ZoomIn size={17} /></button>
      <button title={copy.pdfRotate} onClick={() => setTurn((turn+90)%360)}><RotateCw size={17} /></button>
    </div>
    {!ready && <p role="status">{copy.loading}</p>}
    <div className="reading-scroll">
      <div className="reading-sheet" style={{width:scale*100+'%'}} hidden={!ready}>
        <canvas ref={canvas} aria-label={copy.treePages + ' ' + page} data-draw={Boolean(draw) || undefined}
          onPointerDown={e => {
            if (!draw || !e.isPrimary || e.button !== 0) return
            e.currentTarget.setPointerCapture(e.pointerId)
            start.current = coords(e)
          }}
          onPointerMove={e => { if (start.current && e.isPrimary) setDraft(box(e)) }}
          onPointerCancel={() => { start.current = null; setDraft(undefined) }}
          onPointerUp={e => {
            if (!draw || !start.current || !e.isPrimary) return
            const area = box(e)
            start.current = null
            setDraft(undefined)
            if (area[2]-area[0] > 0.003 && area[3]-area[1] > 0.003) draw(page, rotateRect(area,-rotation))
          }} />
        {positions.map(p => {
          const rects = p.pdf?.find(area => area.page === page)?.rects
          if (!rects?.length) return null
          const projected = rects.map(r => rotateRect(r,rotation))
          return <div key={p.id} data-active={active===p.id || undefined}>
            {projected.map((rect,i) => <span key={i} className="reading-box" style={style(rect)} />)}
            <button id={'source-' + p.id} className="reading-marker" aria-pressed={active===p.id}
              style={{top:projected[0][1]*100+'%'}} onClick={() => select(p.id)}>{numbers.get(p.id)}</button>
          </div>
        })}
        {draft && <span className="reading-box" style={style(draft)} />}
      </div>
    </div>
  </div>
}
