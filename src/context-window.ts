export type ContextUsage = { used: number; limit: number | null }

export function reportedContext(value: unknown): ContextUsage | null {
  const usage = value as { last?: { totalTokens?: number }; modelContextWindow?: number | null } | null
  const used = usage?.last?.totalTokens
  if (typeof used !== 'number' || !Number.isFinite(used) || used < 0) return null
  const limit = usage?.modelContextWindow
  return { used, limit: typeof limit === 'number' && Number.isFinite(limit) && limit > 0 ? limit : null }
}

const key = (chat: string) => `kraiven-context:${chat}`

export function rememberContext(chat: string, usage: ContextUsage) {
  try { localStorage.setItem(key(chat), JSON.stringify(usage)) }
  catch { /* The live reading remains available if storage is unavailable. */ }
}

export function previousContext(chat: string) {
  try {
    const raw = localStorage.getItem(key(chat))
    if (!raw) return null
    const value = JSON.parse(raw) as Partial<ContextUsage> | null
    return reportedContext({ last: { totalTokens: value?.used }, modelContextWindow: value?.limit })
  } catch { return null }
}
