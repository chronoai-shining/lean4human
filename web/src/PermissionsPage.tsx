import { permissionView, savePermission } from './browserPolicy.ts'
import { Fragment, useCallback, useEffect, useRef, useState } from 'react'
import { ArrowLeft, BookOpen, RefreshCw } from 'lucide-react'
import { pageHref } from './locale'
import type { Locale } from './locale'
import { messages } from './messages'
import { accountRuleLists, claimFields, conditionBranches, paperReviewThreshold, requestClaimOptions, requestPermissions, sameMembers, siteClaimValues, validClaimValue, validServiceAccountSubject } from './permissions'
import type { AccountRuleList, ClaimField, ClaimOptions, FieldConditions, PermissionAction, PermissionChange, PermissionPolicy } from './permissions'
import type { BrowserAccount } from './useBrowserAccount'
import './permissions.css'

type Copy = Record<string, string>

function label(copy: Copy, kind: 'action' | 'role', id: string) {
  return copy[kind + '.' + id] ?? id
}

function roleNames(copy: Copy, roles: string[], locale: Locale) {
  return roles.length ? new Intl.ListFormat(locale, { type: 'disjunction' }).format(roles.map(role => label(copy, 'role', role))) : copy.none
}

function ConditionSummary({ fields, copy, locale }: { fields: FieldConditions; copy: Copy; locale: Locale }) {
  const active = claimFields.filter(field => fields[field] !== undefined)
  if (active.length === 0) return <>{copy.noCondition}</>
  const alternatives = new Intl.ListFormat(locale, { type: 'disjunction' })
  return <ul className="condition-summary">{active.map(field => <li key={field}>
    {copy['claim.' + field]} · {fields[field]!.length === 0 ? copy.chooseValue :
      alternatives.formatToParts(fields[field]!).map((part, index) => part.type === 'element'
        ? <code key={index}><bdi>{part.value}</bdi></code> : part.value)}
  </li>)}</ul>
}

function BranchSummary({ branches, copy, locale }: { branches: FieldConditions[]; copy: Copy; locale: Locale }) {
  if (branches.length === 0) return <>{copy.noCondition}</>
  return <div className="branch-summary">{branches.map((fields, i) => <div key={i}>
    {i > 0 && <strong>{copy.or}</strong>}
    <ConditionSummary fields={fields} copy={copy} locale={locale} />
  </div>)}</div>
}

function AccountListSummary({ subjects, empty }: { subjects: string[]; empty: string }) {
  if (subjects.length === 0) return <>{empty}</>
  return <ul className="condition-summary">{subjects.map(subject => <li key={subject}>
    <code><bdi>{subject}</bdi></code>
  </li>)}</ul>
}

const listLabels: Record<AccountRuleList, { title: string; id: string; help: string; add: string; summary: string; empty: string }> = {
  serviceAccountSubjects: { title: 'serviceAccounts', id: 'serviceAccountId', help: 'serviceAccountHelp', add: 'addServiceAccount', summary: 'serviceAccountPreview', empty: 'noServiceAccounts' },
  verifiedServiceAccountSubjects: { title: 'verifiedAccounts', id: 'serviceAccountId', help: 'verifiedAccountHelp', add: 'registerAccount', summary: 'verifiedAccounts', empty: 'none' },
}

function AccountListEditor({ list, ids, draft, copy, disabled, scope, setIds, setDraft }: {
  list: AccountRuleList; ids: string[]; draft: string; copy: Copy; disabled: boolean; scope?: string
  setIds: (ids: string[]) => void; setDraft: (value: string) => void
}) {
  const input = useRef<HTMLInputElement>(null)
  const labels = listLabels[list]
  const duplicate = ids.includes(draft)
  const canAdd = validServiceAccountSubject(draft) && !duplicate
  const helpId = list + '-help'
  function add() {
    if (!canAdd) return
    setIds([...ids, draft])
    setDraft('')
    input.current?.focus()
  }
  return <fieldset className="service-account-condition" disabled={disabled}>
    <legend>{copy[labels.title]}</legend>
    {scope && <p>{copy.serviceAccountScope} <code><bdi>{scope}</bdi></code></p>}
    <div className="condition-values">
      {ids.length > 0 && <ul>{ids.map(id => <li key={id}>
        <code><bdi>{id}</bdi></code>
        <button type="button" className="secondary-button" aria-label={copy.removeValue.replace('{value}', id)}
          onClick={() => { setIds(ids.filter(value => value !== id)); input.current?.focus() }}>{copy.remove}</button>
      </li>)}</ul>}
      <label>{copy[labels.id]}
        <input ref={input} type="text" value={draft} spellCheck={false} autoCapitalize="none"
          autoComplete="off" dir="ltr" aria-describedby={helpId} aria-invalid={!!draft && !canAdd}
          onChange={event => setDraft(event.currentTarget.value)}
          onKeyDown={event => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault()
              add()
            }
          }} />
      </label>
      <small id={helpId}>{copy[labels.help]}</small>
      {draft && <small role="status">{duplicate ? copy.duplicateValue : canAdd ? copy.pendingValue : copy.invalidServiceAccount}</small>}
      <button type="button" className="secondary-button" onClick={add} disabled={!canAdd}>{copy[labels.add]}</button>
    </div>
  </fieldset>
}

