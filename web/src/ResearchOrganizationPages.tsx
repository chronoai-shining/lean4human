import { useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowRight, ArrowUpRight, Building2, Check, Copy as CopyIcon, EyeOff, Globe, ListFilter, RefreshCw, Save, Search, Trophy, Users } from 'lucide-react'
import { contributorHref, formatEventTime, navigateTo, organizationHref, pageHref, type Locale } from './locale'
import { messages } from './messages'
import { allProblems, problemHref, readTags, tagName } from './problems'
import {
  affiliationChange, directoryParams, profileParams, readAffiliation, readOrganization, readOrganizationBoard,
  readOrganizationDirectory, saveOrganizationSettings, validPublication,
  type Affiliation, type Organization, type OrganizationBoard, type OrganizationDirectory,
} from './researchOrganizations'
import './researchOrganizations.css'

type Copy = Record<string, string>
type Settings = Parameters<typeof saveOrganizationSettings>[1]
type SaveSettings = (change: Settings) => void

function PublicationSettings({ organization, save, copy }: {
  organization: Affiliation['organizations'][number]; save: SaveSettings; copy: Copy
}) {
  const [published, publish] = useState(organization.published)
  const [discoverable, discover] = useState(organization.discoverable)
  const [listed, list] = useState(organization.listed)
  const [description, describe] = useState(organization.description)
  const [website, link] = useState(organization.website)
  const draft = { published, discoverable, listed, description: description.trim(), website: website.trim() }
  const valid = validPublication(draft)
  const modified = (Object.keys(draft) as (keyof typeof draft)[]).some(field => draft[field] !== organization[field])
  return <details className="research-publication">
    <summary>{copy.manage} <bdi>{organization.name}</bdi></summary>
    <label className="research-field">{copy.description} ({[...draft.description].length}/500)
      <textarea rows={3} value={description} onChange={e => describe(e.target.value.replace(/[\r\n]+/g, ' '))} />
    </label>
    <label className="research-field">{copy.website}
      <input type="url" value={website} placeholder="https://" onChange={e => link(e.target.value)} />
    </label>
    {!valid && <p role="alert">{copy.invalid}</p>}
    <label><input type="checkbox" checked={published} onChange={e => {
      publish(e.target.checked)
      if (!e.target.checked) { list(false); discover(false) }
    }} />{copy.publish}</label>
    <label><input type="checkbox" disabled={!published} checked={discoverable} onChange={e => discover(e.target.checked)} />{copy.discover}</label>
    <label><input type="checkbox" disabled={!published} checked={listed} onChange={e => list(e.target.checked)} />{copy.list}</label>
    <button className="secondary-button" disabled={!valid || !modified}
      onClick={() => save({ id: organization.id, version: organization.version, ...draft })}>
      <Save size={15} aria-hidden="true" />{copy.savePublication}
    </button>
  </details>
}

function AffiliationEditor({ locale, current, busy, save, reload }: {
  locale: Locale; current: Affiliation; busy: boolean; save: SaveSettings; reload: () => void
}) {
  const copy = messages(locale, 'organizations')
  const [change, edit] = useState(() => affiliationChange(current, current.organizationId))
  const selected = current.organizations.find(item => item.id === change.organizationId)
  const missing = current.organizationId && !current.organizations.some(item => item.id === current.organizationId)
  const modified = change.organizationId !== current.organizationId || change.share !== current.share
  return <fieldset className="research-choice" disabled={busy}>
    <legend>{copy.select}</legend>
    {current.organizationsUnavailable ? <p role="alert">{copy.orgsUnavailable} <button className="secondary-button" onClick={reload}>
      <RefreshCw size={15} aria-hidden="true" />{copy.retry}</button></p>
      : !current.organizations.length && <p>{copy.noOrganizations}</p>}
    <select value={change.organizationId ?? ''} aria-label={copy.select}
      onChange={e => edit(affiliationChange(current, e.target.value || null))}>
      <option value="">{copy.none}</option>
      {missing && <option disabled value={current.organizationId!}>{current.organizationName || copy.previous}</option>}
      {current.organizations.map(item => <option value={item.id} key={item.id}>{item.name}</option>)}
    </select>
    {selected?.published && selected.publicId &&
      <a className="honors-cta" href={organizationHref(locale, selected.publicId)}>{copy.view} <ArrowRight size={15} aria-hidden="true" /></a>}
    {change.organizationId && <label>
      <input type="checkbox" checked={change.share} disabled={!change.share && (!current.githubLinked || !selected)}
        onChange={e => edit({ ...change, share: e.target.checked })} />
      {copy.share}
    </label>}
    {!current.githubLinked && <p>{copy.link}</p>}
    {change.share && <p>{copy.confirmation}</p>}
    <p>{copy.history}</p>
    <div className="account-links">
      <button className="primary-button" disabled={!modified} onClick={() => save(change)}>
        <Save size={15} aria-hidden="true" />{current.organizationId && !change.organizationId ? copy.remove : copy.save}
      </button>
      {current.hasShared && <button className="secondary-button" onClick={() =>
        save({ version: current.version, organizationId: current.organizationId, share: false, revokeHistory: true })}>
        <EyeOff size={15} aria-hidden="true" />{copy.revoke}
      </button>}
    </div>
    {current.organizations.filter(org => org.role === 'admin').map(org =>
      <PublicationSettings key={org.id} organization={org} save={save} copy={copy} />)}
  </fieldset>
}

