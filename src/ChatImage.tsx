import { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { ImageIcon, X } from 'lucide-react'
import { readChatImage } from './api'
import { inlineImage, localImagePath, remoteImage } from './chat-images'

export function ImagePreview({ url, alt, onClose }: { url: string; alt: string; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => { dialog.current?.showModal() }, [])
  return createPortal(<dialog ref={dialog} className="image-preview" aria-label="Image preview"
    onClose={onClose} onClick={event => { if (event.target === event.currentTarget) dialog.current?.close() }}>
    <div className="image-preview-content">
      <header><span>{alt}</span><button type="button" className="icon-btn" aria-label="Close preview"
        onClick={() => dialog.current?.close()}><X size={18}/></button></header>
      {failed ? <p role="status">Could not load this image.</p>
        : <img src={url} alt={alt} referrerPolicy="no-referrer" onError={() => setFailed(true)}/>}
    </div>
  </dialog>, document.body)
}

export function ChatImage({ source, alt, chatId }: { source?: string; alt: string; chatId?: string }) {
  const [preview, setPreview] = useState(false)
  const [failedSource, setFailedSource] = useState('')
  const [local, setLocal] = useState<{ path: string; image: string } | null>(null)
  const inline = useMemo(() => inlineImage(source ?? ''), [source])
  const remote = inline ? '' : remoteImage(source ?? '')
  const path = inline || remote ? '' : localImagePath(source ?? '')

  useEffect(() => {
    if (!chatId || !path) return
    let current = true
    readChatImage(chatId, path).then(image => {
      if (current) setLocal({ path, image: inlineImage(image) })
    }, () => {
      if (current) setLocal({ path, image: '' })
    })
    return () => { current = false }
  }, [chatId, path])

  const loadedLocal = local?.path === path ? local : null
  const image = inline || loadedLocal?.image || ''
  const url = image || remote
  const failed = !!failedSource && failedSource === url
  return <span className="chat-image">
    {url && !failed ? <button className={image ? 'chat-image-thumb' : 'chat-image-link'} type="button"
      title={alt} aria-label={`View image: ${alt}`} onClick={() => setPreview(true)}>
      {image ? <img src={image} alt={alt} loading="lazy" onError={() => setFailedSource(image)}/>
        : <><ImageIcon size={16}/> <span>{alt}</span></>}
    </button> : <span className="chat-image-label">{path && chatId && !loadedLocal && !failed ? 'Loading image…' : 'Image unavailable'}</span>}
    {preview && url && <ImagePreview url={url} alt={alt} onClose={() => setPreview(false)}/>}
  </span>
}
