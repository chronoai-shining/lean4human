import { tagAnnotation } from './browserPolicy.ts'
import type { ReactNode } from 'react'
import {
  BadgeCheck, BookOpen, Braces, CalendarClock, Check, CircleCheck, CircleHelp, CircleSlash, Clock3,
  FileCheck, GitBranch, History, LibraryBig, Lightbulb, Network, NotebookText, Puzzle,
  Quote, ScanLine, Trophy, type LucideIcon,
} from 'lucide-react'
import { messages } from './messages'
import { formatEventTime, type Locale } from './locale'
import {
  addTagFilter, allProblems, contributionHeading, literatureByline, removeTagFilter, sameTag, tagOptions,
  type Literature, type ProblemFilters, type ProblemTag, type ProofStatus, type TagCategory, type TagFilter,
} from './problems'

const categoryIcons = {
  status: ScanLine, background: BookOpen, contribution: BadgeCheck,
  subject: Network, source: NotebookText, form: Quote, collection: LibraryBig,
}
const valueIcons: Record<string, LucideIcon | undefined> = {
  'status.unproved': Clock3, 'status.proved': CircleCheck, 'status.disproved': CircleSlash,
  'background.written-proof': FileCheck, 'background.open-as-of': CalendarClock,
  'background.original-conjecture': Lightbulb, 'background.prior-solution': History,
  'background.unknown': CircleHelp,
  'contribution.formalized-proof': Braces, 'contribution.independent-proof': GitBranch,
  'contribution.open-resolution': Trophy, 'contribution.special-case': Puzzle,
}

export function CategoryIcon({ category }: { category: TagCategory }) {
  const Icon = categoryIcons[category]
  return <Icon className="catalog-symbol" size={15} aria-hidden="true" />
}

export function TagIcon({ category, tagKey }: { category: TagFilter['category']; tagKey: string }) {
  const Icon = valueIcons[category + '.' + tagKey]
  return Icon ? <Icon className="catalog-symbol" data-tone={tagKey} size={15} aria-hidden="true" /> : null
}

export function ProblemTime({ locale, label, value }: { locale: Locale; label: string; value?: string | null }) {
  const formatted = formatEventTime(locale, value)
  return formatted && value ? <span className="problem-time">{label} <time dateTime={value}>{formatted}</time></span> : null
}

export function OriginByline({ locale, literature, articleHref, locator }: {
  locale: Locale; literature?: Literature; articleHref?: string; locator?: string
}) {
  const copy = messages(locale, 'problems')
  const byline = literatureByline(literature, locale, copy)
  if (!byline) return articleHref ? null : <p className="origin-unrecorded">{copy.originUnknown}</p>
  const number = literature?.origin && literature.origin.referenceIndex + 1
  return <div className="problem-origin">
    <p>{byline}{number && <>{'\u00a0'}
      <a className="origin-reference" href={(articleHref ?? '') + '#reference-' + number}
        aria-label={copy.originReference.replace('{number}', String(number))}>[{number}]</a>
    </>}</p>
    {locator && <p className="origin-locator">{locator}</p>}
  </div>
}

export function ProblemContext({ locale, literature, status, citation }: {
  locale: Locale; literature?: Literature; status: ProofStatus; citation?: ReactNode
}) {
  const heading = contributionHeading(literature, status, messages(locale, 'problems'))
  if (!heading) return null
  return <span className="problem-context">
    <span className="problem-contribution">{heading}</span>
    <span className="problem-scope">{literature?.contribution?.explanation}{citation && <> {citation}</>}</span>
  </span>
}

export function ProblemTags({ locale, tags, literature, filters = allProblems }: {
  locale: Locale; tags: ProblemTag[]; literature?: Literature; filters?: ProblemFilters
}) {
  const copy = messages(locale, 'problems')
  return <ul className="catalog-tags catalog-row-tags" aria-label={copy.tags}>
    {tagOptions(tags, locale).map(({ tag, label }) => {
      const selected = filters.tags.some(filter => sameTag(tag, filter))
      const href = selected ? removeTagFilter(locale, filters, tag) : addTagFilter(locale, filters, tag)
      let text = label
      const annotation = tagAnnotation(tag.category === 'background',
        tag.key === 'open-as-of' && Boolean(literature?.openAsOf), tag.key === 'original-conjecture', literature?.roles.length === 1)
      if (annotation === 'date') text += ' · ' + literature?.openAsOf
      if (annotation === 'unknown') text += ' · ' + copy.laterStatusUnknown
      return <li key={tag.category + ':' + tag.key} title={copy[tag.category]}>
        {href ? <a aria-current={selected ? 'true' : undefined} href={href}>
          <TagIcon category={tag.category} tagKey={tag.key} />{text}{selected && <Check size={13} aria-hidden="true" />}
        </a> : <span><TagIcon category={tag.category} tagKey={tag.key} />{text}</span>}
      </li>
    })}
  </ul>
}