export function AccountOrganization({ locale, subject, refreshSession }: {
  locale: Locale; subject: string; refreshSession: () => void
}) {
  const copy = messages(locale, 'organizations')
  const [current, setCurrent] = useState<Affiliation>()
  const [revision, setRevision] = useState(0)
  const [notice, setNotice] = useState('')
  const [busy, setBusy] = useState(false)
  const write = useRef<AbortController | null>(null)
  function reload() {
    setCurrent(undefined)
    setRevision(value => value + 1)
  }
  useEffect(() => {
    const request = new AbortController()
    readAffiliation(subject, request.signal).then(result => {
      if (!request.signal.aborted) setCurrent(result)
    }).catch(error => {
      if (request.signal.aborted) return
      setNotice('unavailable')
      if (error.message === 'signedOut') refreshSession()
    })
    return () => { request.abort(); write.current?.abort() }
  }, [subject, revision, refreshSession])

  async function save(change: Settings) {
    if (write.current) return
    const request = new AbortController()
    write.current = request
    setBusy(true)
    setNotice('')
    try {
      await saveOrganizationSettings(subject, change, request.signal)
      if (!request.signal.aborted) { setNotice('saved'); reload() }
    } catch (error) {
      if (request.signal.aborted) return
      const status = error instanceof Error ? error.message : ''
      setCurrent(undefined)
      setNotice(status === 'conflict' || status === 'denied' ? status : 'saveFailed')
      if (status === 'signedOut' || status === 'conflict') refreshSession()
    } finally {
      write.current = null
      if (!request.signal.aborted) setBusy(false)
    }
  }
  const failed = notice && notice !== 'saved'
  return <section className="account-card" aria-labelledby="research-affiliation">
    <h2 id="research-affiliation"><Building2 aria-hidden="true" />{copy.mine}</h2>
    <div className="account-body">
      {notice && <p role={failed ? 'alert' : 'status'}>{copy[notice]}</p>}
      {current ? <AffiliationEditor current={current} save={save} busy={busy} reload={reload} locale={locale} />
        : failed ? <button className="secondary-button" onClick={() => { setNotice(''); reload() }}>
          <RefreshCw size={15} aria-hidden="true" />{copy.reload}</button>
          : <p role="status">{copy.loading}</p>}
      <a className="honors-cta" href={pageHref(locale, 'research-organizations')}>{copy.directory} <ArrowRight size={15} aria-hidden="true" /></a>
    </div>
  </section>
}

function Rankings({ board, locale }: { board: OrganizationBoard; locale: Locale }) {
  const copy = messages(locale, 'organizations')
  return <>
    <div className="leaderboard-time">
      <span>{copy.updated} <time dateTime={board.updatedAt}>{formatEventTime(locale, board.updatedAt)}</time></span>
    </div>
    <div className="leaderboard-rankings">
      {(['openResolutions', 'formalizations'] as const).map(category => <section key={category}>
        <h2 id={category}>{copy[category]}</h2>
        {!board[category].length ? <p className="leaderboard-empty">{copy.empty}</p> :
          <table aria-labelledby={category}>
            <thead><tr>
              <th scope="col">{copy.rank}</th><th scope="col">{copy.organization}</th>
              <th scope="col">{copy.contributors}</th><th scope="col">{copy.count}</th>
            </tr></thead>
            <tbody>{board[category].map(row => <tr key={row.id}>
              <td>{row.rank}</td>
              <th scope="row"><a href={organizationHref(locale, row.id)}><bdi>{row.name}</bdi></a></th>
              <td>{row.contributors.toLocaleString(locale)}</td><td>{row.count.toLocaleString(locale)}</td>
            </tr>)}</tbody>
          </table>}
      </section>)}
    </div>
  </>
}

