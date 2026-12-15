import type { ContextUsage } from './context-window'
import type { CodexEvent, History, Item, MessagePart, PlanStep, RequestId, Turn } from './api'

export type TimelineTurn = Turn & {
  diff: string
  plan: PlanStep[]
  openedAt?: number
  closedAt?: number
}

export type Thread = {
  turns: TimelineTurn[]
  queued: Item | null
  contextUsage?: ContextUsage
  turnId: string | null
  approvals: CodexEvent[]
  diff: string
  error: string | null
  loaded: boolean
}

export const emptyThread: Thread = { turns: [], queued: null, turnId: null, approvals: [], diff: '', error: null, loaded: false }

export function userText(item: Item) {
  return item.content?.flatMap(content => content.type === 'text' && content.text ? [content.text] : []).join('\n') ?? ''
}

function matches(item: Item, next: Item) {
  if (item.id === next.id || (!!next.clientId && item.clientId === next.clientId)) return true
  return next.type === 'userMessage' && item.type === 'userMessage' && !!item.clientId && item.id === item.clientId
    && !next.clientId && userText(item) === userText(next)
}

function setItem(items: Item[], next: Item) {
  const index = items.findIndex(item => matches(item, next))
  if (index < 0) return [...items, next]
  return items.map((item, position) => position === index ? {
    ...item, ...next,
    text: next.text || item.text,
    aggregatedOutput: next.aggregatedOutput ?? item.aggregatedOutput,
    changes: next.changes?.length ? next.changes : item.changes,
  } : item)
}

function blankTurn(id: string): TimelineTurn {
  return { id, status: 'inProgress', items: [], diff: '', plan: [] }
}

function updateTurn(thread: Thread, id: string, update: (turn: TimelineTurn) => TimelineTurn) {
  const existing = thread.turns.find(turn => turn.id === id)
  const next = update(existing ?? blankTurn(id))
  const turns = existing ? thread.turns.map(turn => turn.id === id ? next : turn) : [...thread.turns, next]
  return { ...thread, turns }
}

function recordedTurn(existing: TimelineTurn, incoming: Turn, queued: Item | null) {
  const items = queued ? existing.items.reduce(setItem, [queued]) : existing.items
  return { ...existing, ...incoming, items: incoming.items.reduce(setItem, items) }
}

export function hydrate(current: Thread, history: History): Thread {
  const saved = history.thread.turns.map(turn => recordedTurn(blankTurn(turn.id), turn, null))
  const turns = current.turns.reduce((all, live) => {
    const disk = all.find(turn => turn.id === live.id)
    if (!disk) return [...all, live]
    const merged = {
      ...disk, ...live,
      items: live.items.reduce(setItem, disk.items),
      startedAt: live.startedAt ?? disk.startedAt,
      completedAt: live.completedAt ?? disk.completedAt,
      durationMs: live.durationMs ?? disk.durationMs,
    }
    return all.map(turn => turn.id === live.id ? merged : turn)
  }, saved)
  const approvals = [...history.approvals]
  current.approvals.forEach(event => {
    if (!approvals.some(other => other.requestId === event.requestId)) approvals.push(event)
  })
  const active = turns.findLast(turn => turn.status === 'inProgress')
  return { ...current, turns, approvals, turnId: current.turnId ?? active?.id ?? null, loaded: true }
}

export function queueMessage(thread: Thread, id: string, text: string, images: MessagePart[]): Thread {
  const content = text ? [{ type: 'text', text }, ...images] : images
  return { ...thread, error: null, queued: { id, type: 'userMessage', clientId: id, content } }
}

export function failSend(thread: Thread, clientId: string, error: string): Thread {
  return { ...thread, queued: thread.queued?.id === clientId ? null : thread.queued, error }
}

export function startTurn(thread: Thread, turn: Turn, now: number): Thread {
  const existing = thread.turns.find(previous => previous.id === turn.id)
  if (existing && existing.status !== 'inProgress') return thread
  return {
    ...updateTurn(thread, turn.id, previous => ({
      ...recordedTurn(previous, turn, thread.queued), openedAt: previous.openedAt ?? now,
    })),
    queued: null, turnId: turn.status === 'inProgress' ? turn.id : null, error: null,
    diff: thread.turnId === turn.id ? thread.diff : '',
  }
}

