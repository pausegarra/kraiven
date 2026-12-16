import { useId, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react'
import type { CSSProperties, KeyboardEvent, Ref } from 'react'
import { Check, ChevronDown, Search, X } from 'lucide-react'
import type { Model, ModelSettings } from './api'
import { Select } from './Select'

import { effortLabel, resolveModel, supportsEffort } from './model-preferences'

export function ModelPicker({ models, settings, onChange, disabled, openRef }: {
  models: Model[]
  settings: ModelSettings
  onChange: (settings: ModelSettings) => void
  disabled: boolean
  openRef?: Ref<() => void>
}) {
  const panelId = useId()
  const listId = useId()
  const root = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const search = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLUListElement>(null)
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [active, setActive] = useState(0)
  const [position, setPosition] = useState<CSSProperties>({})
  const selected = resolveModel(models, settings.model)
  const efforts = selected?.supportedReasoningEfforts ?? []
  const effort = supportsEffort(selected, settings.effort)
    ? settings.effort : selected?.defaultReasoningEffort
  const tiers = selected?.serviceTiers ?? []
  const tier = tiers.find(option => option.id === (settings.serviceTier ?? selected?.defaultServiceTier))
  const displayName = selected?.displayName ?? settings.model ?? 'Default model'
  const openPanel = open && !disabled
  const term = query.trim().toLowerCase()
  const filtered = models.filter(model => `${model.displayName} ${model.model}`.toLowerCase().includes(term))
  const activeIndex = Math.min(active, Math.max(0, filtered.length - 1))

  function close(restoreFocus: boolean) {
    setOpen(false)
    if (restoreFocus) trigger.current?.focus()
  }

  function choose(model: Model) {
    if (model.model !== selected?.model || !settings.model) {
      onChange({
        model: model.model,
        effort: model.defaultReasoningEffort ?? null,
        serviceTier: 'default',
      })
    }
    close(true)
  }

  function openPicker() {
    if (disabled) return
    setQuery('')
    setActive(Math.max(0, models.findIndex(model => model.model === selected?.model)))
    setOpen(true)
  }

  useImperativeHandle(openRef, () => openPicker)

  function toggle() {
    if (open) close(false)
    else openPicker()
  }

  useLayoutEffect(() => {
    if (!openPanel) return
    function place() {
      const anchor = trigger.current?.getBoundingClientRect()
      if (!anchor) return
      const width = Math.min(360, window.innerWidth - 24)
      const above = anchor.top - 20
      const below = window.innerHeight - anchor.bottom - 20
      const showAbove = above >= 250 || above >= below
      setPosition({
        left: Math.max(12, Math.min(anchor.left, window.innerWidth - width - 12)),
        width,
        maxHeight: Math.min(400, showAbove ? above : below),
        ...(showAbove ? { bottom: window.innerHeight - anchor.top + 8 } : { top: anchor.bottom + 8 }),
      })
    }
    const dismissOutside = (event: PointerEvent) => {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false)
    }
    place()
    search.current?.focus()
    window.addEventListener('resize', place)
    window.addEventListener('scroll', place, true)
    document.addEventListener('pointerdown', dismissOutside)
    return () => {
      window.removeEventListener('resize', place)
      window.removeEventListener('scroll', place, true)
      document.removeEventListener('pointerdown', dismissOutside)
    }
  }, [openPanel])

  useLayoutEffect(() => {
    if (!openPanel) return
    list.current?.children[activeIndex]?.scrollIntoView({ block: 'nearest' })
  }, [activeIndex, openPanel, term])

  function navigate(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const delta = event.key === 'ArrowDown' ? 1 : -1
      setActive(Math.max(0, Math.min(filtered.length - 1, activeIndex + delta)))
    } else if (event.key === 'Enter') {
      event.preventDefault()
      const model = filtered[activeIndex]
      if (model) choose(model)
    }
  }

  return <div ref={root} className="model-picker" onBlur={event => {
    if (event.relatedTarget instanceof Node && !event.currentTarget.contains(event.relatedTarget)) close(false)
  }} onKeyDown={event => {
    if (event.key === 'Escape' && !event.nativeEvent.isComposing && openPanel) {
      event.preventDefault()
      event.stopPropagation()
      close(true)
    }
  }}>
    <button ref={trigger} type="button" className="model-trigger" disabled={disabled}
      aria-label={`Codex model: ${displayName}`} aria-haspopup="dialog" aria-expanded={openPanel}
      aria-controls={openPanel ? panelId : undefined} onClick={toggle}
      onKeyDown={event => {
        if (event.key === 'ArrowDown' && !openPanel && !disabled) {
          event.preventDefault()
          toggle()
        }
      }}
      title={displayName}>
      <span>{displayName}</span>
      {!!effort && efforts.length > 0 && <small>{effortLabel(effort)}</small>}
      {tier && <small>{tier.name}</small>}
      <ChevronDown size={13} aria-hidden="true"/>
    </button>
    {openPanel && <div id={panelId} className="model-popover" role="dialog" aria-label="Choose a Codex model" style={position}>
      <div className="model-search">
        <Search size={16} aria-hidden="true"/>
        <input ref={search} role="combobox" aria-label="Search models" aria-autocomplete="list" aria-expanded="true"
          aria-controls={listId} aria-activedescendant={filtered.length ? `${listId}-${activeIndex}` : undefined}
          placeholder="Search models…" value={query} autoComplete="off" spellCheck={false}
          onChange={event => { setQuery(event.target.value); setActive(0) }} onKeyDown={navigate}/>
        <button type="button" className="icon-btn" aria-label="Close model picker" title="Close (Esc)"
          onClick={() => close(true)}><X size={15}/></button>
      </div>
      <ul ref={list} id={listId} className="model-options" role="listbox" aria-label="Available models">
        {filtered.map((model, index) => {
          const checked = model.model === selected?.model
          return <li id={`${listId}-${index}`} key={model.model} role="option" aria-selected={checked}
            className={activeIndex === index ? 'highlighted' : ''}
            onMouseDown={event => event.preventDefault()} onPointerMove={() => setActive(index)} onClick={() => choose(model)}>
            <span>{model.displayName}</span>
            {checked && <Check size={15} aria-hidden="true"/>}
          </li>
        })}
      </ul>
      {!filtered.length && <p className="model-empty" role="status">No models match your search.</p>}
      {selected && (!!efforts.length || !!tiers.length) && <div className="model-settings">
        {!!efforts.length && <label>Reasoning
          <Select inline value={effort ?? ''} onChange={event =>
            onChange({ ...settings, model: selected.model, effort: event.target.value })}>
            {efforts.map(option => <option key={option.reasoningEffort} value={option.reasoningEffort}
              title={option.description}>{effortLabel(option.reasoningEffort)}</option>)}
          </Select>
        </label>}
        {!!tiers.length && <label>Speed
          <Select inline value={tier?.id ?? 'default'} onChange={event =>
            onChange({ ...settings, model: selected.model, serviceTier: event.target.value })}>
            <option value="default">Standard</option>
            {tiers.filter(option => option.id !== 'default').map(option =>
              <option key={option.id} value={option.id} title={option.description}>{option.name}</option>)}
          </Select>
        </label>}
      </div>}
    </div>}
  </div>
}
