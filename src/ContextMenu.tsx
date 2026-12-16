import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import type { KeyboardEvent, MouseEvent } from 'react'
import type { LucideIcon } from 'lucide-react'
import { X } from 'lucide-react'

export type MenuItem = {
  label: string
  icon: LucideIcon
  run: () => void
  disabled?: boolean
  divider?: boolean
}

type MenuState = {
  label: string
  items: MenuItem[]
  anchor: HTMLElement
  x: number
  y: number
}

export type BindMenu = (label: string, items: () => MenuItem[]) => {
  'aria-keyshortcuts': string
  onContextMenu: (event: MouseEvent<HTMLElement>) => void
  onKeyDown: (event: KeyboardEvent<HTMLElement>) => void
}

export function useContextMenu() {
  const [menu, setMenu] = useState<MenuState | null>(null)

  const close = useCallback((restoreFocus: boolean) => {
    setMenu(null)
    if (restoreFocus && menu?.anchor.isConnected) menu.anchor.focus({ preventScroll: true })
  }, [menu])

  const bind: BindMenu = (label, items) => ({
    'aria-keyshortcuts': 'Shift+F10',
    onContextMenu: event => {
      event.preventDefault()
      event.stopPropagation()
      const anchor = event.currentTarget
      const { left, bottom } = anchor.getBoundingClientRect()
      const hasPointer = event.clientX !== 0 || event.clientY !== 0
      setMenu({ label, items: items(), anchor, x: hasPointer ? event.clientX : left + 6, y: hasPointer ? event.clientY : bottom + 3 })
    },
    onKeyDown: event => {
      if (event.key !== 'ContextMenu' && !(event.key === 'F10' && event.shiftKey)) return
      event.preventDefault()
      event.stopPropagation()
      const anchor = event.currentTarget
      const { left, bottom } = anchor.getBoundingClientRect()
      setMenu({ label, items: items(), anchor, x: left + 6, y: bottom + 3 })
    },
  })

  return { bind, element: menu && <ContextMenu menu={menu} close={close}/> }
}

function ContextMenu({ menu, close }: { menu: MenuState; close: (restoreFocus: boolean) => void }) {
  const panel = useRef<HTMLDivElement>(null)
  const [position, setPosition] = useState({ left: menu.x, top: menu.y })

  useLayoutEffect(() => {
    const element = panel.current
    if (!element) return
    const { width, height } = element.getBoundingClientRect()
    setPosition({
      left: Math.max(6, Math.min(menu.x, window.innerWidth - width - 6)),
      top: Math.max(6, Math.min(menu.y, window.innerHeight - height - 6)),
    })
    const first = element.querySelector<HTMLElement>('.context-item:not(:disabled)') ?? element
    first.focus({ preventScroll: true })
  }, [menu])

  useLayoutEffect(() => {
    function dismissOutside(event: PointerEvent) {
      if (event.target instanceof Node && !panel.current?.contains(event.target)) close(false)
    }
    function dismiss() { close(false) }
    document.addEventListener('pointerdown', dismissOutside, true)
    window.addEventListener('resize', dismiss)
    window.addEventListener('blur', dismiss)
    return () => {
      document.removeEventListener('pointerdown', dismissOutside, true)
      window.removeEventListener('resize', dismiss)
      window.removeEventListener('blur', dismiss)
    }
  }, [close])

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key === 'Tab') {
      close(true)
      return
    }
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      close(true)
      return
    }
    const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'))
    if (!items.length) return
    const from = items.indexOf(document.activeElement as HTMLButtonElement)
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      items[from]?.click()
      return
    }
    let next: number
    switch (event.key) {
      case 'ArrowDown': next = (from + 1) % items.length; break
      case 'ArrowUp': next = (from <= 0 ? items.length : from) - 1; break
      case 'Home': next = 0; break
      case 'End': next = items.length - 1; break
      default: return
    }
    event.preventDefault()
    items[next]?.focus()
  }

  return <div ref={panel} className="context-menu" role="menu" aria-label={menu.label} tabIndex={-1}
    style={position} onKeyDown={navigate} onContextMenu={event => event.preventDefault()}>
    <div className="context-menu-header" role="presentation">
      <button type="button" className="icon-btn" role="menuitem" tabIndex={-1} aria-label="Close menu"
        title="Close (Esc)" onClick={() => close(true)}><X size={14}/></button>
    </div>
    {menu.items.map(({ label, icon: Icon, run, disabled, divider }) => <div key={label} role="presentation">
      {divider && <div className="context-divider" role="separator"/>}
      <button type="button" className="context-item" role="menuitem" tabIndex={-1} disabled={disabled}
        onClick={() => { close(true); run() }}>
        <Icon size={15} aria-hidden="true"/><span>{label}</span>
      </button>
    </div>)}
  </div>
}
