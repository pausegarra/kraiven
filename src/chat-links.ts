export type FilePosition = { line: number; column: number }
export type ChatLink = { type: 'web'; url: string }
  | { type: 'file'; path: string; position?: FilePosition }

export function chatLink(href: string): ChatLink | undefined {
  try {
    if (/^https?:\/\//i.test(href)) {
      const url = new URL(href)
      if (!url.username && !url.password) return { type: 'web', url: url.href }
      return
    }

    const fragment = href.match(/#L([1-9]\d*)(?:C([1-9]\d*))?$/i)
    const suffix = fragment ?? href.match(/:([1-9]\d*)(?::([1-9]\d*))?$/)
    const target = suffix ? href.slice(0, suffix.index) : href
    let path: string
    if (/^file:\/\//i.test(target)) {
      const url = new URL(target)
      if (url.host || url.search || url.hash) return
      path = decodeURIComponent(url.pathname)
    } else {
      if (/^[a-z][a-z0-9+.-]*:|^[#?]|^\/\//i.test(target)) return
      path = decodeURIComponent(target)
    }
    if (!path || path.startsWith('//') || path.includes('\0')) return
    const position = suffix ? { line: Number(suffix[1]), column: Number(suffix[2] ?? 1) } : undefined
    return { type: 'file', path, position }
  } catch { return undefined }
}