function AccountSummaries({ action, lists, copy }: {
  action: PermissionAction; lists: Partial<Record<AccountRuleList, string[]>>; copy: Copy
}) {
  return accountRuleLists.map(list => {
    const ids = lists[list]
    if (action[list] === undefined || ids === undefined) return null
    const labels = listLabels[list]
    return <Fragment key={list}><dt>{copy[labels.summary]}</dt><dd><AccountListSummary subjects={ids} empty={copy[labels.empty]} /></dd></Fragment>
  })
}

type BranchDraft = { id: number; fields: FieldConditions; pending: Partial<Record<ClaimField, string>> }

function sameFields(fields: FieldConditions, stored: FieldConditions) {
  return claimFields.every(field => {
    const a = fields[field]
    const b = stored[field]
    return a === b || (!!a && !!b && a.length === b.length && a.every(value => b.includes(value)))
  })
}

type RoleChoice = { custom: boolean; selected: string[] }

function RoleEditor({ channel, choice, change, roles, defaults, copy, locale, disabled }: {
  channel: 'webRoles' | 'agentRoles'; choice: RoleChoice; change: (choice: RoleChoice) => void
  roles: string[]; defaults: string[]; copy: Copy; locale: Locale; disabled: boolean
}) {
  return <fieldset disabled={disabled}>
    <legend>{copy[channel]}</legend>
    <label><input type="radio" name={channel} checked={!choice.custom}
      onChange={() => change({ ...choice, custom: false })} />
      {copy.useDefault.replace('{roles}', roleNames(copy, defaults, locale))}</label>
    <label><input type="radio" name={channel} checked={choice.custom}
      onChange={() => change({ ...choice, custom: true })} />{copy.useCustom}</label>
    {choice.custom && <div className="permission-choices">{roles.map(role => <label key={role}>
      <input type="checkbox" checked={choice.selected.includes(role)} onChange={event => change({
        custom: true, selected: event.currentTarget.checked
          ? [...choice.selected, role] : choice.selected.filter(item => item !== role),
      })} />{label(copy, 'role', role)}</label>)}</div>}
  </fieldset>
}