type SubjectNames = Map<string, string>
type Team = OrganizationDirectory['entries'][number]
type Work = Organization['entries'][number]

function href(path: string, params: URLSearchParams, changes: Record<string, string | number> = {}) {
  const next = new URLSearchParams(params)
  for (const [key, value] of Object.entries(changes)) {
    if (value) next.set(key, String(value))
    else next.delete(key)
  }
  return path + (next.size ? '?' + next : '')
}

function Avatar({ team }: { team: Team | Organization }) {
  const [failed, setFailed] = useState(false)
  return team.avatarUrl && !failed
    ? <img className="org-avatar" src={team.avatarUrl} loading="lazy" referrerPolicy="no-referrer" alt="" onError={() => setFailed(true)} />
    : <Building2 className="org-avatar" aria-hidden="true" />
}

function Pager({ locale, params, next, authors }: { locale: Locale; params: URLSearchParams; next: number | null; authors?: boolean }) {
  const copy = messages(locale, 'organizations')
  const key = authors ? 'contributorOffset' : 'offset'
  const offset = Number(params.get(key))
  if (!offset && next === null) return null
  return <nav className="org-pager" aria-label={copy.pages}>
    {offset > 0 && <a href={href(location.pathname, params, { [key]: Math.max(0, offset - 20) })}>
      <ArrowLeft size={15} aria-hidden="true" />{copy.previousPage}</a>}
    <span>{Math.floor(offset / 20) + 1}</span>
    {next !== null && <a href={href(location.pathname, params, { [key]: next })}>{copy.nextPage}<ArrowRight size={15} aria-hidden="true" /></a>}
  </nav>
}

function Evidence({ work, locale }: { work: Work; locale: Locale }) {
  const copy = messages(locale, 'organizations')
  return <div className="org-proof">
    <a className="leaderboard-evidence" href={problemHref(locale, work.problemId)} data-verdict={work.verdict}>
      <span className="leaderboard-work-title">{(locale === 'zh' ? work.titleZh : work.titleEn)?.trim() || work.title}</span>
      <span className="leaderboard-work-meta"><span>{copy[work.verdict]}</span><span>{copy[work.category]}</span>
        <time dateTime={work.verifiedAt}>{formatEventTime(locale, work.verifiedAt)}</time>
      </span>
    </a>
    <a href={contributorHref(locale, work.githubId)}><bdi translate="no">@{work.login}</bdi></a>
  </div>
}

function Subjects({ names, params, subjects, copy }: {
  names: SubjectNames; params: URLSearchParams; subjects: Team['subjects']; copy: Copy
}) {
  const selected = params.get('subject') || ''
  return <select name="subject" aria-label={copy.subject} defaultValue={selected}>
    <option value="">{copy.allSubjects}</option>
    {selected && !subjects.some(row => row.key === selected) && <option value={selected}>{names.get(selected) ?? selected}</option>}
    {subjects.map(row => <option key={row.key} value={row.key}>{names.get(row.key) ?? row.key} ({row.count})</option>)}
  </select>
}

function Directory({ data, locale, names, params }: {
  data: OrganizationDirectory; locale: Locale; names: SubjectNames; params: URLSearchParams
}) {
  const copy = messages(locale, 'organizations')
  const path = pageHref(locale, 'research-organizations')
  return <>
    <form className="org-filters" role="search" onSubmit={e => {
      e.preventDefault()
      const form = new FormData(e.currentTarget)
      navigateTo(href(path, new URLSearchParams(), { q: String(form.get('q')).trim(), subject: String(form.get('subject')), sort: String(form.get('sort')) }))
    }}>
      <input type="search" name="q" aria-label={copy.search} placeholder={copy.search} defaultValue={params.get('q') ?? ''} />
      <Subjects {...{ names, params, copy }} subjects={data.subjects} />
      <select name="sort" defaultValue={params.get('sort') || ''} aria-label={copy.sort}>
        <option value="">{copy.recent}</option><option value="name">{copy.byName}</option><option value="total">{copy.byTotal}</option>
      </select>
      <button className="primary-button"><Search size={16} aria-hidden="true" />{copy.find}</button>
    </form>
    <div className="org-results"><span>{copy.results.replace('{count}', data.total.toLocaleString(locale))}</span>
      {params.size > 0 && <a href={path}>{copy.clear}</a>}</div>
    {!data.entries.length && <p className="leaderboard-empty">{params.size ? copy.noMatches : copy.emptyDirectory}</p>}
    <ul className="org-directory">{data.entries.map(team => {
      const url = organizationHref(locale, team.id) + (params.size ? '?directory=' + encodeURIComponent(params.toString()) : '')
      return <li key={team.id}>
        <Avatar team={team} />
        <div>
          <h2><a href={url}><bdi>{team.name}</bdi> <ArrowUpRight size={16} aria-hidden="true" /></a></h2>
          {team.description && <p>{team.description}</p>}
          <div className="org-meta">
            <span>{copy.count} <b>{team.total.toLocaleString(locale)}</b></span>
            <span>{copy.contributors} <b>{team.contributors.toLocaleString(locale)}</b></span>
            {team.subjects.slice(0, 3).map(row => <a key={row.key} href={href(path, params, { subject: row.key, offset: 0 })}>{names.get(row.key) ?? row.key}</a>)}
          </div>
        </div>
        {team.latest && <div className="org-latest"><span>{copy.latest}</span><Evidence work={team.latest} locale={locale} /></div>}
      </li>
    })}</ul>
    <Pager locale={locale} params={params} next={data.nextOffset} />
  </>
}

