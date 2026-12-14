import { memo } from 'react'
import { leanSyntax } from './leanSyntax'

export const LeanCode = memo(function LeanCode({ source }: { source: string }) {
  return <code className="lean-code" translate="no">{leanSyntax(source).map(({ text, kind }, index) =>
    kind ? <span key={index} className={'lean-' + kind}>{text}</span> : text
  )}</code>
})
