import { useEffect, useRef } from 'react'
import { mathRenderSource } from './mathSource'
import './mathText.css'

export function MathText({ text, wrap = false, bare = false, confidential = false, inline = false }: {
  text: string; wrap?: boolean; bare?: boolean; confidential?: boolean; inline?: boolean
}) {
  const paragraph = useRef<HTMLParagraphElement>(null)
  useEffect(() => {
    const element = paragraph.current
    const source = mathRenderSource(text, bare)
    if (!element || source === null) return

    let active = true
    void Promise.all([
      import('katex/contrib/auto-render'),
      import('katex/dist/katex.min.css'),
    ]).then(([{ default: renderMath }]) => {
      if (!active) return
      // A parse error leaves the verbatim source on screen, including quotes without delimiters.
      const rendered = element.ownerDocument.createElement('span')
      rendered.textContent = source
      renderMath(rendered, {
        delimiters: [
          { left: '$$', right: '$$', display: true },
          { left: '\\[', right: '\\]', display: true },
          { left: '$', right: '$', display: false },
          { left: '\\(', right: '\\)', display: false },
        ],
        trust: false,
        // Keep the mathematical line breaks and let narrow screens wrap within each line.
        preProcess: wrap
          ? math => math.replaceAll('\\left(', '\\bigl(').replaceAll('\\right)', '\\bigr)')
            .replaceAll('\n', '\\newline\\quad ')
          : undefined,
        strict: wrap ? code => code === 'newLineInDisplayMode' ? 'ignore' : 'warn' : undefined,
        // KaTeX's default warning and parse-error handlers include user input.
        ...(confidential ? { strict: 'ignore' as const, errorCallback: () => {} } : {}),
      })
      if (rendered.querySelector('.katex')) element.replaceChildren(...Array.from(rendered.childNodes))
    }).catch(() => { /* The original text remains visible if rendering or asset loading fails. */ })
    return () => { active = false }
  }, [text, wrap, bare, confidential])

  // KaTeX updates this paragraph's descendants. Replace the node if its input changes.
  const className = wrap ? 'problem-math problem-math--wrap' : 'problem-math'
  if (inline) return <span key={text} className={className} ref={paragraph}>{text}</span>
  return <p key={String(wrap) + String(bare) + text} className={className} ref={paragraph}>{text}</p>
}
