import assert from 'node:assert/strict'
import test from 'node:test'
import en from './messages/en/home.json' with { type: 'json' }
import zh from './messages/zh/home.json' with { type: 'json' }
import {
  agentPromptModes, buildAgentParticipationPrompt, buildGoalPrompt, canonicalSiteUrl,
  paperCommentPrompt, paperReviewPrompt, paperSubmitPrompt,
} from './agentPrompt.ts'

test('each home goal names the skill, scopes the work and checks stable releases', () => {
  for (const copy of [en, zh]) {
    for (const mode of agentPromptModes) {
      const { text, source } = buildGoalPrompt(buildAgentParticipationPrompt(mode), copy)
      assert.equal(source, 'https://github.com/the-omega-institute/lean4human-agent-skills')
      assert.ok(text.includes(source))
      assert.match(text, copy === zh ? /^\/goal 使用 / : /^\/goal Use /)
      assert.doesNotMatch(text, /(?:^|\s)[$/]lean4human-|\{\w+\}/)
      assert.match(text, copy === zh ? /未安装.*安装.*启动.*执行.*稳定版.*继续/ : /install.*startup.*work.*stable.*keep/is)
      const goal = text.split('\n')[0]
      if (mode === 'research') {
        assert.match(goal, /lean4human-auto.*(下一项|next task)/)
      } else {
        assert.ok(goal.includes('lean4human-prove') && goal.includes('mode=' + mode))
        assert.match(goal, /验证.*PR|verify.*PR/i)
        assert.doesNotMatch(goal, /下一项|next task/)
      }
    }
  }
})

test('only the default autonomous research goal links to the public CMA entry', () => {
  const research = buildAgentParticipationPrompt('research')
  for (const copy of [en, zh]) {
    const { cmaHref } = buildGoalPrompt(research, copy)
    assert.ok(cmaHref)
    assert.match(cmaHref, /^https:\/\/cma\.nyxid\.ai\/api\/v1\/triggers\/public\/pub_[a-f0-9]{32}\/open\/plc_[a-f0-9]{32}$/)
    for (const mode of agentPromptModes.filter(mode => mode !== 'research')) {
      assert.equal(buildGoalPrompt(buildAgentParticipationPrompt(mode), copy).cmaHref, undefined)
    }
    assert.equal(buildGoalPrompt({ ...research, details: 'Custom task' }, copy).cmaHref, undefined)
    assert.equal(buildGoalPrompt({ ...research, argument: 'custom' }, copy).cmaHref, undefined)
    assert.equal(buildGoalPrompt(paperReviewPrompt, copy).cmaHref, undefined)
    assert.equal(buildGoalPrompt({ skill: 'chrono-app-participate', goal: 'research' }, copy).cmaHref, undefined)
  }
})

test('paper calls carry the selected round and optional source locator', () => {
  for (const [locale, copy, label] of [['en', en, 'Source locator'], ['zh', zh, '原文定位']] as const) {
    const render = (task: ReturnType<typeof paperSubmitPrompt>) => buildGoalPrompt(task, copy).text
    assert.match(render(paperSubmitPrompt()), /^\/goal .*lean4human-paper-submit.*(一篇|one paper)/)
    assert.match(render(paperSubmitPrompt('round-B92')), /lean4human-paper-submit.*supersedes=round-B92/)
    assert.match(render(paperReviewPrompt), /lean4human-paper-review.*(一轮|one round)/)
    const locator = 'Theorem 3(a), "Case 2"\n$&'
    const comment = render(paperCommentPrompt(locale, 'round-B92'))
    assert.match(comment, /lean4human-paper-submit.*comment=round-B92/)
    assert.ok(!comment.includes(label))
    assert.ok(render(paperCommentPrompt(locale, 'round-B92', locator)).includes(label + ' · ' + JSON.stringify(locator)))
  }
})

test('account setup uses only the host skill and preserves the selected service', () => {
  for (const copy of [en, zh]) {
    const goal = 'Connect https://service.example using service abc-123'
    const { text, source } = buildGoalPrompt({ skill: 'chrono-app-participate', goal }, copy)
    assert.match(text, /^\/goal .*chrono-app-participate/)
    assert.ok(text.includes(goal) && text.includes(source))
    assert.match(source, /\/lean4human\/blob\/dev\/.agents\/skills\/chrono-app-participate\/SKILL.md$/)
    assert.doesNotMatch(text, /lean4human-agent-skills|stable release|稳定版/)
  }
})

test('canonical site URL normalizes HTTP origins and strips trailing slashes', () => {
  assert.equal(canonicalSiteUrl('/en/problems'), 'https://lean4human.org/en/problems')
  assert.equal(canonicalSiteUrl('/en/problems', 'http://localhost:5173/'), 'http://localhost:5173/en/problems')
  assert.equal(canonicalSiteUrl('/en/problems', 'https://Example.org///'), 'https://example.org/en/problems')
})

test('canonical site URL falls back for malformed URLs and values that are not HTTP origins', () => {
  for (const origin of [
    '', '//example.org', 'https://', '/relative', 'ftp://example.org', 'javascript:alert(1)',
    'https://user:password@example.org', 'https://example.org/path', 'https://example.org/?',
    'https://example.org/#', 'https://example.org\\', 'https://ex\nample.org',
  ]) assert.equal(canonicalSiteUrl('/en/problems', origin), canonicalSiteUrl('/en/problems'), origin)
})
