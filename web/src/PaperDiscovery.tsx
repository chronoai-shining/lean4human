import { useRef, useState } from 'react'
import { ArrowUpRight, Check, Copy, Search, SlidersHorizontal, X } from 'lucide-react'
import type { Locale } from './locale'
import { MathText } from './MathText'
import { paperHref, discoveryFacets } from './paperRoutes'
import { changeFilter, currentFacet, referenceText, type Bibliography, type DiscoveryDetail, type DiscoveryList, type DiscoveryRoute, type DiscoveryWork } from './paperDiscoveryModel'
import './paperDiscovery.css'

type Props = { locale: Locale; copy: Record<string, string>; route: DiscoveryRoute }
const href = (locale: Locale, directory: DiscoveryRoute) => paperHref(locale, { directory })

export function DiscoverySearch({ route, locale, copy }: Props) {
  const params = new URLSearchParams(route.discovery)
  const value = (key:string) => params.get(key) || ''
  const authors = params.getAll('author')
  const basic = paperHref(locale,{directory:{view:'works', q:route.q}})
  const filters = [...params].filter(([k]) => !['panel','group','facetQ','facetCursor'].includes(k))
  return <section className="discovery">
    <div className="discovery-navigation">
      <h2><SlidersHorizontal size={19} aria-hidden="true" /> {copy.discoverTitle}</h2>
      <a href={basic}>{copy.discoverBasic}</a>
    </div>
    <form key={params.toString()+route.q} action={paperHref(locale,{})} role="search">
      <input type="hidden" name="discover" value="1" />
      {[...params].filter(([key])=>[...discoveryFacets as readonly string[], 'group'].includes(key)).map(([key,v],i) =>
        <input key={i} type="hidden" name={key} value={v} />)}
      <div className="work-search"><label htmlFor="discovery-q">{copy.searchWorks}</label>
        <div className="work-search-field"><Search size={18} aria-hidden="true"/>
          <input id="discovery-q" type="search" name="q" defaultValue={route.q} placeholder={copy.discoverTerms} maxLength={120}/>
          <button type="submit" className="primary-button">{copy.searchButton}</button>
        </div>
      </div>
      <details open={filters.some(([key]) => ['title','author','abstract','authorId','primaryOnly','from','to'].includes(key))}>
        <summary>{copy.discoverFields}</summary>
        <div className="discovery-grid">
          {['title','abstract','author','authorId','from','to'].map(key=>
            <label key={key}>{copy['discover'+key]}
              <input name={key} type={['from','to'].includes(key) ? 'date':'search'} defaultValue={value(key)}
                placeholder={key==='title'?copy.discoverTitleTerms:undefined}/>
            </label>)}
          {authors.slice(1).map((author,i)=><label key={i}>{copy.discoverauthor}<input name="author" defaultValue={author}/></label>)}
          <label>{copy.discoverdateField}<select name="dateField" defaultValue={value('dateField')}>
            {['submitted','revised','collected','progress'].map(key=><option key={key} value={key}>{copy['discover'+key]}</option>)}
          </select></label>
          <label>{copy.discoversort}<select name="sort" defaultValue={value('sort')}>
            {['default','submitted','revised','collected','progress'].map(key=><option key={key} value={key}>{copy['discover'+key]}</option>)}
          </select></label>
          <label><input name="primaryOnly" type="checkbox" value="true" defaultChecked={value('primaryOnly')==='true'}/> {copy.discoverPrimaryOnly}</label>
          <button type="submit" className="secondary-button">{copy.discoverApply}</button>
        </div>
      </details>
    </form>
    <div className="discovery-links">
      {filters.filter(([key,v])=>!(key==='sort'&&v==='default'||key==='dateField'&&v==='submitted')).map(([key,v],i)=>
        <a key={i} href={href(locale,changeFilter(route,key,v,true))}>
          {copy['discover'+key] || key} · {v} <X size={14} aria-hidden="true"/>
        </a>)}
      {Boolean(filters.length || route.q) && <a href={href(locale,{view:'works',discovery:''})}>{copy.discoverReset}</a>}
    </div>
  </section>
}