function RuleEditor({ action, policy, copy, locale, saving, save, cancel }: {
  action: PermissionAction; policy: PermissionPolicy; copy: Copy; locale: Locale
  saving: boolean; save: (change: PermissionChange) => void; cancel: () => void
}) {
  const [web, setWeb] = useState({ custom: action.overridden, selected: action.roles })
  const [agent, setAgent] = useState({ custom: action.agentRolesOverridden, selected: action.agentRoles })
  const [lists, setLists] = useState<Record<AccountRuleList, string[]>>({
    serviceAccountSubjects: action.serviceAccountSubjects,
    verifiedServiceAccountSubjects: action.verifiedServiceAccountSubjects ?? [],
  })
  const [drafts, setDrafts] = useState({ serviceAccountSubjects: '', verifiedServiceAccountSubjects: '' })
  const original = conditionBranches(action.proxyCondition)
  const [branches, setBranches] = useState<BranchDraft[]>(() => original.map((fields, id) => ({ fields, id, pending: {} })))
  const nextId = useRef(original.length)
  const nextFocus = useRef<string | null>(null)
  const [options, setOptions] = useState<ClaimOptions | null>(null)
  const [optionsError, setOptionsError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const needsOptions = branches.some(branch => Object.keys(branch.fields).length > 0)
  useEffect(() => {
    if (!needsOptions) return
    const controller = new AbortController()
    setOptions(null)
    setOptionsError('')
    requestClaimOptions(policy.subject, policy.organizationId, controller.signal).then(result => {
      if (!controller.signal.aborted) setOptions(result)
    }).catch(failure => {
      if (controller.signal.aborted) return
      const code = failure instanceof Error ? failure.message : ''
      setOptionsError(['signInRequired', 'denied', 'accountChanged', 'unconfigured'].includes(code) ? code : 'optionsUnavailable')
    })
    return () => controller.abort()
  }, [needsOptions, policy.subject, policy.organizationId, attempt])

  // Restore keyboard focus after adding or removing a condition group.
  useEffect(() => {
    if (!nextFocus.current) return
    document.getElementById(nextFocus.current)?.focus()
    nextFocus.current = null
  }, [branches])

  function updateBranch(id: number, edit: (branch: BranchDraft) => BranchDraft) {
    setBranches(previous => previous.map(branch => branch.id === id ? edit(branch) : branch))
  }

  const conditionChanged = branches.length !== original.length ||
    branches.some((branch, i) => !sameFields(branch.fields, original[i]))
  const pendingValue = branches.some(branch => Object.values(branch.pending).some(Boolean))
  const validConditions = !pendingValue && branches.every(branch => {
    const values = Object.values(branch.fields)
    return values.length > 0 && values.every(selected => selected.length > 0)
  })
  const valid = validConditions && !Object.values(drafts).some(Boolean)
  const listChanges: Partial<Record<AccountRuleList, string[]>> = {}
  for (const list of accountRuleLists) {
    const saved = action[list]
    if (saved && !sameMembers(saved, lists[list])) listChanges[list] = lists[list]
  }
  const webRoles = web.custom ? web.selected : action.defaultRoles
  const agentRoles = agent.custom ? agent.selected : action.defaultAgentRoles
  const webChanged = web.custom !== action.overridden || !sameMembers(webRoles, action.roles)
  const agentChanged = agent.custom !== action.agentRolesOverridden || !sameMembers(agentRoles, action.agentRoles)
  const changed = conditionChanged || Object.keys(listChanges).length > 0 || webChanged || agentChanged

  const canSave = savePermission(valid, changed, saving)

  return <form className="permission-editor" onSubmit={event => {
    event.preventDefault()
    if (!canSave) return
    const groups = branches.map(branch => branch.fields)
    save({ organizationId: policy.organizationId, revision: policy.revision, action: action.id,
      ...(webChanged && { roles: web.custom ? web.selected : null }),
      ...(agentChanged && { agentRoles: agent.custom ? agent.selected : null }),
      ...(conditionChanged && { proxyCondition: groups.length > 1 ? { anyOf: groups } : groups[0] ?? null }),
      ...listChanges })
  }}>
    <RoleEditor channel="webRoles" choice={web} change={setWeb} roles={policy.roles} defaults={action.defaultRoles}
      copy={copy} locale={locale} disabled={saving} />
    <RoleEditor channel="agentRoles" choice={agent} change={setAgent} roles={policy.roles} defaults={action.defaultAgentRoles}
      copy={copy} locale={locale} disabled={saving} />
    {accountRuleLists.map(list => action[list] !== undefined && <AccountListEditor key={list}
      list={list} ids={lists[list]} draft={drafts[list]} copy={copy} disabled={saving}
      scope={list === 'serviceAccountSubjects' ? action.serviceAccountScope : undefined}
      setIds={ids => setLists(previous => ({ ...previous, [list]: ids }))}
      setDraft={value => setDrafts(previous => ({ ...previous, [list]: value }))} />)}
    {action.supportsProxyCondition && <fieldset className="proxy-condition" disabled={saving}>
      <legend>{copy.proxyCondition}</legend>
      <p>{copy.proxyHelp}</p>
      {branches.map((branch, index) => <div className="condition-branch" key={branch.id}>
        {index > 0 && <p className="condition-or">{copy.or}</p>}
        <fieldset>
          <legend>{copy.branchTitle.replace('{number}', String(index + 1))}</legend>
          {claimFields.map(field => {
            const values = branch.fields[field]
            const available = options?.[field] ?? []
            const configured = siteClaimValues(policy.actions, field, available)
            const draft = branch.pending[field] ?? ''
            const duplicate = values?.includes(draft) ?? false
            const canAdd = validClaimValue(draft) && !duplicate

            function setPending(value: string) {
              updateBranch(branch.id, current => ({ ...current, pending: { ...current.pending, [field]: value } }))
            }
            function setValues(values: string[] | undefined, clearPending = values === undefined) {
              updateBranch(branch.id, current => {
                const fields = { ...current.fields }
                if (values === undefined) delete fields[field]
                else fields[field] = values
                return { ...current, fields, pending: clearPending ? { ...current.pending, [field]: '' } : current.pending }
              })
            }
            function addIdentifier() {
              if (!values || !canAdd) return
              setValues([...values, draft], true)
            }
            return <div key={field} className="condition-field">
              <label className="condition-toggle"><input type="checkbox" id={field === claimFields[0] ? 'permission-branch-' + branch.id : undefined} checked={values !== undefined}
                onChange={event => setValues(event.target.checked ? [] : undefined)} />
                {copy['claim.' + field]}</label>
              {values !== undefined && <div className="condition-values">
                {values.length > 0 && <ul>{values.map(value => <li key={value}><code><bdi>{value}</bdi></code>
                  {!available.includes(value) && !configured.includes(value) && <small>{copy.providedSource}</small>}
                  <button type="button" className="secondary-button"
                    aria-label={copy.removeValue.replace('{value}', () => value)}
                    onClick={() => setValues(values.filter(item => item !== value))}>{copy.remove}</button>
                </li>)}</ul>}
                <label>{copy.addValue.replace('{field}', copy['claim.' + field])}
                  <select value="" onChange={event => setValues([...values, event.target.value])}>
                    <option value="" disabled>{copy.chooseValue}</option>
                    {available.length > 0 && <optgroup label={copy.nyxidValues}>
                      {available.map(value => <option key={value} value={value} disabled={values.includes(value)}>{value}</option>)}
                    </optgroup>}
                    {configured.length > 0 && <optgroup label={copy.siteValues}>
                      {configured.map(value => <option key={value} value={value} disabled={values.includes(value)}>{value}</option>)}
                    </optgroup>}
                  </select>
                </label>
                {options && available.length === 0 && <small>{copy.noValues}</small>}
                <label>{copy.provideValue.replace('{field}', copy['claim.' + field])}
                  <textarea rows={1} value={draft} spellCheck={false} autoCapitalize="none"
                    aria-describedby={'provided-help-' + branch.id + '-' + field} aria-invalid={!!draft && !validClaimValue(draft)}
                    onChange={event => {
                      const value = event.currentTarget.value
                      setPending(value)
                    }}
                    onKeyDown={event => {
                      if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
                        event.preventDefault()
                        addIdentifier()
                      }
                    }} />
                </label>
                <small id={'provided-help-' + branch.id + '-' + field}>{copy.providedHelp}</small>
                {draft && <small role="status">{!validClaimValue(draft) ? copy.invalidValue :
                  duplicate ? copy.duplicateValue : copy.pendingValue}</small>}
                <button className="secondary-button" type="button" disabled={!canAdd}
                  onClick={addIdentifier}>{copy.useValue}</button>
                {values.length === 0 && !draft && <small>{copy.emptyCondition}</small>}
              </div>}
            </div>
          })}
          <button type="button" className="secondary-button" aria-label={copy.removeBranchNumber.replace('{number}', String(index + 1))}
            onClick={() => {
              const neighbor = branches[index + 1] ?? branches[index - 1]
              nextFocus.current = neighbor ? 'permission-branch-' + neighbor.id : 'permission-add-branch'
              setBranches(current => current.filter(item => item.id !== branch.id))
            }}>{copy.removeBranch}</button>
        </fieldset>
      </div>)}
      <button type="button" className="secondary-button add-branch" id="permission-add-branch" disabled={!validConditions}
        onClick={() => {
          const id = nextId.current++
          nextFocus.current = 'permission-branch-' + id
          setBranches(current => [...current, { id, fields: {}, pending: {} }])
        }}>{branches.length ? copy.addAlternative : copy.addBranch}</button>
      {needsOptions && <>
        <small>{copy.optionsScope}</small>
        {optionsError ? <div><p role="alert">{copy[optionsError]}</p>
          <button className="secondary-button" type="button" onClick={() => setAttempt(v => v + 1)}>{copy.retryOptions}</button>
        </div> : !options && <p role="status">{copy.loadingOptions}</p>}
      </>}
    </fieldset>}
    <dl className="permission-preview" aria-live="polite">
      <dt>{copy.webPreview}</dt><dd>{webRoles.length
        ? copy.rolePreview.replace('{roles}', roleNames(copy, webRoles, locale)) : copy.denyAll}</dd>
      <dt>{copy.agentPreview}</dt><dd>{agentRoles.length
        ? copy.agentRolePreview.replace('{roles}', roleNames(copy, agentRoles, locale)) : copy.denyAll}</dd>
      <AccountSummaries action={action} lists={lists} copy={copy} />
      {action.supportsProxyCondition && <>
        <dt>{copy.proxyCondition}</dt><dd>{pendingValue ? copy.pendingValue : !validConditions ? copy.incompleteBranch :
          <BranchSummary branches={branches.map(branch => branch.fields)} copy={copy} locale={locale} />}</dd>
      </>}
    </dl>
    <div className="permission-controls">
      <button className="primary-button" disabled={!canSave}>{saving ? copy.saving : copy.save}</button>
      <button type="button" className="secondary-button" disabled={saving} onClick={cancel}>{copy.cancel}</button>
    </div>
  </form>
}

