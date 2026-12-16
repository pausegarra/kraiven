import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { ArrowUp, CircleAlert, FolderPlus, Paperclip, Square, X } from 'lucide-react'
import type { Chat, CodexEvent, Model, ModelSettings, PermissionMode, Profile, Skill, WorkspaceFolder } from './api'
import type { ChatLink } from './chat-links'
import { Mark } from './BrandMark'
import { ChatTurn, UserMessage } from './ChatTurn'
import { ImagePreview } from './ChatImage'
import type { Attachment } from './chat-images'
import { ContextMeter } from './ContextMeter'
import type { ContextUsage } from './context-window'
import { ModelPicker } from './ModelPicker'
import { PermissionSelector } from './PermissionSelector'
import { Select } from './Select'
import { slashCommand, useComposerSuggestions } from './ComposerSuggestions'
import type { Thread } from './thread'

type Answers = Record<string, { answers: string[] }>

function Approval({ event, respond }: { event: CodexEvent; respond: (event: CodexEvent, accepted: boolean, answers?: Answers) => Promise<void> }) {
  const [answers, setAnswers] = useState<Record<string, string>>({})
  const [sending, setSending] = useState(false)
  const params = event.params
  if (!params) return null
  const ask = event.method === 'item/tool/requestUserInput'
  const title = ask ? 'Codex needs an answer'
    : params.command ? 'Approve command' : event.method.includes('fileChange') ? 'Approve file changes' : 'Grant permissions'

  async function submit(accepted: boolean) {
    setSending(true)
    try { await respond(event, accepted, ask && accepted ? Object.fromEntries(
      Object.entries(answers).map(([id, value]) => [id, { answers: [value] }]),
    ) : undefined) }
    finally { setSending(false) }
  }

  return <aside className="approval" aria-label={title}>
    <h3><CircleAlert size={16}/>{title}</h3>
    {params.reason && <p>{params.reason}</p>}
    {params.command && <pre>{params.command}</pre>}
    {(params.grantRoot || params.cwd) && <code>{params.grantRoot ?? params.cwd}</code>}
    {params.permissions != null && <pre>{JSON.stringify(params.permissions, null, 2)}</pre>}
    {params.questions?.map(question => <label key={question.id} className="question">
      {question.question}
      {question.options?.length
        ? <Select inline value={answers[question.id] ?? ''} onChange={event => setAnswers(old => ({ ...old, [question.id]: event.target.value }))}>
          <option value="">Choose an answer</option>
          {question.options.map(option => <option key={option.label} title={option.description}>{option.label}</option>)}
        </Select>
        : <input type={question.isSecret ? 'password' : 'text'} value={answers[question.id] ?? ''}
            onChange={event => setAnswers(old => ({ ...old, [question.id]: event.target.value }))}/>}
    </label>)}
    <div className="approval-actions">
      <button className="secondary-button" disabled={sending} onClick={() => void submit(false)}>{ask ? 'Skip' : 'Decline'}</button>
      <button className="primary-button" disabled={sending || !!params.questions?.some(question => !answers[question.id])}
        onClick={() => void submit(true)}>{ask ? 'Reply' : 'Approve once'}</button>
    </div>
  </aside>
}