export function FacetBrowser({ route, locale, copy, data }: Props & {data: DiscoveryList}) {
  const params = new URLSearchParams(route.discovery)
  const group = currentFacet(params)
  const page = data.facets[group]
  const get = (key:string,v:string,multi=false) => href(locale, changeFilter(route,key,v,multi))
  return <section className="discovery discovery-facet">
    <nav aria-label={copy.discoverBrowse}>
      {discoveryFacets.map(key=><a key={key} href={get('group',key)}
        aria-current={group===key?'page':undefined}>{copy['discover'+key]}</a>)}
    </nav>
    <form action={paperHref(locale,{})} key={group + params.get('facetQ')}>
      <input type="hidden" name="discover" value="1"/>
      {route.q && <input type="hidden" name="q" value={route.q}/>}
      {[...params].filter(([k])=>k!=='facetQ'&&k!=='facetCursor').map(([k,v],i)=>
        <input key={i} type="hidden" name={k} value={v}/>)}
      <input type="search" name="facetQ" aria-label={copy.discoverTag} placeholder={copy.discoverTag} defaultValue={params.get('facetQ') || ''}/>
      <button type="submit" aria-label={copy.searchButton} title={copy.searchButton}><Search size={17}/></button>
      {params.get('facetQ') && <a href={get('facetQ','')}>{copy.discoverReset}</a>}
    </form>
    <div className="discovery-links">
      {page?.options.map(option=><a key={option.key} href={get(group,option.key,true)}
        aria-current={params.getAll(group).includes(option.key) ? 'true':undefined}>
        {option[locale==='zh'?'zh':'en'] || option.key} <b>{option.count.toLocaleString(locale)}</b>
      </a>)}
      {!page?.options.length && <span>{copy.discoverNone}</span>}
      {params.has('facetCursor') && <a href={get('facetCursor','')}>{copy.firstPage}</a>}
      {page?.nextCursor && <a href={get('facetCursor',page.nextCursor)}>{copy.discoverMore}</a>}
    </div>
  </section>
}

function Reference({ label, text, copy }: {label:string; text:string; copy:Props['copy']}) {
  const ref=useRef<HTMLTextAreaElement>(null)
  const [message,setMessage]=useState('')
  async function write() {
    try {
      await navigator.clipboard.writeText(text)
      setMessage(copy.discoverCopied)
    } catch {
      ref.current?.focus()
      ref.current?.select()
      setMessage(copy.discoverSelect)
    }
  }
  return <div className="discovery-reference">
    <textarea ref={ref} readOnly aria-label={label} value={text} rows={Math.min(10, text.split('\n').length+2)}/>
    <button className="secondary-button" onClick={()=>void write()}><Copy size={15}/> {copy.discoverCopy} {label}</button>
    <span role="status">{message}</span>
  </div>
}

export function BibliographicRecord({ work, locale, copy, metadata:m, full=false }: Omit<Props,'route'> & {
  work:DiscoveryWork; metadata:Bibliography; full?:boolean
}) {
  const tagHref = (key:string,value:string)=>href(locale,{view:'works',discovery:new URLSearchParams([[key,value]]).toString()})
  const cite = referenceText(m,work.title,work.sourceUrl)
  const tags:[string, string[] | null | undefined][] = [
    ['category',m.categories],['workSubject',m.subjects],['object',m.objects],['method',m.methods],['msc',m.msc],
    ['genre',m.genre?[m.genre]:[]],['language',m.language?[m.language]:[]],
  ]
  return <div className="discovery-bib">
    {work.requestedVersion && <p>{copy.discoverRequested.replace('{version}',work.requestedVersion)}{' '}
      {work.matchSource?.sourceUrl && <a href={work.matchSource.sourceUrl} target="_blank" rel="noreferrer">{work.matchSource.sourceUrl}</a>}</p>}
    <div className="discovery-byline">
      {m.authors?.map(({name,orcid},i)=><a key={i} href={tagHref(orcid?'authorId':'author',orcid||name)}
        title={orcid||copy.discoverNoAuthor}>{name}</a>)}
      {m.journal && <span>{m.journal}</span>}
      {m.submittedDate && <time dateTime={m.submittedDate}>{copy.discoversubmitted} {m.submittedDate}</time>}
      {m.revisedDate && <time dateTime={m.revisedDate}>{copy.discoverrevised} {m.revisedDate}</time>}
      {work.collectedAt && <time dateTime={work.collectedAt}>{copy.discovercollected} {work.collectedAt.slice(0,10)}</time>}
      {work.progressAt && <time dateTime={work.progressAt}>{copy.discoverprogress} {work.progressAt.slice(0,10)}</time>}
      {m.doi && <a href={'https://doi.org/'+m.doi} rel="noreferrer" target="_blank">{m.doi} <ArrowUpRight size={14}/></a>}
    </div>
    <div className="discovery-links">{tags.map(([field,items])=>items?.map((item,i)=>
      <a key={field+item} href={tagHref(field,item)}>
        {field==='category'&&i===0 && <strong>{copy.discoverPrimary} </strong>}{item}
      </a>))}</div>
    {m.abstract && <details open={full || undefined}><summary>{copy.discoverabstract}</summary>
      <MathText text={m.abstract}/>
    </details>}
    {full && <>
      {m.evidenceUrl && <a href={m.evidenceUrl} rel="noreferrer" target="_blank">{copy.discoverAccess} ↗</a>}
      <details><summary>{copy.discoverCite}</summary>
        <Reference label={copy.discoverPlain} text={cite.plain} copy={copy}/>
        {cite.bibtex && <Reference label="BibTeX" text={cite.bibtex} copy={copy}/>}
      </details>
      {!!m.references?.length && <details><summary>{copy.discoverReferences}</summary>
        <ol>{m.references.map((entry,i)=><li key={i}>{entry.url?<a href={entry.url} rel="noreferrer" target="_blank">{entry.citation}</a>:entry.citation}</li>)}</ol>
      </details>}
    </>}
  </div>
}

