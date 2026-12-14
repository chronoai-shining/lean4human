import { paperCommentPrompt, type ResearchTask } from './agentPrompt'
import { SkillInvocation } from './SkillInvocation'
import { useLayoutEffect } from 'react'
import { ChevronDown } from 'lucide-react'
import { MathText } from './MathText'
import { LeanCode } from './LeanCode'
import type { Locale } from './locale'
import { contributionTermsHref, dispositions, paperHref, type DispositionKind, type PaperRoute } from './paperRoutes'
import { externalSource, hasPublicProblem, roundProblemItems, type Paper, type PaperPoint, type PlanResult } from './papers'
import { problemHref } from './problems'
import './paperInventory.css'

type Copy = Record<string, string>

export function PaperSubmission({ label, prompt, locale, copy }: { label: string; prompt: ResearchTask; locale: Locale; copy: Copy }) {
  return <>
    <p>{copy.submissionConsent}{' '}<a href={contributionTermsHref(locale)}>{copy.contributionTerms}</a></p>
    <SkillInvocation locale={locale} label={label} prompt={prompt} />
  </>
}

export function ResultTarget({ kind, target, locale, points, disposition, copy }: {
  kind: DispositionKind; target: string; locale: Locale; points: PaperPoint[]
  disposition?: PaperPoint['disposition']; copy: Copy
}) {
  if (kind === 'local') return <a href={problemHref(locale, target)}>{target}</a>
  if (kind === 'external' && target.startsWith('https://')) {
    const source = externalSource(disposition, target)
    return <span>{copy['external-' + source.type]} · <a href={target} rel="noopener noreferrer" target="_blank" translate="no">
      {source.type === 'lean' ? <code>{source.declaration}</code> : target}
    </a></span>
  }
  const index = kind === 'derived' ? points.findIndex(point => point.locator === target) : -1
  return index >= 0 ? <a href={'#point-' + (index + 1)}>{points[index].locatorLabel ?? target}</a> : <span>{target}</span>
}

function ProblemPublication({ result, locale, copy }: { result: PlanResult; locale: Locale; copy: Copy }) {
  const stage = result.publicationStage
  const stageLabel = stage ? copy['stage-' + stage] ?? stage : result.kind === 'create' && copy.unknown
  return <>
    {result.problemId && (hasPublicProblem(result)
      ? <a href={problemHref(locale, result.problemId)}>{result.problemId}</a> : <code>{result.problemId}</code>)}
    {stageLabel && <> <span className="paper-publication-stage">{stageLabel}</span></>}
  </>
}

export function RoundProblems({ paper, results, locale, copy }: {
  paper: Paper; results: ReadonlyMap<string, PlanResult>; locale: Locale; copy: Copy
}) {
  const items = roundProblemItems(paper.points, results)
  if (!items.length) return null
  return <div className="paper-round-problems">
    <h3 id="round-problems-heading">{copy.roundProblems}</h3>
    <ul aria-labelledby="round-problems-heading" role="list">{items.map(({ number, result }) =>
      <li key={result.locator}>
        <div><a href={'#point-' + number}>{copy.itemNumber.replace('{n}', String(number))}</a>
          {' · '}{copy['result-' + result.kind]}</div>
        <ProblemPublication result={result} locale={locale} copy={copy} />
      </li>)}</ul>
  </div>
}

function Receipt({ copy, result, paper, locale, point }: { copy: Copy; result: PlanResult; paper: Paper; locale: Locale; point: PaperPoint }) {
  return <p className="paper-receipt"><strong>{copy.result} · {copy['result-' + result.kind]}</strong>{' '}
    {result.draftId && <><span>{copy.draftId} </span><code>{result.draftId}</code>{' '}</>}
    <ProblemPublication result={result} locale={locale} copy={copy} />
    {result.target && result.target !== result.problemId && <ResultTarget kind={result.kind} target={result.target} locale={locale}
      points={paper.points} disposition={point.disposition} copy={copy} />}
  </p>
}

function record(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : undefined
}

function publicationText(point: PaperPoint, locale: Locale) {
  const publication = point.disposition?.publication
  const translation = record(record(publication?.translations)?.[locale])
  function field(key: 'title' | 'statement') {
    const hidden = key === 'title' ? point.unavailableTitles : undefined
    return [hidden?.includes(locale) ? undefined : translation?.[key],
      hidden?.includes('default') ? undefined : publication?.[key]].find((value): value is string =>
      typeof value === 'string' && value.trim().length > 0)
  }
  return { title: field('title'), statement: field('statement') }
}

