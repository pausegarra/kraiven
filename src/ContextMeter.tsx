import { useEffect, useId, useRef, useState } from 'react'
import type { CSSProperties } from 'react'
import { X } from 'lucide-react'
import type { ContextUsage } from './context-window'

const number = new Intl.NumberFormat('en')

export function ContextMeter({ usage }: { usage: ContextUsage | null }) {
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const id = useId()
  const ratio = usage?.limit ? Math.min(1, usage.used / usage.limit) : null
  const percent = ratio == null ? null : Math.round(ratio * 100)

  function close() {
    setOpen(false)
    trigger.current?.focus()
  }

  useEffect(() => {
    if (!open) return
    function dismiss(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false)
    }
    document.addEventListener('pointerdown', dismiss)
    return () => document.removeEventListener('pointerdown', dismiss)
  }, [open])

  return <div ref={root} className="context-meter" onKeyDown={event => {
    if (event.key === 'Escape' && open) { event.preventDefault(); event.stopPropagation(); close() }
  }}>
    <button ref={trigger} className="icon-btn context-meter-button" type="button" aria-expanded={open} aria-controls={open ? id : undefined}
      aria-label={percent == null ? 'Context usage' : `Context usage, ${percent}% used`}
      title={percent == null ? 'Context usage' : `${percent}% of context used`} onClick={() => setOpen(current => !current)}>
      <span className="context-ring" aria-hidden="true" style={{ '--context-filled': `${(ratio ?? 0) * 100}%` } as CSSProperties}/>
    </button>
    {open && <div id={id} className="context-popover" role="group" aria-label="Context window">
      <div className="context-popover-header">
        <strong>Context window</strong>
        <button type="button" className="icon-btn" aria-label="Close context window" title="Close (Esc)" onClick={close}><X size={14}/></button>
      </div>
      {usage ? <>
        <p>{number.format(usage.used)}{usage.limit ? ` / ${number.format(usage.limit)}` : ''} tokens</p>
        {percent != null && <small>{percent}% used</small>}
      </> : <p>A reading appears after Codex reports token usage for this chat.</p>}
    </div>}
  </div>
}