function PaperThresholdEditor({ subject, copy }: { subject: string; copy: Copy }) {
  const [stored, setStored] = useState<number | null>(null)
  const [draft, setDraft] = useState('')
  const [feedback, setFeedback] = useState<'busy' | 'saved' | 'error' | ''>('')
  const current = useRef<AbortController | null>(null)
  const synchronize = useCallback(async (value?: number) => {
    current.current?.abort()
    const request = new AbortController()
    current.current = request
    setFeedback('busy')
    try {
      const confirmed = await paperReviewThreshold(subject, request.signal, value)
      if (request.signal.aborted) return
      setStored(confirmed)
      setDraft(String(confirmed))
      setFeedback(value === undefined ? '' : 'saved')
    } catch {
      if (!request.signal.aborted) { setStored(null); setFeedback('error') }
    }
  }, [subject])
  useEffect(() => {
    void synchronize()
    return () => current.current?.abort()
  }, [synchronize])
  return <section className="permission-panel review-settings" aria-labelledby="paper-setting"><h2 id="paper-setting">{copy.paperReview}</h2>
    <p>{copy.thresholdScope}</p>
    {feedback === 'error' ? <><p role="alert">{copy.thresholdUnavailable}</p>
      <button className="secondary-button" type="button" onClick={() => void synchronize()}>{copy.thresholdReload}</button></> : stored === null ? <p role="status">{copy.loadingThreshold}</p> :
      <form onSubmit={e => { e.preventDefault(); void synchronize(Number(draft)) }}>
        <label>{copy.thresholdLabel} <input type="number" required min={1} step={1} value={draft}
          disabled={feedback === 'busy'} onChange={e => { setDraft(e.target.value); setFeedback('') }} /></label>{' '}
        <button className="secondary-button" type="submit" disabled={feedback === 'busy' || !Number.isSafeInteger(Number(draft)) || Number(draft) < 1 || Number(draft) === stored}>{copy.thresholdSave}</button>
        {feedback === 'saved' && <p role="status">{copy.thresholdSaved.replace('{count}', String(stored))}</p>}
      </form>}
  </section>
}