function OrganizationProfile({ page, locale, names, params }: {
  page: Organization; locale: Locale; names: SubjectNames; params: URLSearchParams
}) {
  const copy = messages(locale, 'organizations')
  const path = organizationHref(locale, page.id)
  const tab = params.get('tab') || 'overview'
  const [shared, setShared] = useState<'copied' | 'copyFailed'>()
  const shown = tab === 'overview' ? page.entries.slice(0, 3) : page.entries
  const view = (key: string) => href(path, params, { tab: key === 'overview' ? '' : key, offset: 0, contributorOffset: 0, subject: '', category: '', verdict: '' })
  return <>
    <div className="org-summary">
      {page.description && <p>{page.description}</p>}
      <div className="org-meta">
        {page.website && <a href={page.website} target="_blank" rel="noreferrer"><Globe size={15} aria-hidden="true" />{new URL(page.website).host}</a>}
        <button type="button" onClick={async () => {
          try { await navigator.clipboard.writeText(new URL(path, location.origin).href); setShared('copied') }
          catch { setShared('copyFailed') }
        }}>{shared === 'copied' ? <Check size={15} aria-hidden="true" /> : <CopyIcon size={15} aria-hidden="true" />}{copy[shared || 'copy']}</button>
        {shared === 'copyFailed' && <input aria-label={copy.copy} readOnly value={new URL(path, location.origin).href} onFocus={e => e.target.select()} />}
      </div>
    </div>
    <nav className="org-sections" aria-label={copy.organization}>
      {['overview', 'works', 'contributors'].map(key => <a key={key} href={view(key)} aria-current={tab === key ? 'page' : undefined}>{copy[key]}</a>)}
    </nav>
    {tab === 'overview' && <>
      <dl className="org-totals">{(['total', 'openResolutions', 'formalizations', 'contributors'] as const).map(key =>
        <div key={key}><dt>{copy[key]}</dt><dd>{page[key].toLocaleString(locale)}</dd></div>)}</dl>
      {page.subjects.length > 0 && <section className="org-subjects">
        <h2>{copy.subject}</h2>
        {page.subjects.map(row => <a key={row.key} href={href(path, params, { tab: 'works', subject: row.key, offset: 0 })}>
          <span>{names.get(row.key) ?? row.key}</span>
          <meter min={0} max={page.total || 1} value={row.count} aria-label={names.get(row.key) ?? row.key} />
          <b>{row.count.toLocaleString(locale)}</b>
        </a>)}
      </section>}
    </>}
    {tab === 'contributors' ? <section className="org-authors">
      <h2><Users size={18} aria-hidden="true" />{copy.contributors} ({page.contributors.toLocaleString(locale)})</h2>
      {!page.authors.length && <p className="leaderboard-empty">{copy.noContributors}</p>}
      {page.authors.map(author => <a key={author.githubId} href={contributorHref(locale, author.githubId)}>
        <bdi translate="no">@{author.login}</bdi><span>{copy.count} {author.count.toLocaleString(locale)}</span>
      </a>)}
      <Pager locale={locale} params={params} next={page.nextContributorOffset} authors />
    </section> : <section className="research-evidence">
      <h2>{tab === 'overview' ? copy.latest : copy.works + ' (' + page.matched.toLocaleString(locale) + ')'}</h2>
      {tab === 'works' && <form className="org-filters" onSubmit={e => {
        e.preventDefault()
        const form = new FormData(e.currentTarget)
        navigateTo(href(path, params, { offset: 0, subject: String(form.get('subject')), verdict: String(form.get('verdict')), category: String(form.get('category')) }))
      }}>
        <Subjects {...{ names, params, copy }} subjects={page.subjects} />
        <select name="category" aria-label={copy.category} defaultValue={params.get('category') || ''}>
          <option value="">{copy.allCategories}</option>
          {['formalizations', 'openResolutions', 'other'].map(key => <option key={key} value={key}>{copy[key]}</option>)}
        </select>
        <select name="verdict" aria-label={copy.verdict} defaultValue={params.get('verdict') || ''}>
          <option value="">{copy.allVerdicts}</option>
          <option value="proved">{copy.proved}</option><option value="disproved">{copy.disproved}</option>
        </select>
        <button className="primary-button"><ListFilter size={16} aria-hidden="true" />{copy.filter}</button>
        {['subject', 'verdict', 'category'].some(key => params.has(key)) && <a href={view('works')}>{copy.clear}</a>}
      </form>}
      {!shown.length && <p className="leaderboard-empty">{copy.noWorks}</p>}
      {shown.map(work => <Evidence key={work.problemId} work={work} locale={locale} />)}
      {tab === 'works' ? <Pager locale={locale} params={params} next={page.nextOffset} /> :
        page.total > shown.length && <a className="honors-cta" href={view('works')}>{copy.allWorks} <ArrowRight size={15} aria-hidden="true" /></a>}
    </section>}
  </>
}

