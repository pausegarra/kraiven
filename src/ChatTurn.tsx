import { memo, useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import { ArrowUpRight, Check, ChevronRight, Circle, Clock3, FileCode2, GitCompare, ListChecks, LoaderCircle, Wrench } from 'lucide-react'
import Markdown, { defaultUrlTransform } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import type { Item } from './api'
import { ChatImage } from './ChatImage'
import { chatLink } from './chat-links'
import type { ChatLink } from './chat-links'
import { localImagePath, remoteImage } from './chat-images'
import { DiffView } from './Inspector'
import { userText } from './thread'
import type { TimelineTurn } from './thread'
import { changedFiles } from './turn-files'

export const UserMessage = memo(function UserMessage({ item, chatId }: { item: Item; chatId?: string }) {
  const pictures = item.content?.filter(part => part.type === 'image' || part.type === 'localImage') ?? []
  const text = userText(item)
  return <article className="user-message" aria-label="Your message">
    {text && <div className="user-text">{text}</div>}
    {!!pictures.length && <div className="message-images">
      {pictures.map((picture, index) => <ChatImage key={index} source={picture.url ?? picture.path}
        alt={picture.name ?? `Image ${index + 1}`} chatId={chatId}/>)}
    </div>}
  </article>
})

const AgentText = memo(function AgentText({ text, chatId, openLink }: {
  text: string; chatId?: string; openLink: (link: ChatLink) => void
}) {
  const imageLink = (url: string) => /\.(?:png|jpe?g|gif|webp)(?:[?#]|$)/i.test(url)
    && (remoteImage(url) || localImagePath(url))
  return <div className="markdown"><Markdown skipHtml remarkPlugins={[remarkGfm]}
    urlTransform={(url, attr) => (
      attr === 'src' && (/^data:image\/(?:png|jpeg|gif|webp);base64,/i.test(url) || remoteImage(url) || localImagePath(url))
      || attr === 'href' && (imageLink(url) || chatLink(url))
    ) ? url : defaultUrlTransform(url)}
    components={{
      table: ({ children }) => <div className="markdown-table" role="region" aria-label="Table" tabIndex={0}>
        <table>{children}</table>
      </div>,
      a: ({ href, children }) => {
        if (href && imageLink(href)) return <ChatImage source={href}
          alt={typeof children === 'string' ? children : 'Image from Codex'} chatId={chatId}/>
        const link = href && chatLink(href)
        if (!link) return <span>{children}</span>
        return <a className="markdown-link" href={href} title={link.type === 'web' ? link.url : link.path}
          onClick={event => { event.preventDefault(); openLink(link) }}
          onAuxClick={event => { event.preventDefault(); if (event.button === 1) openLink(link) }}>{children}</a>
      },
      img: ({ src, alt }) => <ChatImage source={src} alt={alt || 'Image from Codex'} chatId={chatId}/>,
    }}>{text}</Markdown></div>
})

function duration(milliseconds: number) {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000))
  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor(seconds / 60) % 60
  const parts = [hours > 0 ? `${hours}h` : '', minutes > 0 ? `${minutes}m` : '', `${seconds % 60}s`]
  return parts.filter(Boolean).join(' ')
}

function TurnTime({ turn }: { turn: TimelineTurn }) {
  const [now, setNow] = useState(Date.now)
  const running = turn.status === 'inProgress'
  const start = turn.startedAt != null ? turn.startedAt * 1000 : turn.openedAt
  const end = turn.completedAt != null ? turn.completedAt * 1000 : turn.closedAt
  useEffect(() => {
    if (!running || start == null) return
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [running, start])
  const elapsed = running
    ? start == null ? null : now - start
    : turn.durationMs ?? (start != null && end != null ? end - start : null)
  const label = running ? 'Working' : turn.status === 'interrupted' ? 'Stopped' : turn.status === 'failed' ? 'Failed' : 'Worked'
  if (elapsed == null && label === 'Worked') return null
  const Icon = running ? LoaderCircle : Clock3
  return <div className="turn-time">
    <Icon size={14} className={running ? 'turn-spinner' : undefined} aria-hidden="true"/>
    <span>{label}{elapsed != null ? ` ${label === 'Failed' || label === 'Stopped' ? 'after' : 'for'} ${duration(elapsed)}` : running ? '…' : ''}</span>
  </div>
}

function isTool(item: Item) {
  return ['commandExecution', 'fileChange', 'mcpToolCall', 'dynamicToolCall', 'collabAgentToolCall', 'webSearch'].includes(item.type)
}

function failed(item: Item) {
  return item.status === 'failed' || item.status === 'declined' || item.success === false
    || (item.exitCode != null && item.exitCode !== 0)
}

function toolDescription(item: Item) {
  switch (item.type) {
    case 'commandExecution': return item.command ?? 'Command'
    case 'mcpToolCall': return [item.server, item.tool].filter(Boolean).join(' / ') || 'Integration'
    case 'dynamicToolCall': return item.tool ?? 'Tool'
    case 'collabAgentToolCall': return item.tool ? `Subagent · ${item.tool}` : 'Subagent'
    case 'webSearch': return item.query ? `Search · ${item.query}` : 'Web search'
    case 'fileChange': return (item.changes ?? []).map(change => change.path.split('/').pop()).join(', ') || 'File changes'
    default: return item.name ?? item.type
  }
}

function ToolGroup({ items, ongoing }: { items: Item[]; ongoing: boolean }) {
  let commands = 0
  let patches = 0
  let integrations = 0
  let tools = 0
  let errors = 0
  const readPaths = new Set<string>()
  for (const item of items) {
    if (item.type === 'commandExecution') {
      commands += 1
      item.commandActions?.forEach(action => { if (action.type === 'read' && action.path) readPaths.add(action.path) })
    } else if (item.type === 'fileChange') patches += 1
    else if (item.type === 'mcpToolCall') integrations += 1
    else tools += 1
    if (failed(item)) errors += 1
  }
  const active = ongoing ? items.findLast(item => item.status === 'inProgress') : undefined
  const activeLabel = active ? toolDescription(active) : ''
  const parts = [
    commands ? `${commands} ${commands === 1 ? 'command' : 'commands'}` : '',
    readPaths.size ? `${readPaths.size} ${readPaths.size === 1 ? 'file' : 'files'} read` : '',
    patches ? `${patches} ${patches === 1 ? 'patch' : 'patches'}` : '',
    integrations ? `${integrations} ${integrations === 1 ? 'integration' : 'integrations'}` : '',
    tools ? `${tools} ${tools === 1 ? 'tool call' : 'tool calls'}` : '',
  ].filter(Boolean)
  const Icon = active ? LoaderCircle : Wrench
  return <details className="turn-tools">
    <summary>
      <ChevronRight className="details-chevron" size={14} aria-hidden="true"/>
      <Icon className={active ? 'turn-spinner' : undefined} size={14} aria-hidden="true"/>
      <span>{parts.join(' · ')}</span>
      {activeLabel && <code className="active-tool" title={activeLabel}>{activeLabel}</code>}
      {active && <small>Running</small>}
      {errors > 0 && <small className="turn-failure">{errors} failed</small>}
    </summary>
    <ul className="turn-tool-list">
      {items.map(item => {
        const description = toolDescription(item)
        const error = typeof item.error === 'string' ? item.error : item.error?.message
        const status = item.exitCode != null ? `Exit ${item.exitCode}`
          : ongoing && item.status === 'inProgress' ? 'Running…' : failed(item) ? 'Failed' : ''
        return <li key={item.id}>
          <div className="tool-line">
            <code title={description}>{description}</code>
            {status && <small className={failed(item) ? 'turn-failure' : undefined}>{status}</small>}
          </div>
          {error && <p className="turn-failure">{error}</p>}
          {item.aggregatedOutput && <pre tabIndex={0} aria-label="Command output">{item.aggregatedOutput}</pre>}
        </li>
      })}
    </ul>
  </details>
}

function LineCounts({ added, removed }: { added: number; removed: number }) {
  if (!added && !removed) return null
  return <span className="turn-line-counts" aria-label={`${added} lines added and ${removed} lines removed`}>
    <span>+{added}</span><span>−{removed}</span>
  </span>
}

function ChangedFiles({ turn, root, openFile }: {
  turn: TimelineTurn
  root?: string
  openFile: (path: string) => void
}) {
  const files = useMemo(() => changedFiles(turn, root), [turn, root])
  if (!files.length) return null
  const added = files.reduce((total, file) => total + file.added, 0)
  const removed = files.reduce((total, file) => total + file.removed, 0)

  return <section className="turn-files" aria-label="Changed files">
    <header>
      <GitCompare size={15} aria-hidden="true"/>
      <h3>{files.length} {files.length === 1 ? 'file changed' : 'files changed'}</h3>
      <LineCounts added={added} removed={removed}/>
    </header>
    {files.map(file => {
      const slash = file.path.lastIndexOf('/')
      const path = file.relativePath
      return <details key={file.path} className="turn-file">
        <summary title={file.path}>
          <FileCode2 size={15} aria-hidden="true"/>
          <span className="turn-file-name">{file.path.slice(slash + 1)}</span>
          {slash >= 0 && <small className="turn-file-path">{file.path.slice(0, slash + 1)}</small>}
          <LineCounts added={file.added} removed={file.removed}/>
          <ChevronRight className="details-chevron" size={14} aria-hidden="true"/>
        </summary>
        <div className="turn-file-body">
          {file.diff ? <DiffView content={file.diff}/> : <p className="panel-note">No patch details were recorded.</p>}
          {path && !file.deleted && <button className="text-button turn-file-open" onClick={() => openFile(path)}>
            Open in editor <ArrowUpRight size={13}/>
          </button>}
        </div>
      </details>
    })}
  </section>
}

function activityBlocks(items: Item[]) {
  const result: ({ id: string; tools: Item[] } | { id: string; text: string; plan: boolean } | { id: string; image: Item })[] = []
  let current: Item[] | undefined
  for (const item of items) {
    if (isTool(item)) {
      if (!current) {
        current = []
        result.push({ id: item.id, tools: current })
      }
      current.push(item)
    } else if ((item.type === 'agentMessage' || item.type === 'plan') && item.text) {
      current = undefined
      result.push({ id: item.id, text: item.text, plan: item.type === 'plan' })
    } else if (item.type === 'imageGeneration' || item.type === 'imageView') {
      current = undefined
      result.push({ id: item.id, image: item })
    }
  }
  return result
}

export const ChatTurn = memo(function ChatTurn({ turn, root, approvals, openFile, openLink, chatId }: {
  turn: TimelineTurn
  root?: string
  chatId?: string
  approvals?: ReactNode
  openFile: (path: string) => void
  openLink: (link: ChatLink) => void
}) {
  const running = turn.status === 'inProgress'
  const messages = turn.items.filter(item => item.type === 'agentMessage' && item.text)
  const final = messages.filter(item => item.phase === 'final_answer')
  const last = messages.at(-1)
  if (!running && !final.length && last && !last.phase && turn.status === 'completed') final.push(last)
  const finalIds = new Set(final.map(item => item.id))
  const blocks = activityBlocks(turn.items.filter(item => !finalIds.has(item.id)))
  const responseImages = final.length ? blocks.flatMap(block => 'image' in block ? [block.image] : []) : []
  const activity = final.length ? blocks.filter(block => !('image' in block)) : blocks
  const users = turn.items.filter(item => item.type === 'userMessage')
  const renderImage = (image: Item) => <div key={image.id} className="turn-image">
    {image.result || image.savedPath || image.path
      ? <ChatImage source={image.result || image.savedPath || image.path}
        alt={image.revisedPrompt || 'Image from Codex'} chatId={chatId}/>
      : <p className="muted">{image.status === 'failed' ? 'Image generation failed.'
        : running ? 'Generating image…' : 'Image unavailable'}</p>}
  </div>
  return <article className="chat-turn" aria-label="Chat turn">
    {users.map(item => <UserMessage key={item.id} item={item} chatId={chatId}/>)}
    <TurnTime turn={turn}/>
    {turn.items.some(item => item.type === 'contextCompaction') && !running && turn.status === 'completed'
      && <p className="turn-time"><Check size={14} aria-hidden="true"/> Context compacted</p>}
    {!!turn.plan.length && <details className="turn-plan">
      <summary><ChevronRight className="details-chevron" size={14}/><ListChecks size={15}/>
        <span>Plan</span><small>{turn.plan.filter(step => step.status === 'completed').length} of {turn.plan.length} complete</small>
      </summary>
      <ul>{turn.plan.map((step, index) => {
        const Icon = step.status === 'completed' ? Check : step.status === 'inProgress' ? LoaderCircle : Circle
        return <li key={index}><Icon size={14} aria-label={step.status === 'inProgress' ? 'In progress' : step.status}/>{step.step}</li>
      })}</ul>
    </details>}
    {activity.map(block => 'tools' in block
      ? <ToolGroup key={block.id} items={block.tools} ongoing={running}/>
      : 'image' in block ? renderImage(block.image)
      : <section key={block.id} className="turn-update" aria-label={block.plan ? 'Plan' : 'Agent update'}>
        <AgentText text={block.text} chatId={chatId} openLink={openLink}/>
      </section>)}
    {approvals}
    <ChangedFiles turn={turn} root={root} openFile={openFile}/>
    {!!final.length && <section className="agent-message turn-response" aria-label="Codex response">
      {final.map(item => <AgentText key={item.id} text={item.text ?? ''} chatId={chatId} openLink={openLink}/>)}
      {!!responseImages.length && <div className="response-images">{responseImages.map(renderImage)}</div>}
    </section>}
  </article>
})
