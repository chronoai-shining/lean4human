import { useEffect, useState } from 'react'
import { BookmarkPlus, BookmarkMinus, CheckCheck, RefreshCw, Rss } from 'lucide-react'
import { pageHref, type Locale } from './locale'
import { problemHref } from './problems'
import { paperHref } from './paperRoutes'
import { paperRequest } from './papers'
import { discoveryError, feedPage, followFilter, panelRoute, savedFilters, updateUrl, type DiscoveryRoute, type FeedPage, type SavedFilters } from './paperDiscoveryModel'

type Props = { route:DiscoveryRoute, subject:string|null, locale:Locale, copy:Record<string,string> }
const base='/api/v1/account/paper-follows'
const link=(locale:Locale,directory:DiscoveryRoute)=>paperHref(locale,{directory})

export function PaperUpdates(props:Props) {
  return <Updates key={JSON.stringify([props.subject,props.locale,props.route])} {...props}/>
}

function Updates({route,locale,copy,subject}:Props) {
  const fields=new URLSearchParams(route.discovery)
  const panel=route.view==='works' && fields.get('panel')
  const mine=panel==='following'
  const daily=panel==='updates'
  const feed=mine||daily
  const [saved,setSaved]=useState<SavedFilters>()
  const [page,setPage]=useState<FeedPage>()
  const [error,setError]=useState('')
  const [busy,setBusy]=useState(false)
  const [message,setMessage]=useState('')
  const [refresh,reload]=useState(0)
  const filter=followFilter(route)
  const author=fields.get('authorId')
  const label=route.view==='work'?copy.discoverFollowWork:author&&[...new URLSearchParams(filter)].length===1?copy.discoverFollowAuthor:copy.discoverFollow
  const path=updateUrl(route,locale)
  useEffect(()=>{
    const abort=new AbortController()
    const signal=abort.signal
    const failed=(e:unknown)=>{
      if(signal.aborted)return
      const code=e instanceof Error?e.message:''
      setError(discoveryError(code,copy))
    }
    if(subject) void paperRequest(base,subject,{signal}).then(value=>{
      if(!signal.aborted) setSaved(savedFilters.parse(value))
    }).catch(failed)
    if(daily || (mine && subject)) void paperRequest(path,mine?subject:null,{signal}).then(value=>{
      if(!signal.aborted) setPage(feedPage.parse(value))
    }).catch(failed)
    return ()=>abort.abort()
  },[subject,path,mine,daily,refresh,copy])
  function reset() {
    setError('')
    setSaved(undefined)
    setPage(undefined)
    reload(n=>n+1)
  }
  async function edit(change:Record<string,string>) {
    if(!saved || busy || !subject)return
    setBusy(true)
    setMessage('')
    try {
      const data=await paperRequest(base,subject,{method:'POST',receipt:true,body:JSON.stringify({expectedVersion:saved.version,...change})})
      const next=savedFilters.parse(data)
      if(mine) reset()
      else setSaved(next)
      if('follow' in change)setMessage(copy.discoverFollowed)
    } catch(e) {
      setSaved(undefined)
      if(mine)setPage(undefined)
      setError((e as {status?:number}).status===409?copy.discoverConflict:discoveryError(e instanceof Error?e.message:'',copy))
    } finally { setBusy(false) }
  }
  const stale=mine && saved && page && page.version!==saved.version
  const first={...route,cursor:undefined}
  const latest=page?.events[0]?.position
  const hasRead=(position:string)=>Boolean(page?.readThrough && position<=page.readThrough)
  return <section className="discovery">
    <nav className="discovery-links" aria-label={copy.discoverUpdates}>
      {feed && <a href={link(locale,panelRoute(route,''))}>{copy.discoverTitle}</a>}
      {route.view==='works' && <a href={link(locale,panelRoute(route,'updates'))} aria-current={daily?'page':undefined}>{copy.discoverUpdates}</a>}
      <a href={link(locale,panelRoute(route,'following'))} aria-current={mine?'page':undefined}>{copy.discoverFollowing}</a>
      {!subject?<a href={pageHref(locale,'account')}>{copy.discoverSignIn}</a>:!mine &&
        <button type="button" className="secondary-button" disabled={!saved||busy} onClick={()=>void edit({follow:filter})}><BookmarkPlus size={16}/>{label}</button>}
      <span role="status">{message}</span>
    </nav>
    {daily && <>
      <form className="discovery-grid" action={paperHref(locale,{})}>
        <input type="hidden" name="discover" value="1"/>
        {route.q && <input type="hidden" name="q" value={route.q}/>}
        {[...fields].filter(([k])=>k!=='kind'&&k!=='day').map(([k,v],i)=><input key={i} type="hidden" name={k} value={v}/>)}
        <label>{copy.discoverDay}<input type="date" name="day" defaultValue={fields.get('day')||''}/></label>
        <label>{copy.discoverUpdates}<select name="kind" defaultValue={fields.get('kind')||''}>
          <option value="">{copy.discoverAllKinds}</option>
          {['collected','problem','proved','disproved'].map(k=><option key={k} value={k}>{copy['discover'+k]}</option>)}
        </select></label>
        <button className="primary-button">{copy.discoverApply}</button>
      </form>
      <div className="discovery-links">
        <a href={updateUrl(route,locale,'.rss')}><Rss size={14}/>RSS</a>
        <a href={updateUrl(route,locale,'.atom')}><Rss size={14}/>Atom</a>
      </div>
    </>}
    {mine && saved && <>
      {!saved.filters.length && <p>{copy.discoverNoSaved}</p>}
      {saved.filters.map(raw=>{
        const params=new URLSearchParams(raw)
        const title=[...params].map(([k,v])=>(copy['discover'+k]||k)+' · '+v).join(' / ')
        const q=params.get('q')||undefined
        params.delete('q')
        return <div className="discovery-navigation" key={raw}>
          <a href={link(locale,{view:'works',discovery:params.toString(),q})}>{title||copy.discoverAll}</a>
          <button className="secondary-button" disabled={busy} onClick={()=>void edit({unfollow:raw})}><BookmarkMinus size={15}/>{copy.discoverRemove}</button>
        </div>
      })}
      {!route.cursor && latest && !hasRead(latest) && !stale &&
        <button className="secondary-button" disabled={busy} onClick={()=>void edit({readThrough:latest})}><CheckCheck size={15}/>{copy.discoverMark}</button>}
    </>}
    {(error||stale) && <p role="alert">{error||copy.discoverConflict}{' '}
      <button className="secondary-button" onClick={reset}><RefreshCw size={15}/>{copy.discoverReload}</button></p>}
    {feed && !error && !page && (!mine || subject) && <p role="status">{copy.loading}</p>}
    {feed && page && (!mine || saved && !stale) && <>
      {!page.events.length && <p>{copy.discoverNoEvents}</p>}
      <ul className="work-list">{page.events.map(item=><li key={item.id}>
        <div className="work-citation">
          <div className="discovery-byline">
            {item.occurredAt?<time dateTime={item.occurredAt}>{item.occurredAt.slice(0,10)} UTC</time>:copy.discoverNoDate}
            <strong>{copy['discover'+item.kind]}</strong>
            {mine && <span>{hasRead(item.position)?copy.discoverRead:copy.discoverUnread}</span>}
          </div>
          {item.problemId && <a className="work-title" href={problemHref(locale,item.problemId)}>{item.title}</a>}
          {item.works.map(w=><p key={w.id}><a href={link(locale,{view:'work',workId:w.id,discovery:''})}>{w.title}</a></p>)}
          {item.receiptId && <small>{item.receiptId}</small>}
        </div>
      </li>)}</ul>
      <div className="discovery-links">
        {route.cursor && <a href={link(locale,first)}>{copy.firstPage}</a>}
        {page.nextCursor && <a href={link(locale,{...route,cursor:page.nextCursor})}>{copy.nextPage}</a>}
      </div>
    </>}
  </section>
}
