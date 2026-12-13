type Kind = 'keyword' | 'type' | 'tactic' | 'hole' | 'literal' | 'operator' | 'comment'
type Part = { text: string; kind?: Kind }

const words = new Map<string, Kind>()
function register(kind: Kind, names: string) {
  for (const name of names.split(/\s+/)) words.set(name, kind)
}
register('keyword', 'import open scoped namespace section end variable universe noncomputable private protected ' +
  'def theorem lemma example abbrev instance axiom structure class inductive where deriving extends ' +
  'by fun let in if then else match with do return have show from calc suffices at only ' +
  '#check #print #eval #reduce')
register('type', 'Prop Type Sort True False Nat Int Rat Real Bool String Char List Set Finset Fin Option ℕ ℤ ℚ ℝ ℂ')
register('tactic', 'intro intros rintro apply exact refine constructor cases rcases induction obtain use ' +
  'rw rwa simp simp_all simpa dsimp unfold subst change congr ext funext rfl ac_rfl decide native_decide ' +
  'omega ring ring_nf linarith nlinarith norm_num positivity aesop trivial assumption contradiction ' +
  'by_cases by_contra specialize revert left right split exact? apply? simp?')
register('hole', 'sorry admit')
register('operator', 'λ')

const pattern = [
  /(?<comment>--[^\r\n]*|\/-)/,
  /(?<quoted>«[^»]*»?)/,
  /(?<raw>r#*")/,
  /(?<literal>"(?:\\[\s\S]|[^"\\])*(?:"|\\?$)|'(?:\\.|[^'\\\n])'|0x[\da-fA-F_]+|\d[\d_]*(?:\.\d+)?)/,
  /(?<word>#?[\p{ID_Start}_][\p{ID_Continue}\p{N}'!?]*)/u,
  /(?<operator>:=|=>|->|<-|[∀∃¬∧∨→←↔⇒⟹⊢∈∉⊆⊂∪∩∑∏≤≥≠∣×=<>+*/^%·-])/,
].map(part => part.source).join('|')

// Lean block comments nest. Consume them iteratively, including an unfinished tail.
function commentEnd(source: string, start: number) {
  const delimiter = /\/-|-\//g
  delimiter.lastIndex = start
  let depth = 1
  for (let match; (match = delimiter.exec(source));) {
    depth += match[0] === '/-' ? 1 : -1
    if (!depth) return delimiter.lastIndex
  }
  return source.length
}

export function leanSyntax(source: string): Part[] {
  // Match complete identifiers before looking up keywords. Keep unstyled gaps
  // as slices of the input, including all indentation and line endings.
  const token = new RegExp(pattern, 'gu')
  const parts: Part[] = []
  let cursor = 0
  for (let match; (match = token.exec(source));) {
    const [value] = match
    const groups = match.groups!
    let kind: Kind | undefined
    if (groups.comment) {
      if (value === '/-') token.lastIndex = commentEnd(source, token.lastIndex)
      kind = 'comment'
    } else if (groups.raw) {
      const close = '"' + value.slice(1, -1)
      const end = source.indexOf(close, token.lastIndex)
      token.lastIndex = end < 0 ? source.length : end + close.length
      kind = 'literal'
    } else if (groups.literal) {
      kind = 'literal'
    } else if (groups.operator) {
      kind = 'operator'
    } else if (groups.word) {
      kind = words.get(value)
    }
    if (!kind) continue
    if (cursor < match.index) parts.push({ text: source.slice(cursor, match.index) })
    parts.push({ text: source.slice(match.index, token.lastIndex), kind })
    cursor = token.lastIndex
  }
  if (cursor < source.length) parts.push({ text: source.slice(cursor) })
  return parts
}
