import { useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowRight, Building2, EyeOff, RefreshCw, Save } from 'lucide-react'
import { contributorHref, formatEventTime, organizationHref, pageHref, type Locale } from './locale'
import { messages } from './messages'
import { problemHref } from './problems'
import {
  affiliationChange, readAffiliation, readOrganization, readOrganizationBoard, saveOrganizationSettings,
  type Affiliation, type Organization, type OrganizationBoard,
} from './researchOrganizations'
import './researchOrganizations.css'

type Copy = Record<string, string>
type Settings = Parameters<typeof saveOrganizationSettings>[1]
type SaveSettings = (change: Settings) => void

function PublicationSettings({ organization, save, copy }: {
  organization: Affiliation['organizations'][number]; save: SaveSettings; copy: Copy
}) {
  const [published, publish] = useState(organization.published)
  const [listed, list] = useState(organization.listed)
  return <details className="research-publication">
    <summary>{copy.manage} <bdi>{organization.name}</bdi></summary>
    <label><input type="checkbox" checked={published} onChange={e => {
      publish(e.target.checked)
      if (!e.target.checked) list(false)
    }} />{copy.publish}</label>
    <label><input type="checkbox" disabled={!published} checked={listed} onChange={e => list(e.target.checked)} />{copy.list}</label>
    <button className="secondary-button" disabled={published === organization.published && listed === organization.listed}
      onClick={() => save({ id: organization.id, version: organization.version, published, listed })}>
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
      <a className="honors-cta" href={pageHref(locale, 'research-organizations')}>{copy.board} <ArrowRight size={15} aria-hidden="true" /></a>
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

function OrganizationWorks({ page, locale, offsets, navigate }: {
  page: Organization; locale: Locale; offsets: number[]; navigate: (next: number[]) => void
}) {
  const copy = messages(locale, 'organizations')
  return <>
    <div className="honors-totals"><dl>
      {(['total', 'openResolutions', 'formalizations', 'contributors'] as const).map(key =>
        <div key={key}><dt>{copy[key]}</dt><dd>{page[key].toLocaleString(locale)}</dd></div>)}
    </dl></div>
    <section className="research-evidence">
      <h2>{copy.works}</h2>
      {!page.entries.length && <p className="leaderboard-empty">{copy.noWorks}</p>}
      <ol start={offsets.at(-1)! + 1}>
        {page.entries.map(work => <li key={work.problemId}>
          <a className="leaderboard-evidence" href={problemHref(locale, work.problemId)} data-verdict={work.verdict}>
            <span className="leaderboard-work-title">
              {(locale === 'zh' ? work.titleZh : work.titleEn)?.trim() || work.title}
            </span>
            <span className="leaderboard-work-meta">
              <span>{copy[work.verdict]}</span><span>{copy[work.category]}</span>
              <time dateTime={work.verifiedAt}>{formatEventTime(locale, work.verifiedAt)}</time>
            </span>
          </a>
          <a href={contributorHref(locale, work.githubId)}><bdi translate="no">@{work.login}</bdi></a>
        </li>)}
      </ol>
      <div className="account-links">
        {offsets.length > 1 && <button className="secondary-button" onClick={() => navigate(offsets.slice(0, -1))}>
          <ArrowLeft size={15} aria-hidden="true" />{copy.previousPage}</button>}
        {page.nextOffset !== null && <button className="secondary-button" onClick={() => navigate([...offsets, page.nextOffset!])}>
          {copy.nextPage}<ArrowRight size={15} aria-hidden="true" /></button>}
      </div>
    </section>
  </>
}

export function ResearchOrganizations({ locale, id }: { locale: Locale; id?: string }) {
  const copy = messages(locale, 'organizations')
  const [offsets, setOffsets] = useState([0])
  const [result, show] = useState<OrganizationBoard | Organization | null | 'error'>()
  useEffect(() => {
    const request = new AbortController()
    const load = id ? readOrganization(id, offsets.at(-1)!, request.signal) : readOrganizationBoard(request.signal)
    load.then(data => { if (!request.signal.aborted) show(data) })
      .catch(() => { if (!request.signal.aborted) show('error') })
    return () => request.abort()
  }, [id, offsets])
  function navigate(next: number[]) {
    show(undefined)
    setOffsets(next)
    document.getElementById('research-organization-heading')?.focus()
  }
  const profile = result && result !== 'error' && 'entries' in result ? result : undefined
  return <main className="shell leaderboard research-organizations">
    <header className="leaderboard-heading">
      <a className="back-link" href={pageHref(locale, id ? 'research-organizations' : 'leaderboard')}>
        <ArrowLeft size={15} aria-hidden="true" />{id ? copy.board : copy.hall}
      </a>
      <h1 id={id ? 'research-organization-heading' : 'research-organizations-heading'} tabIndex={-1}>
        <bdi>{id ? profile?.name || copy.organization : copy.board}</bdi>
      </h1>
      {!id && <p>{copy.scoring}</p>}
      {profile && <p>{copy.publicOnly}</p>}
    </header>
    {result === undefined ? <p role="status">{copy.loading}</p>
      : result === null ? <p role="status">{copy.missing}</p>
      : result === 'error' ? <div className="leaderboard-status">
        <p role="alert">{copy.unavailable}</p>
        <button className="secondary-button" onClick={() => navigate([...offsets])}>
          <RefreshCw size={15} aria-hidden="true" />{copy.retry}
        </button>
      </div>
      : 'entries' in result ? <OrganizationWorks page={result} locale={locale} offsets={offsets} navigate={navigate} />
        : <Rankings board={result} locale={locale} />}
  </main>
}
