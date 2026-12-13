import assert from 'node:assert/strict'
import test from 'node:test'
import { leanSyntax } from './leanSyntax.ts'

function colors(source: string) {
  const parts = leanSyntax(source)
  assert.equal(parts.map(part => part.text).join(''), source)
  return parts.filter(part => part.kind).map(part => [part.kind, part.text])
}

test('declarations, propositions and proof steps have distinct roles', () => {
  assert.deepEqual(colors('theorem test : ∀ n : ℕ, n + 0 = n := by\n  intro n\n  rfl'), [
    ['keyword', 'theorem'], ['operator', '∀'], ['type', 'ℕ'], ['operator', '+'],
    ['literal', '0'], ['operator', '='], ['operator', ':='], ['keyword', 'by'],
    ['tactic', 'intro'], ['tactic', 'rfl'],
  ])
  assert.deepEqual(colors('def Target : Prop := True → False\n  sorry'), [
    ['keyword', 'def'], ['type', 'Prop'], ['operator', ':='], ['type', 'True'],
    ['operator', '→'], ['type', 'False'], ['hole', 'sorry'],
  ])
})

test('comments nest and strings protect delimiters, markup and escaped quotes', () => {
  const block = '/-- <b> /- by -/\n sorry -/'
  const literal = '"\\"-- /- theorem </code>"'
  assert.deepEqual(colors(block + '\r\n\t' + literal + ' -- simp\r\nexact h'), [
    ['comment', block], ['literal', literal], ['comment', '-- simp'], ['tactic', 'exact'],
  ])
  assert.deepEqual(colors('r#"a " -- by"# \'∀\' 12.5'), [
    ['literal', 'r#"a " -- by"#'], ['literal', "'∀'"], ['literal', '12.5'],
  ])
})

test('only complete identifiers match, including primes, subscripts and quoted names', () => {
  assert.deepEqual(colors("«by theorem» αby def中文 simp₁ rw' h₂ x42 sorryAx my_def"), [])
  assert.deepEqual(colors('simp [Nat.mul_add]'), [['tactic', 'simp'], ['type', 'Nat']])
})

test('empty, incomplete and deeply nested input preserves every character', () => {
  assert.deepEqual(colors(''), [])
  for (const text of ['"unfinished by', '"by\\', 'r##"sorry"#']) {
    assert.deepEqual(colors(text), [['literal', text]])
  }
  const nested = '/-'.repeat(16384) + '-/'.repeat(16383) + 'by'
  assert.deepEqual(colors(nested), [['comment', nested]])
})
