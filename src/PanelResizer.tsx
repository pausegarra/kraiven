import { useEffect, useEffectEvent, useRef, useState } from 'react'
import type { KeyboardEvent, PointerEvent as ReactPointerEvent } from 'react'

type Panel = 'projects' | 'inspector'
type PanelSize = { width: number; min: number; max: number }

const minCenter = 350
const limits = {
  projects: { min: 165, max: 420, compact: 205, wide: 236 },
  inspector: { min: 200, max: 530, compact: 260, wide: 310 },
}

function clamp(value: number, min: number, max: number) {
  return Math.round(Math.max(min, Math.min(value, max)))
}

export function usePanelWidth(panel: Panel) {
  const key = `kraiven-${panel}-width`
  const [preferred, setPreferred] = useState<number | null>(() => {
    const saved = localStorage.getItem(key)
    const value = saved === null ? NaN : Number(saved)
    return Number.isFinite(value) ? clamp(value, limits[panel].min, limits[panel].max) : null
  })
  function update(width: number, save: boolean) {
    setPreferred(width)
    if (save) localStorage.setItem(key, String(width))
  }
  return { preferred, update }
}

export function panelSizes(
  viewport: number,
  projectsDocked: boolean,
  inspectorDocked: boolean,
  projectsPreferred: number | null,
  inspectorPreferred: number | null,
): { projects: PanelSize; inspector: PanelSize } {
  const budget = viewport - minCenter
  const side = limits.projects
  const inspector = limits.inspector
  const sideMax = Math.max(side.min, Math.min(side.max,
    projectsDocked ? budget - (inspectorDocked ? inspector.min : 0) : viewport - 64))
  const sideWidth = clamp(projectsPreferred ?? (viewport <= 1120 ? side.compact : side.wide), side.min, sideMax)
  const inspectorMax = Math.max(inspector.min, Math.min(inspector.max,
    inspectorDocked ? budget - (projectsDocked ? sideWidth : 0) : viewport - 64))
  const inspectorWidth = clamp(inspectorPreferred ?? (viewport <= 1120 ? inspector.compact : inspector.wide), inspector.min, inspectorMax)

  return {
    projects: { width: sideWidth, min: side.min, max: projectsDocked && inspectorDocked
      ? Math.max(side.min, Math.min(sideMax, budget - inspectorWidth)) : sideMax },
    inspector: { width: inspectorWidth, min: inspector.min, max: inspectorMax },
  }
}

export function PanelResizer({ panel, size, onResize }: {
  panel: Panel
  size: PanelSize
  onResize: (width: number, save: boolean) => void
}) {
  const [dragging, setDragging] = useState(false)
  const drag = useRef<{ id: number; fromX: number; fromWidth: number; width: number } | null>(null)
  const direction = panel === 'projects' ? 1 : -1

  function start(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0 || drag.current) return
    event.preventDefault()
    event.currentTarget.focus({ preventScroll: true })
    event.currentTarget.setPointerCapture(event.pointerId)
    drag.current = { id: event.pointerId, fromX: event.clientX, fromWidth: size.width, width: size.width }
    setDragging(true)
  }

  const move = useEffectEvent((event: PointerEvent) => {
    const active = drag.current
    if (!active || active.id !== event.pointerId) return
    active.width = clamp(active.fromWidth + direction * (event.clientX - active.fromX), size.min, size.max)
    onResize(active.width, false)
  })

  const finish = useEffectEvent((event?: PointerEvent) => {
    const active = drag.current
    if (!active || (event && active.id !== event.pointerId)) return
    if (event?.type === 'pointerup') move(event)
    drag.current = null
    setDragging(false)
    onResize(active.width, true)
  })

  useEffect(() => {
    const blur = () => finish()
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', finish)
    window.addEventListener('pointercancel', finish)
    window.addEventListener('blur', blur)
    return () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', finish)
      window.removeEventListener('pointercancel', finish)
      window.removeEventListener('blur', blur)
    }
  }, [])

  function keyResize(event: KeyboardEvent<HTMLDivElement>) {
    const step = event.shiftKey ? 40 : 10
    let next: number
    switch (event.key) {
      case 'ArrowLeft': next = size.width - direction * step; break
      case 'ArrowRight': next = size.width + direction * step; break
      case 'Home': next = size.min; break
      case 'End': next = size.max; break
      default: return
    }
    event.preventDefault()
    onResize(clamp(next, size.min, size.max), true)
  }

  return <div className={`panel-resizer ${dragging ? 'dragging' : ''}`} role="separator" aria-orientation="vertical"
    aria-label={panel === 'projects' ? 'Resize projects' : 'Resize file explorer'}
    aria-valuemin={size.min} aria-valuemax={size.max} aria-valuenow={size.width} tabIndex={0}
    onPointerDown={start} onKeyDown={keyResize}/>
}