export function Conversation({ folder, standalone, chat, thread, profiles, profileId, online, models, modelSettings, permissionMode, input, pending, historyLoading, historyError, retryHistory,
  attachments, readingAttachments, addAttachments, removeAttachment, supportsImages, contextUsage,
  setProfile, setModel, setPermissionMode, setInput, send, planMode, stop, addProject, newStandaloneChat, openAccounts, showArchives, respond, openFile, openLink }: {
  folder?: WorkspaceFolder
  standalone: boolean
  chat?: Chat
  thread: Thread
  profiles: Profile[]
  profileId: string
  online: boolean
  models: Model[]
  modelSettings: ModelSettings
  permissionMode: PermissionMode
  input: string
  pending: boolean
  attachments: Attachment[]
  readingAttachments: boolean
  addAttachments: (files: File[]) => void
  removeAttachment: (id: string) => void
  supportsImages: boolean
  contextUsage: ContextUsage | null
  historyLoading: boolean
  historyError: string
  retryHistory: () => void
  setProfile: (id: string) => void
  setModel: (settings: ModelSettings) => void
  setPermissionMode: (mode: PermissionMode) => void
  setInput: (text: string, skill?: Skill) => void
  send: (text: string) => void
  planMode: boolean
  stop: () => void
  addProject: () => void
  newStandaloneChat: () => void
  openAccounts: () => void
  showArchives: () => void
  openFile: (path: string) => void
  openLink: (link: ChatLink) => void
  respond: (event: CodexEvent, accepted: boolean, answers?: Answers) => Promise<void>
}) {
  const timeline = useRef<HTMLDivElement>(null)
  const textarea = useRef<HTMLTextAreaElement>(null)
  const caretAfterEdit = useRef<number | null>(null)
  const openModel = useRef<(() => void) | null>(null)
  const filePicker = useRef<HTMLInputElement>(null)
  const [draggingImages, setDraggingImages] = useState(false)
  const [preview, setPreview] = useState<Attachment | null>(null)
  const follow = useRef(true)
  const previousChatId = useRef(chat?.id)
  const isEmpty = !thread.turns.length && !thread.queued && !thread.approvals.length && !historyLoading
  const working = thread.approvals.length ? 'Codex is waiting for your response'
    : thread.turnId ? 'Codex is working' : thread.queued ? 'Starting Codex' : ''
  const canSend = !pending && !thread.turnId && !historyLoading && !historyError && online && !readingAttachments
    && !!folder && !!(input.trim() || attachments.length) && (!attachments.length || supportsImages)
  const canRunCommand = !pending && !thread.turnId && !readingAttachments
  const modelDisabled = !online || pending || !!thread.turnId || !models.length

  function editInput(value: string, caret: number, skill?: Skill) {
    caretAfterEdit.current = caret
    setInput(value, skill)
    // Applying a choice can leave the text unchanged, for example when it already ends in a space.
    const area = textarea.current
    if (area && value === input) {
      caretAfterEdit.current = null
      area.focus()
      area.setSelectionRange(caret, caret)
      suggestions.updateCaret(area)
    }
  }

  function submit(text: string) {
    const command = slashCommand(text)
    if (canRunCommand && !attachments.length && !command?.argument) {
      if (command?.name === 'skills') {
        editInput('$', 1)
        return
      }
      if (command?.name === 'model' && !modelDisabled) {
        setInput('')
        openModel.current?.()
        return
      }
    }
    if (command ? canRunCommand : canSend) send(text)
  }

  const suggestions = useComposerSuggestions({
    input, scope: JSON.stringify([folder?.id, chat?.id, profileId]), projectId: folder?.id ?? null,
    profileId, online, enabled: !!folder && !chat?.archived && canRunCommand, existing: !!chat,
    selectSkill: (skill, start, end) => {
      const suffix = input.slice(end)
      const mention = `$${skill.name}${/^\s/.test(suffix) ? '' : ' '}`
      editInput(input.slice(0, start) + mention + suffix, start + mention.length + (/^\s/.test(suffix) ? 1 : 0), skill)
    },
    selectCommand: (text, complete) => {
      if (complete || attachments.length) editInput(text + ' ', text.length + 1)
      else submit(text)
    },
  })

  useLayoutEffect(() => {
    const area = textarea.current
    if (!area) return
    area.style.height = 'auto'
    area.style.height = `${area.scrollHeight}px`
  }, [input, chat?.id, folder?.id, chat?.archived])
  useLayoutEffect(() => {
    const area = textarea.current
    const caret = caretAfterEdit.current
    if (!area || caret === null) return
    caretAfterEdit.current = null
    area.focus()
    area.setSelectionRange(caret, caret)
    suggestions.updateCaret(area)
  })

  useEffect(() => {
    if (previousChatId.current !== chat?.id) {
      follow.current = true
      previousChatId.current = chat?.id
    }
  }, [chat?.id])
  useEffect(() => {
    if (follow.current && timeline.current) timeline.current.scrollTop = timeline.current.scrollHeight
  }, [thread.turns, thread.queued, thread.approvals, chat?.id])

  return <section className="conversation" aria-label="Codex chat">
    <div className="visually-hidden" role="status" aria-atomic="true">{working}</div>
    <div className={'timeline ' + (isEmpty ? 'empty-timeline' : '')} ref={timeline} onScroll={event => {
      const area = event.currentTarget
      follow.current = area.scrollHeight - area.scrollTop - area.clientHeight < 120
    }}>
      {isEmpty ? <div className="welcome">
        <Mark size="large"/>
        <h1>{folder ? chat ? 'Codex chat' : 'New chat' : standalone ? 'Opening workspace…' : 'Start a chat'}</h1>
        <p>{folder ? standalone ? 'Standalone chats share Kraiven’s local working folder.'
          : `Ask Codex to explore, explain, or edit the code in ${folder.name}.`
          : standalone ? 'Opening Kraiven’s standalone working folder.' : 'Open a project or start a standalone chat with Codex.'}</p>
        {!folder && !standalone && <div className="welcome-actions">
          <button className="primary-button" onClick={newStandaloneChat}>New standalone chat</button>
          <button className="secondary-button" onClick={addProject}><FolderPlus size={17}/> Add project</button>
        </div>}
      </div>
        : <div className="timeline-content">
          {historyLoading && <p className="muted" role="status">Loading chat…</p>}
          {thread.turns.map(turn => {
            const approvals = thread.approvals.filter(event =>
              (event.params?.turnId ?? thread.turnId) === turn.id)
            return <ChatTurn key={turn.id} turn={turn} root={folder?.path} openFile={openFile} openLink={openLink} chatId={chat?.id}
              approvals={approvals.length ? approvals.map(event =>
                <Approval key={String(event.requestId)} event={event} respond={respond}/>) : undefined}/>
          })}
          {thread.approvals.filter(event =>
            !thread.turns.some(turn => turn.id === (event.params?.turnId ?? thread.turnId)))
            .map(event => <Approval key={String(event.requestId)} event={event} respond={respond}/>)}
          {thread.queued && <>
            <UserMessage item={thread.queued}/>
            <p className="turn-time">Starting Codex…</p>
          </>}
        </div>}
    </div>
    {folder && <div className="composer-wrap">
      {thread.error && <p className="error-banner" role="alert">{thread.error}</p>}
      {historyError && <div className="history-error error-banner"><span role="alert">{historyError}</span>
        <button className="secondary-button" onClick={retryHistory}>Retry loading history</button></div>}
      {chat?.archived ? <p className="muted">Restore this chat in
        <button type="button" className="text-button" onClick={showArchives}>{standalone ? 'Standalone archives' : 'Project settings'}</button>to continue.</p> : <>
      <form className={`composer ${draggingImages ? 'dragging-images' : ''}`}
        onSubmit={event => { event.preventDefault(); submit(input) }}
        onDragOver={event => {
          if (pending || !event.dataTransfer.types.includes('Files')) return
          event.preventDefault()
          setDraggingImages(true)
        }}
        onDragLeave={event => {
          if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDraggingImages(false)
        }}
        onDrop={event => {
          setDraggingImages(false)
          if (!event.dataTransfer.files.length) return
          event.preventDefault()
          if (!pending) addAttachments(Array.from(event.dataTransfer.files))
        }}>
        <input hidden ref={filePicker} type="file" accept="image/png,image/jpeg,image/gif,image/webp" multiple
          onChange={event => {
            const files = Array.from(event.currentTarget.files ?? [])
            event.currentTarget.value = ''
            if (!pending) addAttachments(files)
          }}/>
        {!!attachments.length && <div className="composer-attachments" aria-label="Attached images">
          {attachments.map(image => <div className="attachment-preview" key={image.id}>
            <button type="button" className="attachment-image" title={image.name} aria-label={`View ${image.name}`}
              onClick={() => setPreview(image)}><img src={image.url} alt={image.name}/></button>
            <button type="button" className="attachment-remove" title="Remove image" aria-label={`Remove ${image.name}`}
              disabled={pending} onClick={() => removeAttachment(image.id)}><X size={12}/></button>
          </div>)}
        </div>}
        {readingAttachments && <p className="attachment-status" role="status">Reading images…</p>}
        {!!attachments.length && !supportsImages && <p className="attachment-status" role="status">Select a model that supports images.</p>}
        {suggestions.panel}
        <textarea ref={textarea} value={input} onChange={event => {
          setInput(event.target.value)
          suggestions.updateCaret(event.currentTarget)
        }} aria-label="Message to Codex" {...suggestions.attributes}
          placeholder={online ? 'Message Codex. Type $ for skills or / for commands.' : 'Connect an account to send messages…'}
          onFocus={event => suggestions.updateCaret(event.currentTarget)}
          onSelect={event => suggestions.updateCaret(event.currentTarget)}
          onBlur={suggestions.blur}
          onPaste={event => {
            const files = Array.from(event.clipboardData.files).filter(file => file.type.startsWith('image/'))
            const images = files.length ? files : Array.from(event.clipboardData.items).flatMap(item =>
              item.kind === 'file' && item.type.startsWith('image/') ? item.getAsFile() ?? [] : [])
            if (!images.length) return
            event.preventDefault()
            if (!pending) addAttachments(images)
          }}
          onKeyDown={event => {
            if (suggestions.navigate(event)) return
            if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault()
              submit(input)
            }
          }}/>
        <div className="composer-footer">
          <div className="composer-options">
            <button className="icon-btn attach-image" type="button" title="Attach images" aria-label="Attach images"
              disabled={pending || readingAttachments} onClick={() => filePicker.current?.click()}><Paperclip size={17}/></button>
            <PermissionSelector mode={permissionMode} disabled={pending || !!thread.turnId} onChange={setPermissionMode}/>
            {chat
              ? <span className="composer-account" title="Account for this chat">{profiles.find(profile => profile.id === profileId)?.label ?? 'Codex'}</span>
              : profiles.length
                ? <Select inline title="Account for this chat" aria-label="Codex account" value={profileId} disabled={pending}
                  onChange={event => setProfile(event.target.value)}>
                  <option value="">Choose account</option>{profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.label}</option>)}
                </Select>
                : <button className="text-button" type="button" onClick={openAccounts}>Connect account</button>}
            <ModelPicker key={chat?.id ?? profileId} models={models} settings={modelSettings} onChange={setModel}
              disabled={modelDisabled} openRef={openModel}/>
          </div>
          <div className="composer-controls">
            <ContextMeter usage={contextUsage}/>
            {thread.turnId ? <button className="send-button stop" type="button" title="Stop response" aria-label="Stop response" onClick={stop}><Square size={15}/></button>
              : <button className="send-button" type="submit" title="Send message" aria-label="Send message"
                disabled={slashCommand(input) ? !canRunCommand : !canSend}><ArrowUp size={19}/></button>}
          </div>
        </div>
      </form>
      <div className="composer-note">
        {!online && profileId ? <button className="text-button" onClick={openAccounts}>Manage account</button> : <span>{permissionMode === 'full' ? 'Full access enabled for all chats' : standalone ? 'Codex works in Kraiven’s standalone folder.' : 'Codex works in the project folder.'}</span>}
        <span>{planMode && <strong className="composer-plan-mode">Plan mode</strong>}<kbd>Shift + Enter</kbd> for a new line</span>
      </div>
      </>}
    </div>}
    {preview && <ImagePreview url={preview.url} alt={preview.name} onClose={() => setPreview(null)}/>}
  </section>
}
