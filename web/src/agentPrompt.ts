import type { Locale } from './locale.ts'

export const agentPromptModes = ['research', 'auto', 'formalize', 'open'] as const
export type AgentPromptMode = (typeof agentPromptModes)[number]
const agentSkillsRepository = 'https://github.com/the-omega-institute/lean4human-agent-skills'
const accountSkillSource = 'https://github.com/the-omega-institute/lean4human/blob/dev/.agents/skills/chrono-app-participate/SKILL.md'
export const canonicalSiteOrigin = 'https://lean4human.org'

function siteOrigin(value: string): string {
  if (value.trim() !== value || !/^https?:\/\/[^\s/?#@\\]+\/*$/i.test(value)) return canonicalSiteOrigin
  try {
    return new URL(value).origin
  } catch {
    return canonicalSiteOrigin
  }
}

export function canonicalSiteUrl(path: string, origin = canonicalSiteOrigin): string {
  return new URL(siteOrigin(origin) + '/' + path.replace(/^\/+/, '')).href
}

export type ResearchTask = {
  skill: 'lean4human-auto' | 'lean4human-prove' | 'lean4human-paper-submit' | 'lean4human-paper-review'
  goal: AgentPromptMode | 'target' | 'update' | 'submit' | 'revise' | 'comment' | 'review'
  argument?: string
  details?: string
}

export type SkillTask = ResearchTask | { skill: 'chrono-app-participate'; goal: string }

export function buildGoalPrompt(task: SkillTask, copy: Record<string, string>) {
  const account = task.skill === 'chrono-app-participate'
  const source = account ? accountSkillSource : agentSkillsRepository
  const skill = !account && task.argument ? task.skill + ' (' + task.argument + ')' : task.skill
  const goal = account ? task.goal : copy['agentGoal_' + task.goal]
  const header = copy.agentGoal.replace('{skill}', () => skill).replace('{goal}', () => goal)
  const updates = account ? copy.agentAccountUpdates : copy.agentUpdates
  const text = ['/goal ' + header, !account && task.details, updates, source].filter(Boolean).join('\n')
  return { text, source }
}

export function buildAgentParticipationPrompt(mode: AgentPromptMode): ResearchTask {
  return mode === 'research' ? { skill: 'lean4human-auto', goal: mode }
    : { skill: 'lean4human-prove', goal: mode, argument: 'mode=' + mode }
}

export function paperSubmitPrompt(previousRound?: string): ResearchTask {
  return previousRound
    ? { skill: 'lean4human-paper-submit', goal: 'revise', argument: 'supersedes=' + previousRound }
    : { skill: 'lean4human-paper-submit', goal: 'submit' }
}

export const paperReviewPrompt: ResearchTask = { skill: 'lean4human-paper-review', goal: 'review' }

export function paperCommentPrompt(locale: Locale, roundId: string, locator?: string): ResearchTask {
  const label = locale === 'zh' ? '原文定位' : 'Source locator'
  return {
    skill: 'lean4human-paper-submit', goal: 'comment', argument: 'comment=' + roundId,
    details: locator ? label + ' · ' + JSON.stringify(locator) : undefined,
  }
}
