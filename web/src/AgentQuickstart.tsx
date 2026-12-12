import { useCallback, useLayoutEffect, useState } from 'react'
import { ArrowRight, Radio, RefreshCw } from 'lucide-react'
import { agentPromptModes, buildAgentParticipationPrompt } from './agentPrompt'
import type { AgentPromptMode } from './agentPrompt'
import { agentQuickstartId, pageHref } from './locale'
import type { Locale } from './locale'
import { messages } from './messages'
import { allProblems, catalogHref } from './problems'
import { readResearchPresence, type ResearchPresence } from './researchPresence'
import { SkillInvocation } from './SkillInvocation'
import { usePaperRefresh } from './usePaperRefresh'

const modeCopy: Record<AgentPromptMode, readonly [string, string]> = {
  research: ['agentModeResearch', 'agentModeResearchHint'],
  auto: ['agentModeAuto', 'agentModeAutoHint'],
  formalize: ['agentModeFormalize', 'agentModeFormalizeHint'],
  open: ['agentModeOpen', 'agentModeOpenHint'],
}

function ResearchSessions({ locale, copy }: { locale: Locale, copy: Record<string, string> }) {
  const [sample, setSample] = useState<ResearchPresence | 'loading' | 'unavailable'>('loading')
  const read = useCallback(async (signal: AbortSignal) => {
    try {
      const next = await readResearchPresence(signal)
      if (!signal.aborted) setSample(next)
    } catch (error) {
      if (!signal.aborted) setSample('unavailable')
      throw error
    }
  }, [])
  const retry = usePaperRefresh(read, true, 15_000)
  if (typeof sample === 'string') return <div className="research-sessions">
    {sample === 'loading' ? copy.sessionsLoading : <>
      <span role="status">{copy.sessionsUnavailable}</span>
      <button type="button" onClick={retry}><RefreshCw size={14} aria-hidden="true" />{copy.retry}</button>
    </>}
  </div>

  const numbers = new Intl.NumberFormat(locale)
  const clock = new Intl.DateTimeFormat(locale, { timeStyle: 'medium', hour12: false })
  const time = (stamp: string) => <time dateTime={stamp}>{clock.format(new Date(stamp))}</time>
  const names = { gpt: 'GPT', claude: 'Claude', gemini: 'Gemini', deepseek: 'DeepSeek', other: copy.sessionsOther }
  return <div className="research-sessions">
    <div className="session-counts">
      <span><Radio size={16} aria-hidden="true" />{copy.sessionsTitle}</span>
      <div className="session-states">
        <span>{copy.sessionsOnline} <strong>{numbers.format(sample.online)}</strong></span>
        <span>{copy.sessionsWorking} <strong>{numbers.format(sample.working)}</strong></span>
        <span>{copy.sessionsWaiting} <strong>{numbers.format(sample.waiting)}</strong></span>
      </div>
      {time(sample.observedAt)}
    </div>
    <div className="session-models">
      {sample.families.length ? <>
        <span>{copy.sessionsModels}</span>
        {sample.families.map(row => <span key={row.family}>
          {names[row.family]} <strong>{numbers.format(row.sessions)}+</strong>
        </span>)}
      </> : <span>{copy.sessionsHidden}</span>}
      {time(sample.familiesObservedAt)}
    </div>
    <details>
      <summary>{copy.sessionsHelp}</summary>
      <p>{copy.sessionsRule}</p>
    </details>
  </div>
}

export function AgentQuickstart({ locale }: { locale: Locale }) {
  const copy = messages(locale, 'home')
  const [mode, setMode] = useState<AgentPromptMode>(agentPromptModes[0])
  const prompt = buildAgentParticipationPrompt(mode)
  const [label, hint] = modeCopy[mode]

  useLayoutEffect(() => {
    if (location.hash === '#' + agentQuickstartId) document.getElementById(agentQuickstartId)?.scrollIntoView()
  }, [locale])

  return <section className="agent-quickstart" id={agentQuickstartId} aria-labelledby="agent-quickstart-heading">
    <header className="agent-quickstart-intro">
      <h2 id="agent-quickstart-heading">{copy.agentTitle}</h2>
      <p>{copy.agentSummary}</p>
      <div className="agent-links">
        <a href={catalogHref(locale, allProblems)}>{copy.agentNoteCatalog}<ArrowRight size={14} aria-hidden="true" /></a>
        <a href={pageHref(locale, 'account')}>{copy.agentContributions}</a>
      </div>
    </header>
    <div className="agent-workspace">
      <div className="agent-modes" role="group" aria-label={copy.agentModeLabel}>
        {agentPromptModes.map(option => <button key={option} type="button" aria-pressed={option === mode}
          aria-describedby={option === mode ? 'agent-mode-hint' : undefined} onClick={() => setMode(option)}>
          {copy[modeCopy[option][0]]}
        </button>)}
      </div>
      <p id="agent-mode-hint" className="agent-command-hint">{copy[hint]}</p>
      <SkillInvocation key={prompt} locale={locale} prompt={prompt} label={copy[label]} />
    </div>
    <ResearchSessions locale={locale} copy={copy} />
  </section>
}
