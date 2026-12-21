import { useEffect, useId, useRef, useState } from 'react'
import type { FormEvent, MouseEvent } from 'react'
import { ask } from '@tauri-apps/plugin-dialog'
import { ChevronDown, Pencil, Play, Plus, Trash2 } from 'lucide-react'
import { errorMessage } from './api'

export type QuickCommand = {
  id: string
  name: string
  command: string
  directory: string
  projectId: string | null
}

type SavedCommands = { commands: QuickCommand[]; recent: Record<string, string> }
const storageKey = 'kraiven-quick-commands'

function readCommands(): SavedCommands {
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey) ?? 'null')
    if (Array.isArray(saved?.commands) && saved.recent && typeof saved.recent === 'object') return saved
  } catch {
    // An unavailable or unreadable local preference starts with an empty list.
  }
  return { commands: [], recent: {} }
}

function directoryError(directory: string) {
  if (directory.startsWith('/') || /^[a-z]:[\\/]/i.test(directory) || directory.startsWith('\\\\')) {
    return 'Enter a path relative to the project, such as ./app.'
  }
  let depth = 0
  for (const part of directory.split('/')) {
    if (!part || part === '.') continue
    depth += part === '..' ? -1 : 1
    if (depth < 0) return 'Working directory must be inside the project.'
  }
  return ''
}

export function QuickCommands({ projectId, run, report }: {
  projectId: string
  run: (command: QuickCommand) => void
  report: (error: unknown) => void
}) {
  const [saved, setSaved] = useState(readCommands)
  const [editor, setEditor] = useState<QuickCommand | null>(null)
  const popover = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const menuId = useId()
  const commands = saved.commands.filter(item => item.projectId === null || item.projectId === projectId)
  const recent = commands.length === 1 ? commands[0] : commands.find(item => item.id === saved.recent[projectId])

  function persist(next: SavedCommands) {
    localStorage.setItem(storageKey, JSON.stringify(next))
    setSaved(next)
  }

  function runCommand(command: QuickCommand) {
    popover.current?.hidePopover()
    try {
      persist({ ...saved, recent: { ...saved.recent, [projectId]: command.id } })
    } catch (error) {
      report(error)
    }
    run(command)
  }

  function toggleMenu(event: MouseEvent<HTMLButtonElement>) {
    const panel = popover.current
    if (!panel) return
    if (panel.matches(':popover-open')) {
      panel.hidePopover()
      return
    }
    const { left, bottom } = event.currentTarget.getBoundingClientRect()
    panel.showPopover()
    const { width, height } = panel.getBoundingClientRect()
    panel.style.left = `${Math.max(8, Math.min(left, window.innerWidth - width - 8))}px`
    panel.style.top = `${Math.max(8, Math.min(bottom + 5, window.innerHeight - height - 8))}px`
    panel.querySelector('button')?.focus()
  }

  function edit(command: QuickCommand) {
    popover.current?.hidePopover()
    setEditor(command)
  }

  async function remove(command: QuickCommand) {
    try {
      if (!await ask(`Remove “${command.name}” from your quick commands?`, {
        title: 'Delete command', kind: 'warning', okLabel: 'Delete',
      })) return
      persist({
        commands: saved.commands.filter(item => item.id !== command.id),
        recent: Object.fromEntries(Object.entries(saved.recent).filter(([, id]) => id !== command.id)),
      })
      trigger.current?.focus()
    } catch (error) {
      report(error)
    }
  }

  const playLabel = recent ? `Run ${recent.name}` : 'Choose a quick command'
  return <div className="quick-commands">
    <button type="button" className="quick-command-play" title={playLabel} aria-label={playLabel}
      onClick={recent ? () => runCommand(recent) : toggleMenu}><Play size={14}/></button>
    <button ref={trigger} type="button" title="Quick commands" aria-label="Quick commands" aria-controls={menuId}
      onClick={toggleMenu}><ChevronDown size={13}/></button>
    <div ref={popover} className="quick-command-picker" id={menuId} popover="auto"
      role="group" aria-label="Quick commands">
      {commands.map(item => <div key={item.id} className="quick-command-row">
        <button type="button" className="quick-command-run" title={item.command} onClick={() => runCommand(item)}>
          <Play size={14}/><span><strong>{item.name}</strong><small>{item.projectId === null ? 'Global · ' : ''}{item.directory || '.'}</small></span>
        </button>
        <button type="button" title={`Edit ${item.name}`} aria-label={`Edit ${item.name}`} onClick={() => edit(item)}><Pencil size={14}/></button>
        <button type="button" title={`Delete ${item.name}`} aria-label={`Delete ${item.name}`} onClick={() => void remove(item)}><Trash2 size={14}/></button>
      </div>)}
      <button type="button" className="quick-command-add"
        onClick={() => edit({ id: crypto.randomUUID(), name: '', command: '', directory: '', projectId })}>
        <Plus size={15}/> Add command
      </button>
    </div>
    {editor && <CommandEditor initial={editor} projectId={projectId}
      close={() => { setEditor(null); trigger.current?.focus() }}
      save={command => {
        const exists = saved.commands.some(item => item.id === command.id)
        const commands = exists ? saved.commands.map(item => item.id === command.id ? command : item) : [...saved.commands, command]
        persist({ ...saved, commands })
      }}/>}
  </div>
}

function CommandEditor({ initial, projectId, close, save }: {
  initial: QuickCommand; projectId: string; close: () => void; save: (command: QuickCommand) => void
}) {
  const [draft, setDraft] = useState(initial)
  const [error, setError] = useState('')
  const dialog = useRef<HTMLDialogElement>(null)
  const titleId = useId()

  useEffect(() => { dialog.current?.showModal() }, [])

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const name = draft.name.trim()
    const directory = draft.directory.trim()
    const validation = !name || !draft.command.trim() ? 'Enter a name and a command.' : directoryError(directory)
    if (validation) {
      setError(validation)
      return
    }
    try {
      save({ ...draft, name, directory })
      dialog.current?.close()
    } catch (error) {
      setError(errorMessage(error))
    }
  }

  return <dialog ref={dialog} className="quick-command-editor" aria-labelledby={titleId} onClose={close}
    onKeyDown={event => { if (event.key === 'Escape') event.stopPropagation() }}>
    <form onSubmit={submit}>
      <h2 id={titleId}>{initial.name ? 'Edit command' : 'Add command'}</h2>
      <label>Name<input autoFocus required value={draft.name} placeholder="Start frontend"
        onChange={event => setDraft({ ...draft, name: event.target.value })}/></label>
      <label>Command<textarea required rows={3} value={draft.command} placeholder="npm run dev" spellCheck={false}
        onChange={event => setDraft({ ...draft, command: event.target.value })}/></label>
      <label>Working directory<input value={draft.directory} placeholder="./app" spellCheck={false}
        onChange={event => setDraft({ ...draft, directory: event.target.value })}/>
        <small>Relative to the project. Leave blank to use the project root.</small></label>
      <label>Scope<select value={draft.projectId === null ? 'global' : 'project'}
        onChange={event => setDraft({ ...draft, projectId: event.target.value === 'global' ? null : projectId })}>
        <option value="project">This project</option>
        <option value="global">Global</option>
      </select></label>
      {error && <p className="quick-command-error" role="alert">{error}</p>}
      <div className="quick-command-actions">
        <button type="button" className="secondary-button" onClick={() => dialog.current?.close()}>Cancel</button>
        <button type="submit" className="primary-button">Save command</button>
      </div>
    </form>
  </dialog>
}
