import { useRef, useState } from 'react'

const maxImageBytes = 10 * 1024 * 1024
const maxInputBytes = 24 * 1024 * 1024
const maxRenderBytes = 24 * 1024 * 1024
const maxFiles = 4

export type Attachment = { id: string; name: string; size: number; url: string }

function imageMime(bytes: Uint8Array) {
  if (bytes[0] === 137 && String.fromCharCode(...bytes.slice(1, 4)) === 'PNG') return 'image/png'
  if (bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255) return 'image/jpeg'
  const prefix = String.fromCharCode(...bytes)
  if (prefix.startsWith('RIFF') && prefix.slice(8, 12) === 'WEBP') return 'image/webp'
  if (prefix.startsWith('GIF87a') || prefix.startsWith('GIF89a')) return 'image/gif'
  return null
}

async function readAttachment(file: File): Promise<Attachment> {
  const mime = imageMime(new Uint8Array(await file.slice(0, 12).arrayBuffer()))
  if (!mime) throw new Error('Attach a PNG, JPEG, GIF, or WebP image.')
  const url = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = () => reject(new Error('Could not read the image.'))
    reader.readAsDataURL(new Blob([file], { type: mime }))
  })
  return { id: crypto.randomUUID(), name: file.name || 'Pasted image', size: file.size, url }
}

export function useChatAttachments(key: string, report: (value: unknown) => void) {
  const [values, setValues] = useState<Record<string, Attachment[]>>({})
  const [reading, setReading] = useState<Record<string, boolean>>({})
  const busy = useRef(new Set<string>())
  const items = values[key] ?? []

  async function add(files: File[]) {
    if (!files.length || busy.current.has(key)) return
    const accepted: File[] = []
    let size = items.reduce((total, attachment) => total + attachment.size, 0)
    for (const file of files) {
      if (items.length + accepted.length >= maxFiles) { report('Attach up to four images per message.'); break }
      if (file.size > maxImageBytes) { report('Each image must be 10 MiB or smaller.'); continue }
      if (size + file.size > maxInputBytes) { report('Image attachments exceed 24 MiB in total.'); continue }
      accepted.push(file)
      size += file.size
    }
    if (!accepted.length) return
    busy.current.add(key)
    setReading(old => ({ ...old, [key]: true }))
    try {
      const results = await Promise.allSettled(accepted.map(readAttachment))
      const attachments = results.flatMap(result => {
        if (result.status === 'fulfilled') return [result.value]
        report(result.reason)
        return []
      })
      setValues(old => ({ ...old, [key]: [...(old[key] ?? []), ...attachments] }))
    } finally {
      busy.current.delete(key)
      setReading(old => ({ ...old, [key]: false }))
    }
  }

  return {
    items, reading: !!reading[key], add,
    remove: (id: string) => setValues(old => ({ ...old, [key]: (old[key] ?? []).filter(item => item.id !== id) })),
    clear: (id: string) => setValues(old => ({ ...old, [id]: [] })),
    restore: (id: string, images: Attachment[]) => setValues(old => ({ ...old, [id]: images })),
  }
}

export function inlineImage(value: string) {
  if (!value || value.length > Math.ceil(maxRenderBytes / 3) * 4 + 30) return ''
  const declared = value.match(/^data:(image\/(?:png|jpeg|gif|webp));base64,/i)
  const encoded = declared ? value.slice(declared[0].length) : value
  try {
    const start = Uint8Array.from(atob(encoded.slice(0, 16)), char => char.charCodeAt(0))
    const mime = imageMime(start)
    if (!mime || (declared && mime !== declared[1].toLowerCase())) return ''
    return `data:${mime};base64,${encoded}`
  } catch {
    return ''
  }
}

export function remoteImage(value: string) {
  if (!/^https:\/\//i.test(value)) return ''
  try {
    const url = new URL(value)
    return url.username || url.password ? '' : url.href
  } catch { return '' }
}

export function localImagePath(value: string) {
  if (!value || value.startsWith('//') || value.includes('\0')) return ''
  try {
    if (value.startsWith('file://')) {
      const url = new URL(value)
      return !url.host || url.host === 'localhost' ? decodeURIComponent(url.pathname) : ''
    }
    return /^[a-z][a-z0-9+.-]*:/i.test(value) ? '' : decodeURIComponent(value)
  } catch { return '' }
}