function ItemReading({ point, paper, locale, copy, statement, result }: {
  point: PaperPoint; paper: Paper; locale: Locale; copy: Copy; statement?: string; result?: PlanResult
}) {
  const d = point.disposition
  const distinctProposal = statement && statement !== point.statement
  return <div className="inventory-reading">
    <div>
      <h4>{distinctProposal ? copy.proposedStatement : copy.inventoryStatement}</h4>
      <MathText text={distinctProposal ? statement : point.statement} />
      {distinctProposal && <details><summary>{copy.inventoryStatement}</summary><MathText text={point.statement} /></details>}
    </div>
    <div><h4>{copy.sourcePassage}</h4><blockquote><MathText text={point.quote} bare /></blockquote>
      <details><summary>{copy.verbatimPassage}</summary><pre>{point.quote}</pre></details>
    </div>
    {d && <div className="inventory-decision">
      <h4>{copy.proposed} · {copy['kind-' + d.kind]}</h4>
      <MathText text={d.reason} />
      {d.target && <ResultTarget kind={d.kind} target={d.target} locale={locale} points={paper.points} disposition={d} copy={copy} />}
      <details><summary>{copy.searchEvidence}</summary><MathText text={d.searchEvidence} /></details>
      {d.kind === 'create' && !point.reviewMaterial && <p>{copy.unavailableMaterial}</p>}
      {d.kind === 'create' && d.publication && <details><summary>{copy.targetReview}</summary>
        {point.reviewMaterial && <>
          <details><summary>{copy.manuscript}</summary><code>{point.reviewMaterial.sourceDigest}</code><pre>{point.reviewMaterial.manuscript}</pre></details>
          <details><summary>{copy.leanFile}</summary><code>{point.reviewMaterial.targetDigest}</code>
            <pre tabIndex={0}><LeanCode source={point.reviewMaterial.lean} /></pre>
          </details>
        </>}
        <details><summary>{copy.publicationJson}</summary><pre>{JSON.stringify(d.publication, null, 2)}</pre></details>
        {d.proposal && <details><summary>{copy.proposalJson}</summary><pre>{JSON.stringify(d.proposal, null, 2)}</pre></details>}
      </details>}
    </div>}
    {paper.canComment && <details><summary>{copy.correctPoint}</summary>
      <PaperSubmission locale={locale} label={copy.correctPoint} copy={copy} prompt={paperCommentPrompt(locale, paper.id, point.locatorLabel ? undefined : point.locator)} />
    </details>}
    {result && <Receipt result={result} paper={paper} copy={copy} locale={locale} point={point} />}
  </div>
}

export function PaperInventory({ paper, results, locale, copy, route, hash }: {
  paper: Paper; results: ReadonlyMap<string, PlanResult>; locale: Locale; copy: Copy; route: PaperRoute; hash: string
}) {
  const fragment = /^#point-(heading-)?([1-9]\d*)$/.exec(hash)
  const pointNumber = Number(fragment?.[2])
  const selected = paper.points[pointNumber - 1]
  const counts = new Map<DispositionKind, number>()
  for (const { disposition } of paper.points) {
    if (disposition) counts.set(disposition.kind, (counts.get(disposition.kind) ?? 0) + 1)
  }
  const requestedFilter = route.disposition && counts.has(route.disposition) ? route.disposition : undefined
  // A source link can lead to a main item outside the current filter.
  const filter = selected && selected.disposition?.kind !== requestedFilter ? undefined : requestedFilter

  function filterHref(kind?: DispositionKind) {
    return paperHref(locale, { ...route, disposition: kind }) + '#paper-plan'
  }

  useLayoutEffect(() => {
    const destination = document.getElementById(hash.slice(1))
    if (hash === '#paper-plan' || selected) destination?.scrollIntoView({ block: 'start' })
    if (selected) document.getElementById('point-heading-' + pointNumber)?.focus({ preventScroll: true })
  }, [filter, pointNumber, Boolean(selected), hash])

  return <section className="paper-inventory" aria-labelledby="paper-plan">
    <h2 id="paper-plan" tabIndex={-1}>{copy.dispositionPlan}</h2>
    {counts.size > 0 && <nav className="inventory-filters" aria-label={copy.filterDispositions}>
      <a href={filterHref()} aria-current={!filter ? 'true' : undefined}>{copy.allItems} <span>{paper.points.length}</span></a>
      {dispositions.filter(kind => counts.has(kind)).map(kind =>
        <a key={kind} href={filterHref(kind)} aria-current={kind === filter ? 'true' : undefined}>
          {copy['kind-' + kind]} <span>{counts.get(kind)}</span>
        </a>)}
    </nav>}
    <ol className="inventory-items" role="list">{paper.points.map((point, index) => {
      const kind = point.disposition?.kind
      if (filter && filter !== kind) return null
      const number = index + 1
      const id = 'point-' + number
      const heading = 'point-heading-' + number
      const open = number === pointNumber && !fragment?.[1]
      const { title, statement } = publicationText(point, locale)
      return <li id={id} key={point.locator} data-open={open || undefined}>
        <div className="inventory-line">
          <a className="inventory-permalink" href={'#' + id} aria-label={copy.itemPermalink.replace('{n}', String(number))}>#{number}</a>
          <h3><button type="button" id={heading} aria-expanded={open} aria-controls={id + '-body'}
            onClick={() => { location.hash = open ? heading : id }}>
            <span className="inventory-item-name"><strong>{title ?? point.locatorLabel ?? point.locator}</strong>
              {title && <small>{point.locatorLabel ?? point.locator}</small>}
            </span>
            <span className="inventory-item-meta">{copy[point.form] ?? point.form}
              {kind && <span>{kind === 'external' ? copy['external-' + externalSource(point.disposition).type] : copy['kind-' + kind]}</span>}
            </span>
            <ChevronDown size={17} aria-hidden="true" />
          </button></h3>
        </div>
        <div id={id + '-body'} hidden={!open}>{open &&
          <ItemReading point={point} paper={paper} locale={locale} copy={copy} statement={statement} result={results.get(point.locator)} />}
        </div>
      </li>
    })}</ol>
  </section>
}
