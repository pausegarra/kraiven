import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'
import { codex, errorMessage } from './api'
import type { Skill } from './api'

const commands = [
  { name: 'skills', description: 'Browse available skills' },
  { name: 'new', description: 'Start a new chat' },
  { name: 'model', description: 'Choose a model and reasoning effort' },
  { name: 'plan', description: 'Toggle Plan mode' },
  { name: 'review', description: 'Review uncommitted changes or add review instructions' },
  { name: 'compact', description: 'Compact this chat’s context', existing: true },
  { name: 'fork', description: 'Start a new chat from this chat’s history', existing: true },
  { name: 'rename', description: 'Rename this chat', argument: 'name', existing: true },
] as const

export function slashCommand(text: string) {
  const match = /^\/([a-z]+)(?:\s+([\s\S]*))?$/i.exec(text.trim())
  const command = match && commands.find(entry => entry.name === match[1].toLowerCase())
  return command ? { name: command.name, argument: match[2]?.trim() ?? '' } : null
}

const skillWord = '[\\p{L}\\p{M}\\p{N}_-]'
const skillPrefix = `${skillWord}*(?::${skillWord}+)*`
const skillStart = new RegExp(`(?:^|\\s|\\()\\$(${skillPrefix}:?)$`, 'u')
const skillEnd = new RegExp(`^${skillPrefix}`, 'u')

export function mentionedSkills(text: string) {
  const matches = text.matchAll(new RegExp(`(?:^|\\s|\\()\\$(${skillWord}+(?::${skillWord}+)*)`, 'gu'))
  return [...new Set(Array.from(matches, match => match[1]))]
}

function triggerAt(text: string, start: number, end: number) {
  if (start !== end) return null
  const prefix = text.slice(0, start)
  const slash = /^\s*\/([a-z]*)$/i.exec(prefix)
  if (slash && /^[a-z]*$/i.test(text.slice(start))) {
    return { kind: 'command', query: slash[1], start: prefix.indexOf('/'), end: text.length } as const
  }
  const skill = skillStart.exec(prefix)
  if (!skill) return null
  const suffix = skillEnd.exec(text.slice(start))?.[0] ?? ''
  return { kind: 'skill', query: skill[1], start: start - skill[1].length - 1, end: start + suffix.length } as const
}

type Option = { key: string; label: string; description: string; detail?: string; select: (complete?: boolean) => void }

export function useComposerSuggestions({ input, scope, projectId, profileId, online, enabled, existing, selectSkill, selectCommand }: {
  input: string
  scope: string
  projectId: string | null
  profileId: string
  online: boolean
  enabled: boolean
  existing: boolean
  selectSkill: (skill: Skill, start: number, end: number) => void
  selectCommand: (text: string, complete: boolean) => void
}) {
  const id = useId()
  const list = useRef<HTMLUListElement>(null)
  const [caret, setCaret] = useState<{ scope: string; start: number; end: number } | null>(null)
  const [dismissed, setDismissed] = useState('')
  const [selection, setSelection] = useState({ menu: '', index: 0 })
  const [catalog, setCatalog] = useState<{ key: string; skills: Skill[]; error: string }>()
  const trigger = enabled && caret?.scope === scope ? triggerAt(input, caret.start, caret.end) : null
  const menu = trigger ? JSON.stringify([scope, input, caret?.start, trigger.kind]) : ''
  const visible = !!menu && dismissed !== menu
  const skillsOpen = visible && trigger?.kind === 'skill'
  const catalogKey = JSON.stringify([projectId, profileId])
  const loaded = catalog?.key === catalogKey

  useEffect(() => {
    if (!skillsOpen || !online) return
    let cancelled = false
    codex<Skill[]>({ type: 'skills', accountId: profileId, projectId }).then(
      skills => { if (!cancelled) setCatalog({ key: catalogKey, skills, error: '' }) },
      error => { if (!cancelled) setCatalog({ key: catalogKey, skills: [], error: errorMessage(error) }) },
    )
    return () => { cancelled = true }
  }, [skillsOpen, online, profileId, projectId, catalogKey])

  const query = trigger?.query.toLowerCase() ?? ''
  const options: Option[] = []
  if (visible && trigger?.kind === 'command') {
    for (const command of commands) {
      if (('existing' in command && !existing) || !command.name.startsWith(query)) continue
      options.push({
        key: command.name, label: `/${command.name}${'argument' in command ? ` <${command.argument}>` : ''}`,
        description: command.description,
        select: complete => selectCommand(`/${command.name}`, !!complete || 'argument' in command),
      })
    }
  } else if (skillsOpen && online && loaded) {
    const matches = catalog.skills.filter(skill => skill.name.toLowerCase().includes(query))
    const names = new Map<string, number>()
    for (const skill of matches) names.set(skill.name, (names.get(skill.name) ?? 0) + 1)
    const rank = (name: string) => name === query ? 0 : name.startsWith(query) ? 1 : 2
    for (const skill of matches.sort((a, b) => rank(a.name.toLowerCase()) - rank(b.name.toLowerCase()))) {
      options.push({
        key: skill.path, label: `$${skill.name}`,
        description: skill.shortDescription || skill.description,
        detail: (names.get(skill.name) ?? 0) > 1 ? skill.path : undefined,
        select: () => selectSkill(skill, trigger.start, trigger.end),
      })
    }
  }
  const current = selection.menu === menu ? Math.min(selection.index, Math.max(0, options.length - 1)) : 0
  useLayoutEffect(() => {
    if (visible) list.current?.children[current]?.scrollIntoView({ block: 'nearest' })
  }, [visible, current, menu])

  const message = skillsOpen
    ? !online ? 'Connect an account to find skills.'
      : !loaded ? 'Loading skills…' : catalog.error || 'No matching skills.'
    : 'No matching commands.'

  function updateCaret(area: HTMLTextAreaElement) {
    setCaret({ scope, start: area.selectionStart, end: area.selectionEnd })
  }

  function navigate(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (!visible || event.nativeEvent.isComposing) return false
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      setDismissed(menu)
    } else if (options.length && (event.key === 'ArrowDown' || event.key === 'ArrowUp') && !event.shiftKey) {
      event.preventDefault()
      const delta = event.key === 'ArrowDown' ? 1 : -1
      setSelection({ menu, index: (current + delta + options.length) % options.length })
    } else if (options.length && !event.shiftKey && (event.key === 'Enter' || event.key === 'Tab')) {
      event.preventDefault()
      options[current].select(event.key === 'Tab')
    } else return false
    return true
  }

  return {
    updateCaret,
    blur: () => { setCaret(null); setDismissed('') },
    navigate,
    attributes: {
      'aria-autocomplete': 'list' as const,
      'aria-controls': visible ? id : undefined,
      'aria-activedescendant': visible && options.length ? `${id}-${current}` : undefined,
    },
    panel: visible && <div className="composer-suggestions">
      <ul ref={list} id={id} role="listbox" aria-label={skillsOpen ? 'Codex skills' : 'Codex commands'}>
        {options.map((option, index) => <li key={option.key} id={`${id}-${index}`} role="option"
          aria-selected={index === current} onMouseDown={event => event.preventDefault()}
          onMouseMove={() => setSelection({ menu, index })} onClick={() => option.select()}>
          <code>{option.label}</code><span>{option.description}</span>
          {option.detail && <small title={option.detail}>{option.detail}</small>}
        </li>)}
      </ul>
      {!options.length && <p role="status">{message}</p>}
    </div>,
  }
}