function PolicyEditor({ subject, locale, refreshAccount }: { subject: string; locale: Locale; refreshAccount: () => Promise<void> }) {
  const copy = messages(locale, 'permissions')
  const [policy, setPolicy] = useState<PermissionPolicy | null>(null)
  const [editing, setEditing] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [saved, setSaved] = useState('')
  const current = useRef<AbortController | null>(null)
  const synchronize = useCallback(async (change?: PermissionChange) => {
    current.current?.abort()
    const request = new AbortController()
    current.current = request
    setError('')
    setSaved('')
    setSaving(Boolean(change))
    if (!change) { setPolicy(null); setEditing(null) }
    try {
      const confirmed = await requestPermissions(subject, request.signal, change)
      if (request.signal.aborted) return
      setPolicy(confirmed)
      setEditing(null)
      if (change) setSaved(change.action)
    } catch (failure) {
      if (request.signal.aborted) return
      const code = failure instanceof Error ? failure.message : ''
      setError(['accountChanged', 'denied', 'signInRequired', 'conflict', 'unconfigured'].includes(code) ? code : change ? 'saveFailed' : 'unavailable')
      setPolicy(null)
      setEditing(null)
    } finally {
      if (!request.signal.aborted) setSaving(false)
    }
  }, [subject])
  useEffect(() => {
    void synchronize()
    return () => current.current?.abort()
  }, [synchronize])

  if (error) return <section className="permission-state">
    <p role="alert">{copy[error]}</p>
    <button type="button" className="secondary-button" onClick={() => error === 'accountChanged' ? void refreshAccount() : void synchronize()}>
      <RefreshCw size={15} aria-hidden="true" />{error === 'accountChanged' ? copy.checkAccount : copy.reload}
    </button>
  </section>
  if (!policy) return <p className="permission-state" role="status">{copy.loading}</p>
  return <>
    <dl className="permission-identity">
      <div><dt>{copy.organization}</dt><dd><code>{policy.organizationId}</code></dd></div>
      <div><dt>{copy.currentRole}</dt><dd>{label(copy, 'role', policy.currentRole)}</dd></div>
    </dl>
    {policy.currentRole === 'admin' && <a className="secondary-button" href="/api/v1/admin/backups/catalog" download>{copy.downloadCatalog}</a>}
    {policy.currentRole === 'admin' && <PaperThresholdEditor key={subject} subject={subject} copy={copy} />}
    <section aria-labelledby="action-heading" className="permission-panel">
      <header><h2 id="action-heading">{copy.actions}</h2>
        <button type="button" className="secondary-button" disabled={saving} onClick={() => void synchronize()}>
          <RefreshCw size={15} aria-hidden="true" />{copy.reload}</button></header>
      {policy.actions.map(action => <article key={action.id} className="permission-action">
        <div className="permission-row"><div><h3>{label(copy, 'action', action.id)}</h3>
          {copy['action.' + action.id] && <code>{action.id}</code>}</div>
          {editing !== action.id && <button type="button" className="secondary-button" disabled={saving || editing !== null}
            aria-label={copy.editFor.replace('{action}', label(copy, 'action', action.id))}
            onClick={() => { setEditing(action.id); setSaved('') }}>{copy.edit}</button>}</div>
        <dl className="permission-mapping">
          <dt>{copy.webRoles}</dt><dd>{roleNames(copy, action.roles, locale)} · {action.overridden ? copy.database : copy.code}</dd>
          <dt>{copy.agentRoles}</dt><dd>{roleNames(copy, action.agentRoles, locale)} · {action.agentRolesOverridden ? copy.database : copy.code}</dd>
          <AccountSummaries action={action} lists={action} copy={copy} />
          {action.supportsProxyCondition && <>
            <dt>{copy.proxyCondition}</dt><dd><BranchSummary branches={conditionBranches(action.proxyCondition)}
              copy={copy} locale={locale} /></dd>
          </>}
        </dl>
        {editing === action.id && <RuleEditor action={action} policy={policy} copy={copy} locale={locale}
          saving={saving} save={change => void synchronize(change)} cancel={() => setEditing(null)} />}
      </article>)}
      {saved && <p className="permission-saved" role="status">{copy.saved.replace('{action}', label(copy, 'action', saved))}</p>}
    </section>
  </>
}