type Result = OrganizationBoard | Organization | OrganizationDirectory | null | 'error'

export function ResearchOrganizations({ locale, id, ranking, search }: {
  locale: Locale; id?: string; ranking: boolean; search: string
}) {
  const copy = messages(locale, 'organizations')
  const [revision, refresh] = useState(0)
  const [loaded, show] = useState<{ search: string; result: Result }>()
  const [names, nameSubjects] = useState<SubjectNames>(new Map())
  const result = loaded?.search === search ? loaded.result : undefined
  const profile = result && result !== 'error' && 'authors' in result ? result : undefined
  const params = new URLSearchParams(search)
  const directory = pageHref(locale, 'research-organizations')
  const back = href(directory, directoryParams(params.get('directory') ?? ''))
  const heading = id ? 'research-organization' : ranking ? 'research-organizations/leaderboard' : 'research-organizations'
  useEffect(() => {
    if (ranking) return
    const controller = new AbortController()
    readTags(locale, allProblems, controller.signal).then(tags => {
      if (!controller.signal.aborted) nameSubjects(new Map(tags.filter(tag => tag.category === 'subject').map(tag => [tag.key, tagName(tag, locale)])))
    }).catch(() => { /* The original subject keys remain usable. */ })
    return () => controller.abort()
  }, [locale, ranking])
  useEffect(() => {
    const request = new AbortController()
    const load = id ? readOrganization(id, profileParams(search), request.signal)
      : ranking ? readOrganizationBoard(request.signal) : readOrganizationDirectory(directoryParams(search), request.signal)
    load.then(data => { if (!request.signal.aborted) show({ search, result: data }) })
      .catch(() => { if (!request.signal.aborted) show({ search, result: 'error' }) })
    return () => request.abort()
  }, [id, ranking, search, revision])
  return <main className="shell leaderboard research-organizations">
    <header className="org-heading">
      {(id || ranking) && <a className="back-link" href={back}><ArrowLeft size={15} aria-hidden="true" />{copy.directory}</a>}
      <div>
        {profile && <Avatar team={profile} />}
        <h1 id={heading + '-heading'} tabIndex={-1}>
          <bdi>{id ? profile?.name || copy.organization : ranking ? copy.board : copy.directory}</bdi>
        </h1>
        {!ranking && <a href={pageHref(locale, 'research-organizations/leaderboard')}><Trophy size={16} aria-hidden="true" />{copy.ranking}</a>}
      </div>
    </header>
    {result === undefined ? <p role="status">{copy.loading}</p>
      : result === null ? <p role="status">{copy.missing}</p>
      : result === 'error' ? <div className="leaderboard-status">
        <p role="alert">{copy.unavailable}</p>
        <button className="secondary-button" onClick={() => { show(undefined); refresh(value => value + 1) }}>
          <RefreshCw size={15} aria-hidden="true" />{copy.retry}
        </button>
        {search && <a href={id ? organizationHref(locale, id) : directory}>{copy.clear}</a>}
      </div>
      : 'authors' in result ? <OrganizationProfile page={result} locale={locale} names={names} params={params} />
        : 'entries' in result ? <Directory data={result} locale={locale} names={names} params={directoryParams(search)} />
          : <Rankings board={result} locale={locale} />}
  </main>
}
