import { useEffect, useRef, useState } from 'react'
import type { Turn } from './api'
import type { Thread } from './thread'

const storageKey = 'kraiven-unread-chats'
export type ChatActivity = 'working' | 'unread' | 'attention'

export function chatActivity(thread: Thread | undefined, pending: boolean, unread: boolean): ChatActivity | undefined {
  if (thread?.approvals.length) return 'attention'
  if (thread?.turnId || thread?.queued || pending) return 'working'
  if (unread) return 'unread'
}

const priority = { attention: 3, unread: 2, working: 1 }

export function higherActivity(current?: ChatActivity, next?: ChatActivity) {
  return next && (!current || priority[next] > priority[current]) ? next : current
}

function hasAppFocus() {
  return document.visibilityState === 'visible' && document.hasFocus()
}

export function useChatActivity(visibleChatId: string) {
  const [unread, setUnread] = useState<Set<string>>(() => {
    try {
      const saved: unknown = JSON.parse(localStorage.getItem(storageKey) ?? '[]')
      return new Set(Array.isArray(saved) ? saved.filter(id => typeof id === 'string') : [])
    } catch { return new Set() }
  })
  const completedTurns = useRef(new Set<string>())

  useEffect(() => {
    localStorage.setItem(storageKey, JSON.stringify([...unread]))
  }, [unread])

  useEffect(() => {
    if (!visibleChatId) return
    function markRead() {
      if (!hasAppFocus()) return
      setUnread(old => {
        if (!old.has(visibleChatId)) return old
        const next = new Set(old)
        next.delete(visibleChatId)
        return next
      })
    }
    markRead()
    window.addEventListener('focus', markRead)
    document.addEventListener('visibilitychange', markRead)
    return () => {
      window.removeEventListener('focus', markRead)
      document.removeEventListener('visibilitychange', markRead)
    }
  }, [visibleChatId])

  function recordCompletion(id: string, turn: Turn) {
    if (turn.status !== 'completed' && turn.status !== 'failed') return
    const key = JSON.stringify([id, turn.id])
    if (completedTurns.current.has(key)) return
    completedTurns.current.add(key)
    if (id !== visibleChatId || !hasAppFocus()) {
      setUnread(old => old.has(id) ? old : new Set(old).add(id))
    }
  }

  return { unread, recordCompletion }
}
