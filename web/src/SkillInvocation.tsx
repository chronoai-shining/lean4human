import { useRef, useState } from 'react'
import { Check, Copy } from 'lucide-react'
import { buildGoalPrompt, type SkillTask } from './agentPrompt'
import type { Locale } from './locale'
import { messages } from './messages'
import './agentQuickstart.css'

export function SkillInvocation({ locale, prompt: task, label, skillLabel }: {
  locale: Locale; prompt: SkillTask; label: string; skillLabel?: string
}) {
  const copy = messages(locale, 'home')
  const { text: prompt, source, cmaHref } = buildGoalPrompt(task, copy)
  const field = useRef<HTMLElement>(null)
  const [feedback, setFeedback] = useState<{ prompt: string; result: 'copied' | 'selected' }>()
  const result = feedback?.prompt === prompt ? feedback.result : undefined

  async function copyPrompt() {
    const element = field.current
    try {
      await navigator.clipboard.writeText(prompt)
      setFeedback({ prompt, result: 'copied' })
    } catch {
      if (!element || element.textContent !== prompt) return
      element.focus()
      const range = document.createRange()
      range.selectNodeContents(element)
      const selection = window.getSelection()
      selection?.removeAllRanges()
      selection?.addRange(range)
      setFeedback({ prompt, result: 'selected' })
    }
  }

  return <div className="skill-invocation">
    <pre aria-label={label}><code ref={field} tabIndex={0}>{prompt}</code></pre>
    <div className="skill-invocation-actions">
      <button type="button" className="primary-button" aria-label={copy.agentCopy + ' · ' + label} onClick={() => void copyPrompt()}>
        {result === 'copied' ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}{copy.agentCopy}
      </button>
      {cmaHref && <a className="secondary-button" href={cmaHref} rel="noreferrer">
        <img src="/cma-pixel.svg" width="20" height="20" alt="" />
        {copy.agentCma}
      </a>}
      <a href={source}>{skillLabel ?? copy.agentInstall}</a>
      <span role="status">{result === 'copied' ? copy.agentCopied : result === 'selected' ? copy.agentSelected : ''}</span>
    </div>
  </div>
}
