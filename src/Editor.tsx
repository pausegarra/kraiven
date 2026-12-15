import { useEffect, useRef } from 'react'
import { FileCode2, RotateCw } from 'lucide-react'

export type Draft = { path: string; original: string; value: string; lineEnding: '\r\n' | '\n' }
export const isDirty = (draft: Draft) => draft.value !== draft.original.replace(/\r\n/g, '\n')
export function makeDraft(path: string, original: string): Draft {
  return { path, original, value: original.replace(/\r\n/g, '\n'), lineEnding: original.includes('\r\n') && !/(^|[^\r])\n/.test(original) ? '\r\n' : '\n' }
}
export const draftContent = (draft: Draft) => draft.value.replace(/\n/g, draft.lineEnding)

export function Editor({ draft, onChange, onSave, onReload, saving, error }: {
  draft: Draft
  onChange: (value: string) => void
  onSave: () => void
  onReload: () => void
  saving: boolean
  error: string
}) {
  const gutter = useRef<HTMLDivElement>(null)
  const lines = draft.value.split('\n').length
  const dirty = isDirty(draft)

  useEffect(() => {
    function saveShortcut(event: KeyboardEvent) {
      if (event.key.toLowerCase() !== 's' || !event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return
      event.preventDefault()
      if (dirty && !saving && !event.repeat) onSave()
    }

    window.addEventListener('keydown', saveShortcut)
    return () => window.removeEventListener('keydown', saveShortcut)
  }, [dirty, saving, onSave])

  return <section className="editor" aria-label="File editor" aria-keyshortcuts="Meta+S">
    <div className="editor-toolbar">
      <div className="editor-path" title={draft.path}><FileCode2 size={16}/><span>{draft.path}</span></div>
      <button className="icon-btn" title="Reload file" aria-label="Reload file" disabled={saving} onClick={onReload}><RotateCw size={15}/></button>
    </div>
    {error && <p className="error-banner" role="alert">{error}</p>}
    <div className="editor-area">
      <div className="line-gutter" aria-hidden="true" ref={gutter}>
        {Array.from({ length: lines }, (_, index) => <div key={index}>{index + 1}</div>)}
      </div>
      <textarea aria-label={`Edit ${draft.path}`} spellCheck={false} autoCapitalize="off" autoCorrect="off" wrap="off"
        value={draft.value} onChange={event => onChange(event.target.value)}
        onScroll={event => { if (gutter.current) gutter.current.scrollTop = event.currentTarget.scrollTop }}/>
    </div>
    <div className="editor-status"><span>UTF-8</span><span>{draft.lineEnding === '\r\n' ? 'CRLF' : 'LF'}</span><span>{lines} {lines === 1 ? 'line' : 'lines'}</span>
      <span role="status" className={dirty ? 'unsaved' : ''}>{saving ? 'Saving…' : dirty ? 'Unsaved' : 'Saved'}</span></div>
  </section>
}