export function PermissionsPage({ locale, account }: { locale: Locale; account: BrowserAccount }) {
  const copy = messages(locale, 'permissions')
  const session = messages(locale, 'account')
  const subject = account.session?.user?.subject
  const view = permissionView(Boolean(account.error), Boolean(account.session), account.leaving, Boolean(subject))
  return <main className="shell permissions">
    <a className="back-link" href={pageHref(locale, 'account')}><ArrowLeft size={15} aria-hidden="true" />{session.title}</a>
    <header className="permissions-heading">
      <h1 id="permissions-heading" tabIndex={-1}>{copy.title}</h1>
      {account.canManagePermissions && <a className="back-link" href={pageHref(locale, 'admin/papers')}>{messages(locale, 'adminPapers').title}</a>}
      <a className="back-link" href={pageHref(locale, 'permission-guide')}><BookOpen size={16} aria-hidden="true" />{messages(locale, 'permissionGuide').title}</a>
    </header>
    {view === 'error' ? <div className="permission-state"><p role="alert">{session[account.error!]}</p>
      <button type="button" className="secondary-button" onClick={account.refresh}>{session.check}</button></div>
      : view === 'waiting' ? <p role="status">{account.leaving ? session.signingOut : session.checking}</p>
      : view === 'editor' ? <PolicyEditor key={subject} locale={locale} subject={subject!} refreshAccount={account.refresh} />
      : <p className="permission-state">{copy.signInRequired} <a href={pageHref(locale, 'account')}>{session.title}</a></p>}
  </main>
}