export function DiscoverySources({ data, locale, copy }: Omit<Props,'route'> & {data:DiscoveryDetail}) {
  const {work,sources,supplements}=data
  function link(item:DiscoveryDetail['supplements'][number] | DiscoveryDetail['sources'][number]) {
    if (item.roundId) return paperHref(locale,{id:item.roundId})
    if (item.treeId && item.revision) return paperHref(locale,{tree:{workId:work.id,treeId:item.treeId,revision:item.revision}})
  }
  return <div className="discovery">
    {!work.roundCount && !data.trees?.length && <p>{copy.discoverUnknown}</p>}
    {!supplements.length && <BibliographicRecord work={work} metadata={work.metadata} locale={locale} copy={copy} full/>}
    {supplements.map((item,i)=><section key={i}>
      <a href={link(item)}>{copy.discoverProvided} · {item.roundId || item.treeId}</a>
      {item.metadata.title && item.metadata.title!==work.title && <h2>{item.metadata.title}</h2>}
      <BibliographicRecord work={{...work,sourceUrl:sources.find(s=>item.roundId ? s.roundId===item.roundId :
        s.treeId===item.treeId && s.revision===item.revision)?.sourceUrl??null}} metadata={item.metadata} locale={locale} copy={copy} full/>
    </section>)}
    {!!sources.length && <details><summary>{copy.discoverInventory}</summary>
      <ul>{sources.map((entry,i)=><li key={i}>
        {entry.sourceUrl && <a href={entry.sourceUrl} rel="noreferrer" target="_blank">{entry.sourceUrl}</a>}{' '}
        {link(entry) && <a href={link(entry)}>{copy.discoverFact} · {entry.roundId || entry.treeId}</a>}{' '}
        {entry.contributor && <span>{copy.discoverAlias} · {entry.contributor}</span>}{' '}
        {entry.supersedes && <a href={paperHref(locale,{id:entry.supersedes})}>{copy.discoverParent}</a>}
      </li>)}</ul>
    </details>}
  </div>
}

export function ProblemSources({ data, index, locale, copy }: Omit<Props,'route'> & {data:DiscoveryDetail; index:number}) {
  const problem=data.problems[index]
  const sources=problem.sources.filter(item=>item.workId!==data.work.id)
  return <>
    <div className="discovery-links">{problem.tags.map(tag=>{
      const key=tag.category==='subject'?'problemSubject':tag.category==='status'?'problemStatus':tag.category
      if(!discoveryFacets.some(f=>f===key)) return null
      return <a key={key+tag.key} href={href(locale,{view:'works',discovery:new URLSearchParams([[key,tag.key]]).toString()})}>
        <Check size={12}/> {tag[locale==='zh'?'zh':'en']}
      </a>
    })}</div>
    {!!sources.length && <details><summary>{copy.discoverElsewhere}</summary>{sources.map((s,i)=>
      <p key={i}><a href={href(locale,{view:'work',workId:s.workId,discovery:''})}>{s.locator || s.sourceUrl || s.workId}</a></p>)}</details>}
  </>
}