export function disconnectThread(thread: Thread, now: number): Thread {
  const next = thread.turnId ? updateTurn(thread, thread.turnId, turn => ({
    ...turn, status: 'interrupted', closedAt: now,
  })) : thread
  return { ...next, turnId: null, approvals: [], error: 'Codex disconnected.' }
}

export function resolveApproval(thread: Thread, requestId: RequestId): Thread {
  return { ...thread, approvals: thread.approvals.filter(event => event.requestId !== requestId) }
}

export function receive(thread: Thread, event: CodexEvent, now = Date.now()): Thread {
  const { method, params, requestId } = event
  if (!params) return thread
  if (requestId !== null) {
    return thread.approvals.some(existing => existing.requestId === requestId)
      ? thread : { ...thread, approvals: [...thread.approvals, event] }
  }
  if (method === 'serverRequest/resolved') {
    return params.requestId === undefined ? thread : resolveApproval(thread, params.requestId)
  }
  if (method === 'error') {
    return { ...thread, error: typeof params.error === 'string' ? params.error : params.error?.message ?? 'Codex returned an error.' }
  }
  if (method === 'turn/started' && params.turn) return startTurn(thread, params.turn, now)
  if (method === 'turn/completed' && params.turn) {
    const incoming = params.turn
    const active = thread.turnId === incoming.id
    return {
      ...updateTurn(thread, incoming.id, previous => ({
        ...recordedTurn(previous, incoming, thread.turnId && !active ? null : thread.queued), closedAt: now,
      })),
      queued: active || !thread.turnId ? null : thread.queued,
      turnId: active ? null : thread.turnId,
      approvals: thread.approvals.filter(approval =>
        approval.params?.turnId ? approval.params.turnId !== incoming.id : !active),
      error: incoming.error?.message ?? thread.error,
    }
  }

  const id = params.turnId ?? thread.turnId
  if (!id) return thread
  if (method === 'turn/diff/updated') {
    const diff = params.diff ?? ''
    return {
      ...updateTurn(thread, id, turn => ({ ...turn, diff })),
      diff: id === (thread.turnId ?? thread.turns.at(-1)?.id) ? diff : thread.diff,
    }
  }
  if (method === 'turn/plan/updated' && params.plan) {
    const plan = params.plan
    return updateTurn(thread, id, turn => ({ ...turn, plan }))
  }
  if ((method === 'item/started' || method === 'item/completed') && params.item) {
    const item = params.item
    return updateTurn(thread, id, turn => ({ ...turn, items: setItem(turn.items, item) }))
  }

  const itemId = params.itemId
  if (!itemId) return thread
  switch (method) {
    case 'item/agentMessage/delta':
    case 'item/plan/delta':
      return updateTurn(thread, id, turn => {
        const previous = turn.items.find(item => item.id === itemId)
        const type = method === 'item/plan/delta' ? 'plan' : 'agentMessage'
        return { ...turn, items: setItem(turn.items, { id: itemId, type, text: (previous?.text ?? '') + (params.delta ?? '') }) }
      })
    case 'item/commandExecution/outputDelta':
      return updateTurn(thread, id, turn => {
        const previous = turn.items.find(item => item.id === itemId)
        const output = ((previous?.aggregatedOutput ?? '') + (params.delta ?? '')).slice(-20000)
        return { ...turn, items: setItem(turn.items, { id: itemId, type: 'commandExecution', aggregatedOutput: output }) }
      })
    case 'item/fileChange/patchUpdated':
      return updateTurn(thread, id, turn => ({
        ...turn, items: setItem(turn.items, { id: itemId, type: 'fileChange',
          status: turn.items.find(item => item.id === itemId)?.status ?? 'inProgress',
          changes: params.changes ?? [], }),
      }))
    default:
      return thread
  }
}
