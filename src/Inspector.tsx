import { useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { ChevronDown, ChevronRight, Copy, FileCode2, FileText, Folder, FolderOpen, GitCompare, PanelRightClose, RefreshCw, Trash2 } from 'lucide-react'
import { errorMessage, gitDiff, listFiles } from './api'
import type { BindMenu, MenuItem } from './ContextMenu'
import type { Change, Changes, Diff, Entry, WorkspaceFolder } from './api'

export function DiffView({ content }: { content: string }) {
  return <pre className="diff-code" tabIndex={0} aria-label="Diff content">
    {content.split('\n').map((line, index) => {
      const kind = line.startsWith('+++') || line.startsWith('---') ? 'meta'
        : line.startsWith('+') ? 'added' : line.startsWith('-') ? 'removed'
        : line.startsWith('@@') ? 'hunk' : ''
      return <span className={kind} key={index}>{line || ' '}</span>
    })}
  </pre>
}

export function Inspector({ folder, changes, gitError, tab, setTab, revision, openFile, onClose, refresh, activePath, turnDiff, inactive, bindMenu, copyPath, reveal, moveToTrash, resizeHandle }: {
  folder?: WorkspaceFolder
  changes: Changes | null
  gitError: string
  tab: 'files' | 'changes'
  setTab: (tab: 'files' | 'changes') => void
  revision: number
  openFile: (path: string) => void
  onClose: () => void
  refresh: () => void
  activePath?: string
  turnDiff: string
  inactive: boolean
  bindMenu: BindMenu
  copyPath: (path: string) => void
  reveal: (path: string) => void
  moveToTrash?: (path: string) => Promise<boolean>
  resizeHandle: ReactNode
}) {
  const [selected, setSelected] = useState<Change | null>(null)
  const [tree, setTree] = useState<Record<string, Entry[]>>({})
  const [expanded, setExpanded] = useState(new Set(['']))
  const [treeError, setTreeError] = useState('')
  const [patch, setPatch] = useState<Diff | null>(null)
  const [patchError, setPatchError] = useState('')
  const selectedPath = selected?.path
  const projectId = folder?.id

  useEffect(() => {
    if (projectId === undefined || tab !== 'files') return
    let current = true
    Promise.allSettled([...expanded].map(async path => [path, await listFiles(projectId, path)] as const))
      .then(results => {
        if (!current) return
        setTree(Object.fromEntries(results.flatMap(result => result.status === 'fulfilled' ? [result.value] : [])))
        const failure = results.find(result => result.status === 'rejected')
        setTreeError(failure?.status === 'rejected' ? errorMessage(failure.reason) : '')
      })
    return () => { current = false }
  }, [projectId, expanded, revision, tab])

  useEffect(() => {
    if (projectId === undefined || !selectedPath || tab !== 'changes') return
    let current = true
    gitDiff(projectId, selectedPath).then(value => {
      if (current) { setPatch(value); setPatchError('') }
    }, error => {
      if (current) { setPatch(null); setPatchError(errorMessage(error)) }
    })
    return () => { current = false }
  }, [projectId, revision, selectedPath, tab])

  function toggle(path: string) {
    setExpanded(current => {
      const next = new Set(current)
      if (next.has(path)) next.delete(path)
      else next.add(path)
      return next
    })
  }

  function viewChanges(change: Change) {
    if (selectedPath !== change.path) {
      setPatch(null)
      setPatchError('')
      setSelected(change)
    }
    setTab('changes')
  }

  async function trash(path: string) {
    const target = path.replace(/\/+$/, '')
    if (!await moveToTrash?.(target)) return
    const removed = (entry: string) => entry === target || entry.startsWith(target + '/')
    setExpanded(current => new Set([...current].filter(entry => !removed(entry))))
    setSelected(current => current && removed(current.path) ? null : current)
    refresh()
  }

  function fileMenu(path: string, directory: boolean, change?: Change, deleted = false): MenuItem[] {
    const items: MenuItem[] = []
    if (directory) {
      const open = expanded.has(path)
      items.push({ label: open ? 'Collapse folder' : 'Expand folder', icon: open ? Folder : FolderOpen, run: () => toggle(path) })
    } else if (!deleted) {
      items.push({ label: 'Open in editor', icon: FileCode2, run: () => openFile(path) })
    }
    if (change) items.push({ label: 'View changes', icon: GitCompare, run: () => viewChanges(change) })
    if (!deleted) items.push({ label: 'Reveal in Finder', icon: FolderOpen, divider: items.length > 0, run: () => reveal(path) })
    items.push({ label: 'Copy relative path', icon: Copy, run: () => copyPath(path) })
    if (!deleted && moveToTrash) items.push({ label: 'Move to Trash', icon: Trash2, divider: true, run: () => void trash(path) })
    return items
  }

  function renderTree(path: string, depth: number) {
    return tree[path]?.map(entry => {
      const open = expanded.has(entry.path)
      const FolderIcon = open ? FolderOpen : Folder
      const Arrow = open ? ChevronDown : ChevronRight
      const change = changes?.files.find(change => change.path === entry.path)
      return <div key={entry.path}>
        <button
          className={'tree-row ' + (activePath === entry.path ? 'selected' : '')}
          style={{ paddingInlineStart: 10 + Math.min(depth, 7) * 14 }}
          title={entry.path}
          aria-expanded={entry.directory ? open : undefined}
          aria-current={activePath === entry.path ? 'true' : undefined}
          {...bindMenu(`File options for ${entry.name}`, () => fileMenu(entry.path, entry.directory, change))}
          onClick={() => entry.directory ? toggle(entry.path) : openFile(entry.path)}>
          {entry.directory ? <><Arrow size={12}/><FolderIcon size={15}/></> : <><span className="tree-indent"/><FileCode2 size={15}/></>}
          <span>{entry.name}</span>
        </button>
        {entry.directory && open && renderTree(entry.path, depth + 1)}
      </div>
    })
  }

  return <aside className="inspector" tabIndex={-1} inert={inactive} aria-label="Files and changes">
    {resizeHandle}
    <div className="inspector-header">
      <div className="view-tabs">
        <button className={tab === 'files' ? 'current' : ''} aria-pressed={tab === 'files'} onClick={() => setTab('files')}>Files</button>
        <button className={tab === 'changes' ? 'current' : ''} aria-pressed={tab === 'changes'} onClick={() => setTab('changes')}>Changes
          {!!changes?.files.length && <span className="count">{changes.files.length}</span>}
        </button>
      </div>
      <button className="icon-btn" title="Refresh files and changes" aria-label="Refresh files and changes" disabled={!folder} onClick={refresh}><RefreshCw size={15}/></button>
      <button className="icon-btn close-inspector" title="Hide file explorer" aria-label="Hide file explorer" onClick={onClose}><PanelRightClose size={16}/></button>
    </div>
    {!folder ? <div className="panel-empty"><Folder size={19}/><p>Open a project or standalone chat to browse files.</p></div>
      : tab === 'files' ? <div className="inspector-scroll">
        <div className="tree-root" tabIndex={0} title={folder.path}
          {...bindMenu(`Folder options for ${folder.name}`, () => [
            { label: 'Reveal in Finder', icon: FolderOpen, run: () => reveal('') },
            { label: 'Copy folder path', icon: Copy, run: () => copyPath(folder.path) },
            { label: 'Refresh files and changes', icon: RefreshCw, divider: true, run: refresh },
          ])}><FolderOpen size={15}/><span>{folder.name}</span></div>
        {treeError && <p className="panel-error" role="alert">{treeError}</p>}
        {renderTree('', 0)}
        {tree['']?.length === 0 && <p className="panel-note">This folder is empty.</p>}
        {!tree[''] && !treeError && <p className="panel-note" role="status">Opening folder…</p>}
      </div> : <div className="inspector-scroll">
        {gitError && <p className="panel-error" role="alert">{gitError}</p>}
        {!changes && !gitError && <p className="panel-note" role="status">Reading changes…</p>}
        {changes && !changes.git && <p className="panel-note">This folder is outside a Git repository.</p>}
        {changes?.git && !changes.files.length && <p className="panel-note">No pending Git changes.</p>}
        {changes?.files.map(change => {
          const status = (change.staged + change.unstaged).trim()
          const deleted = change.unstaged === 'D' || (change.staged === 'D' && change.unstaged === ' ')
          return <button className={'tree-row change-row ' + (selectedPath === change.path ? 'selected' : '')}
            title={change.path} aria-pressed={selectedPath === change.path} key={change.path}
            {...bindMenu(`Change options for ${change.path}`, () => fileMenu(change.path, false, change, deleted))}
            onClick={() => selectedPath === change.path ? setSelected(null) : viewChanges(change)}>
            <FileText size={15}/><span>{change.path}</span><code className={'git-status ' + (status.includes('D') ? 'deletion' : '')}>{status}</code>
          </button>
        })}
        {selectedPath && <section className="patch">
          <div className="patch-header"><span title={selectedPath}>{selectedPath}</span>
            {changes?.files.some(change => change.path === selectedPath && ![change.staged, change.unstaged].includes('D')) &&
              <button className="text-button" onClick={() => openFile(selectedPath)}>Open</button>}
          </div>
          {patchError && <p className="panel-error" role="alert">{patchError}</p>}
          {!patch && !patchError && <p className="panel-note" role="status">Loading diff…</p>}
          {patch?.unstaged && <><h3>Unstaged</h3><DiffView content={patch.unstaged}/></>}
          {patch?.staged && <><h3>Staged</h3><DiffView content={patch.staged}/></>}
          {patch && !patch.staged && !patch.unstaged && <p className="panel-note">This file no longer has changes.</p>}
        </section>}
        {turnDiff && <details className="turn-patch">
          <summary><GitCompare size={14}/> Diff from the last task</summary>
          <DiffView content={turnDiff}/>
        </details>}
      </div>}
  </aside>
}
