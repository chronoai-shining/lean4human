import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ArrowUpRight, BookOpenText, FileText, Link2 } from 'lucide-react'
import type { Locale } from './locale'
import { problemHref } from './problems'
import { fragments, type Reading, type ReadingLocation } from './paperLocations'
import { MathText } from './MathText'
import { PaperPdf } from './PaperPdf'
import './paperReading.css'

type Props = {
  data: Reading; text?: string | null; locale: Locale; copy: Record<string, string>; chapterLink: string
}

export function PaperReading({ data, text, copy, locale, chapterLink }: Props) {
  const [active, setActive] = useState(() => location.hash.startsWith('#location-') ? location.hash.slice(10) : '')
  const selected = data.locations.find(row => row.id === active)
  const [pdfMode, setPdfMode] = useState(Boolean(data.pdf && (!text || selected && !selected.text || history.state?.paperPdf)))
  const [page, setPage] = useState<number>(history.state?.paperPage ?? selected?.pdf?.[0]?.page ?? 1)
  const pane = useRef<HTMLDivElement>(null)
  const [compact,setCompact] = useState(false)
  const numbers = new Map(data.locations.map((row,i) => [row.id, i+1]))
  const problems = new Map(data.problems.map(p => [p.problemId, p]))
  const parts = useMemo(() => {
    try { return fragments(text ?? '', data.locations) } catch { return null }
  }, [text, data.locations])
  const visible = pdfMode ? data.locations.filter(row => row.pdf?.some(p => p.page === page)) : data.locations.filter(row => row.text)

  function select(row: ReadingLocation) {
    setActive(row.id)
    history.replaceState({...history.state, paperPdf: pdfMode, paperPage: page}, '', '#location-' + row.id)
    if (row.id === active) document.getElementById('source-' + row.id)?.scrollIntoView({block:'center'})
  }
  useLayoutEffect(() => {
    if (pdfMode && !data.pdf) setPdfMode(false)
    if (data.pdf && page > data.pdf.pageCount) setPage(1)
    history.replaceState({...history.state, paperPdf:pdfMode, paperPage:page},'')
  }, [pdfMode, page, data.pdf])
  useLayoutEffect(() => {
    const root = pane.current
    if (!root) return
    const layout = () => {
      const narrow = root.clientWidth < 730
      setCompact(narrow)
      if (narrow) return
      const top = root.getBoundingClientRect().top
      let bottom = 0
      const offsets = Array.from(root.querySelectorAll<HTMLElement>('aside .reading-note'), el => {
        const anchor = document.getElementById('source-' + el.dataset.id)
        const target = anchor ? anchor.getBoundingClientRect().top - top : 0
        const start = Math.max(bottom, target)
        const margin = start - bottom
        bottom = start + el.offsetHeight
        return {el, margin}
      })
      for (const {el,margin} of offsets) el.style.marginTop = margin + 'px'
    }
    layout()
    const observer = new ResizeObserver(layout)
    observer.observe(root)
    for (const node of root.querySelectorAll('.reading-note,.reading-source,.reading-sheet')) observer.observe(node)
    return () => observer.disconnect()
  }, [data, pdfMode, page, compact])
  useLayoutEffect(() => {
    if (active) document.getElementById('source-' + active)?.scrollIntoView({block: 'nearest'})
  }, [active, pdfMode, page])

  function note(row: ReadingLocation) {
    const p = problems.get(row.problemId)!
    const code = p.problemId.match(/^L4H-\d{8}-\d{6}-([A-Za-z0-9]+)-/)?.[1]
    return <div className="reading-note" key={row.id} data-id={row.id} id={'location-' + row.id}
      data-active={active === row.id || undefined}>
      <button className="reading-marker" title={copy.readingSource} onClick={() => select(row)}>{numbers.get(row.id)}</button>
      <div>
        <a className="reading-title" href={problemHref(locale,p.problemId)} title={p.problemId} onClick={() => select(row)}>
          {p.title} <ArrowUpRight size={15} aria-hidden="true" />
        </a>
        <div className="reading-status">
          <span data-proof={p.status}>{copy['proof-' + p.status]}</span>
          <a title={p.problemId} href={problemHref(locale,p.problemId)} onClick={() => select(row)}>{code ? 'L4H-' + code : p.problemId}</a>
        </div>
        <a href={chapterLink + '#location-' + row.id} className="reading-reference" title={copy.readingSource}
          onClick={e => { if (!e.metaKey && !e.ctrlKey) { e.preventDefault(); select(row) } }}>
          <Link2 size={13} aria-hidden="true" /> {row.locator}
        </a>
        {pdfMode && !row.pdf?.find(p => p.page === page)?.rects.length && <small>{copy.readingOnPage}</small>}
        {pdfMode && (row.pdf?.length ?? 0) > 1 && <div className="reading-pages">{row.pdf?.map(p =>
          <button key={p.page} onClick={() => { select(row); setPage(p.page) }} aria-pressed={page === p.page}>{copy.treePages} {p.page}</button>)}</div>}
      </div>
    </div>
  }

  return <div className="reading-desk">
    <div className="reading-tools">
      {text && <button aria-pressed={!pdfMode} onClick={() => setPdfMode(false)}><BookOpenText size={16} />{copy.readingText}</button>}
      {data.pdf && <button aria-pressed={pdfMode} onClick={() => { setPdfMode(true); if (selected?.pdf?.[0] && !selected.pdf.some(p => p.page === page)) setPage(selected.pdf[0].page) }}>
        <FileText size={16} />PDF</button>}
      <strong>{copy.readingProblems} ({new Set(visible.map(row => row.problemId)).size})</strong>
    </div>
    {active && !selected && <p role="status">{copy.readingMissing}</p>}
    {selected && !(pdfMode ? selected.pdf?.length : selected.text) && <div className="reading-alternative">
      <small>{copy.readingElsewhere}</small>{note(selected)}
    </div>}
    <div ref={pane} className={'reading-spread' + (pdfMode ? ' reading-pdf' : '')}>
      {pdfMode && data.pdf ? <PaperPdf source={data.pdf.url} copy={copy} page={page} changePage={setPage}
        positions={visible} active={active} numbers={numbers} select={id => select(data.locations.find(row => row.id === id)!)} />
        : parts ? <div className="reading-source">{parts.map(part => <span key={part.start}
          className={part.markers.length && /^(?:\$\$[\s\S]*\$\$|\\\[[\s\S]*\\\])$/.test(part.body.trim()) ? 'reading-equation' : undefined}>
          <span data-cited={part.ids.length > 0 || undefined} data-active={part.ids.includes(active) || undefined}>
            <MathText text={part.body} inline />
          </span>
          {part.markers.map(row => <button key={row.id} id={'source-' + row.id} className="reading-marker"
            aria-pressed={active === row.id} title={problems.get(row.problemId)!.title}
            onClick={() => select(row)}>{numbers.get(row.id)}</button>)}
          {compact && part.markers.length > 0 && <div className="reading-inline">{part.markers.map(note)}</div>}
        </span>)}</div>
          : <div><p role="alert">{copy.readingMissing}</p>{text && <MathText text={text} />}</div>}
      {(!compact || pdfMode || !parts) && <aside aria-label={copy.readingProblems}>{visible.map(note)}</aside>}
    </div>
  </div>
}
