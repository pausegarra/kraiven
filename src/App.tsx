import { Activity, lazy, Suspense, useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react'
import type { CSSProperties } from 'react'
import { Archive, ArchiveRestore, ChartNoAxesColumnIncreasing, Check, ChevronDown, ChevronRight, CircleUserRound, Copy, FileCode2, Folder, FolderOpen, FolderPlus, FolderTree, GitBranch, MessageSquare, PanelLeft, PanelRight, Pencil, Plus, SlidersHorizontal, SquareTerminal, X } from 'lucide-react'
import { ask } from '@tauri-apps/plugin-dialog'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useContextMenu } from './ContextMenu'
import type { MenuItem } from './ContextMenu'
import { Accounts } from './Accounts'
import type { ProfileOperation, ProfileStatus } from './Accounts'
import { Conversation } from './Conversation'
import { mentionedSkills, slashCommand } from './ComposerSuggestions'
import { ArchivedChats } from './ArchivedChats'
import { ChatPagination, chatsPerPage, paginateChats } from './ChatPagination'
import { ChatActivityIcon } from './ChatActivityIcon'
import { chatActivity, higherActivity, useChatActivity } from './chat-activity'
import type { ChatActivity } from './chat-activity'
import { Mark } from './BrandMark'
import { Inspector } from './Inspector'
import { Usage } from './Usage'
import { ProjectSettings } from './ProjectSettings'
import { ProjectGroupSettings } from './ProjectGroupSettings'
import { QuickCommands } from './QuickCommands'
import type { QuickCommand } from './QuickCommands'
import { PanelResizer, panelSizes, usePanelWidth } from './PanelResizer'
import { projectModelSettings, resolveModel } from './model-preferences'
import { effectiveProjectAccount, inheritsAccount } from './account-preferences'
import { useChatAttachments } from './chat-images'
import type { ChatLink, FilePosition } from './chat-links'
import { pathInProject } from './turn-files'
import { previousContext, rememberContext, reportedContext } from './context-window'
import { Editor, draftContent, isDirty, makeDraft } from './Editor'
import type { Draft } from './Editor'
import {
  addProject, archiveProject, available, chooseFolder, codex, createProjectGroup, errorMessage, getStandaloneFolder, getWorkspace,
  gitChanges, moveProject, moveToTrash, onCloseTab, onCodex, openFileExternally, openWebLink, removeProjectGroup, renameProjectGroup, readFile, revealProjectItem,
  saveFile, savePermissionMode, setProjectGroupDefaultAccount, setProjectGroupModelDefaults, updateChat,
} from './api'
import type { Account, Changes, Chat, CodexEvent, History, Model, ModelSettings, PermissionMode, Profile, Project, ProjectGroup, Quota, Skill, Turn, Workspace, WorkspaceFolder } from './api'
import { disconnectThread, emptyThread, failSend, hydrate, queueMessage, receive, resolveApproval, startTurn } from './thread'
import type { Thread } from './thread'

const macTitleBar = available && navigator.userAgent.includes('Macintosh')
const terminalsAvailable = available && !navigator.userAgent.includes('Windows')
const TerminalPane = lazy(() => import('./TerminalPane'))
const initialWorkspace: Omit<Workspace, 'permissionMode'> = { projects: [], projectGroups: [], accounts: [], chats: [] }
type WorkView = 'chat' | 'editor' | { terminalId: number }
type TerminalTab = { id: number; projectId: string; number: number; run?: QuickCommand; finished?: boolean }
type MenuScreen = { type: 'accounts' | 'usage' | 'standalone-archives' }
  | { type: 'project'; projectId: string } | { type: 'project-group'; groupId: string | null }
type MenuEntry = { key: number; screen: MenuScreen; opener: HTMLElement | null; projectsOverlay: boolean }
type Scope = string | null | undefined
const standaloneLabel = 'Standalone chats'
const terminalLabel = (tab: TerminalTab) => tab.run?.name ?? (tab.number === 1 ? 'Terminal' : `Terminal ${tab.number}`)

export default function App() {
  const [workspace, updateWorkspace] = useState(initialWorkspace)
  const [scope, setScope] = useState<Scope>(undefined)
  const [standalonePath, setStandalonePath] = useState('')
  const [standaloneExpanded, setStandaloneExpanded] = useState(() => localStorage.getItem('kraiven-standalone-expanded') !== 'false')
  const [standalonePage, setStandalonePage] = useState(0)
  const [chatId, setChatId] = useState('')
  const [profileChoice, setProfileChoice] = useState('')
  const [modelChoices, setModelChoices] = useState<Record<string, ModelSettings>>({})
  const [permissionMode, setPermissionMode] = useState<PermissionMode>('ask')
  const [changingPermissions, setChangingPermissions] = useState(false)
  const [workView, setWorkView] = useState<WorkView>('chat')
  const [terminals, setTerminals] = useState<TerminalTab[]>([])
  const [terminalFocus, setTerminalFocus] = useState(0)
  const nextTerminalId = useRef(0)
  const closingTerminals = useRef(new Set<number>())
  const [menuStack, setMenuStack] = useState<MenuEntry[]>([])
  const menuCounter = useRef(0)
  const [inspector, setInspector] = useState(() => window.innerWidth > 1000)
  const [inspectorTab, setInspectorTab] = useState<'files' | 'changes'>('files')
  const [showProjects, setShowProjects] = useState(() => window.innerWidth > 820)
  const [threads, setThreads] = useState<Record<string, Thread>>({})
  const [statuses, setStatuses] = useState<Record<string, ProfileStatus>>({})
  const [modelCatalog, setModelCatalog] = useState<Record<string, Model[]>>({})
  const [activeLogin, setActiveLogin] = useState<string | null>(null)
  const [pendingProfile, setPendingProfile] = useState<string | null>(null)
  const [pendingChat, setPendingChat] = useState<string | null>(null)
  const [inputs, setInputs] = useState<Record<string, string>>({})
  const [skillChoices, setSkillChoices] = useState<Record<string, Record<string, string>>>({})
  const [collaborationModes, setCollaborationModes] = useState<Record<string, 'plan' | 'default'>>({})
  const [historyRetry, setHistoryRetry] = useState(0)
  const [historyErrors, setHistoryErrors] = useState<Record<string, string>>({})
  const [error, setError] = useState('')
  const [changes, setChanges] = useState<Changes | null>(null)
  const [collapsedGroups, setCollapsedGroups] = useState<string[]>(() => {
    try {
      const saved: unknown = JSON.parse(localStorage.getItem('kraiven-collapsed-project-folders') ?? '[]')
      return Array.isArray(saved) ? saved.filter(id => typeof id === 'string') : []
    } catch { return [] }
  })
  const [activeChatPage, setActiveChatPage] = useState(0)
  const [renamingChat, setRenamingChat] = useState<{ id: string; title: string } | null>(null)
  const [copyNotice, setCopyNotice] = useState(false)
  const context = useContextMenu()
  const [gitError, setGitError] = useState('')
  const [revision, setRevision] = useState(0)
  const [usageRevision, setUsageRevision] = useState(0)
  const [drafts, setDrafts] = useState<Record<string, Draft>>({})
  const [editingKey, setEditingKey] = useState('')
  const [editorPosition, setEditorPosition] = useState<FilePosition>()
  const [fileOpenError, setFileOpenError] = useState<{ projectId: string | null; path: string; message: string }>()
  const [openingExternalFile, setOpeningExternalFile] = useState(false)
  const [savingKey, setSavingKey] = useState('')
  const [editorError, setEditorError] = useState('')
  const [ready, setReady] = useState(!available)
  const [width, setWidth] = useState(() => window.innerWidth)
  const projectsWidth = usePanelWidth('projects')
  const inspectorWidth = usePanelWidth('inspector')
  const closingFile = useRef(false)
  const openingFiles = useRef(new Set<{ key: string }>())
  const trashingFile = useRef<(key: string) => boolean>(null)
  const currentEditingKey = useRef(editingKey)
  const accountRefresh = useRef<Record<string, number>>({})
  const dirtyRef = useRef(false)
  const currentWorkspace = useRef(scope)
  const projectsToggle = useRef<HTMLButtonElement>(null)
  const inspectorToggle = useRef<HTMLButtonElement>(null)
  const projectsPanel = useRef<HTMLElement>(null)
  const content = useRef<HTMLElement>(null)
  const activeMenu = menuStack.at(-1)
  const screen = activeMenu?.screen
  const view = screen?.type ?? (typeof workView === 'string' ? workView : 'terminal')
  const terminalId = typeof workView === 'object' ? workView.terminalId : undefined
  const projectsOverlay = showProjects && width <= 820
  const inspectorVisible = inspector && !activeMenu
  const inspectorOverlay = inspectorVisible && (width <= 620 || (showProjects && width <= 940))
  const overlay = projectsOverlay || inspectorOverlay
  const panels = panelSizes(width, showProjects && !projectsOverlay, inspectorVisible && !inspectorOverlay,
    projectsWidth.preferred, inspectorWidth.preferred)
  const panelStyle = {
    '--side-width': `${panels.projects.width}px`,
    '--inspector-width': `${panels.inspector.width}px`,
  } as CSSProperties
  const standalone = scope === null
  const scopeKey = standalone ? 'standalone' : scope ?? ''
  const projects = workspace.projects.filter(entry => !entry.archived)
  const project = projects.find(entry => entry.id === scope)
  const projectTerminals = terminals.filter(tab => tab.projectId === project?.id)
  const activeTerminal = projectTerminals.find(tab => tab.id === terminalId)
  const parentGroup = workspace.projectGroups.find(group => group.id === project?.groupId)
  const settingsProject = screen?.type === 'project' ? projects.find(entry => entry.id === screen.projectId) : undefined
  const settingsParent = workspace.projectGroups.find(group => group.id === settingsProject?.groupId)
  const groupSettingsId = screen?.type === 'project-group' ? screen.groupId : null
  const groupSettings = workspace.projectGroups.find(group => group.id === groupSettingsId)
  const folder: WorkspaceFolder | undefined = project ?? (standalone && standalonePath
    ? { id: null, name: standaloneLabel, path: standalonePath } : undefined)
  const folderId = folder?.id
  const chat = workspace.chats.find(entry => entry.id === chatId)
  const { unread, recordCompletion } = useChatActivity(view === 'chat' && !overlay ? chatId : '')
  const thread = threads[chatId] ?? emptyThread
  const draft = drafts[editingKey]
  const workspaceProfileId = workspace.accounts.find(entry => statuses[entry.id]?.account)?.id || workspace.accounts[0]?.id || ''
  const defaultProfileId = effectiveProjectAccount(project, parentGroup) ?? workspaceProfileId
  const profileId = chat?.accountId || profileChoice || defaultProfileId
  const catalogProfileId = screen?.type === 'project-group' ? groupSettings?.defaultAccount ?? workspaceProfileId
    : settingsProject ? effectiveProjectAccount(settingsProject, settingsParent) ?? workspaceProfileId : profileId
  const catalogOnline = !!statuses[catalogProfileId]?.account
  const profile = workspace.accounts.find(entry => entry.id === profileId)
  const online = !!statuses[profileId]?.account
  const draftModelKey = `draft:${scopeKey}:${profileId}`
  const modelKey = chat?.id ?? draftModelKey
  const modelSettings = modelChoices[modelKey] ?? (chat ? {
    model: chat.model, effort: chat.effort ?? null, serviceTier: chat.serviceTier ?? null,
  } : projectModelSettings(project, parentGroup, modelCatalog[profileId]))
  const inputKey = chatId || `new-${scopeKey}`
  const input = inputs[inputKey] ?? ''
  const skillKey = JSON.stringify([inputKey, profileId])
  const collaborationMode = collaborationModes[inputKey]
  const activeProfile = profile ? statuses[profile.id]?.account : null

  currentWorkspace.current = scope
  currentEditingKey.current = editingKey
  dirtyRef.current = Object.values(drafts).some(isDirty)

  const report = useCallback((value: unknown) => setError(errorMessage(value)), [])
  const attachments = useChatAttachments(inputKey, report)
  const savedContext = useMemo(() => chatId ? previousContext(chatId) : null, [chatId])
  const selectedModel = resolveModel(modelCatalog[profileId] ?? [], modelSettings.model)
  const supportsImages = selectedModel?.inputModalities?.includes('image') ?? true
  const refresh = useCallback(() => setRevision(value => value + 1), [])
  const recordChatCompletion = useEffectEvent(recordCompletion)
  useEffect(() => {
    if (!copyNotice) return
    const timeout = window.setTimeout(() => setCopyNotice(false), 2000)
    return () => window.clearTimeout(timeout)
  }, [copyNotice])

  async function copyText(value: string) {
    try {
      await navigator.clipboard.writeText(value)
      setCopyNotice(true)
    } catch (error) { report(error) }
  }
  const refreshProfile = useCallback(async (id: string) => {
    const sequence = (accountRefresh.current[id] ?? 0) + 1
    accountRefresh.current[id] = sequence
    const latest = () => accountRefresh.current[id] === sequence
    let account: Account | null = null
    setStatuses(old => ({ ...old, [id]: { ...(old[id] ?? { account: null, error: '', quota: null }), loading: true } }))
    try {
      account = await codex<Account | null>({ type: 'account', accountId: id })
      if (!latest()) return
      const connected = account
      setStatuses(old => ({ ...old, [id]: {
        account: connected, quota: connected ? old[id]?.quota ?? null : null, error: '', loading: !!connected,
      } }))
      if (!connected) return
      const quota = await codex<Quota>({ type: 'quota', accountId: id })
      if (latest()) setStatuses(old => ({ ...old, [id]: { account: connected, quota, error: '', loading: false } }))
    } catch (value) {
      if (latest()) setStatuses(old => ({ ...old, [id]: {
        account, quota: account ? old[id]?.quota ?? null : null, error: errorMessage(value), loading: false,
      } }))
    }
  }, [])

  useEffect(() => {
    if (!available) return
    const unsubscribe = onCodex(event => {
      const { method, accountId, params } = event
      if (method === 'account/login/completed') {
        setActiveLogin(current => current === accountId ? null : current)
        if (!params?.success) {
          if (typeof params?.error === 'string') report(params.error)
          return
        }
        void refreshProfile(accountId)
        void getWorkspace().then(updateWorkspace, report)
      } else if (method === 'account/updated') {
        void refreshProfile(accountId)
      } else if (method === 'account/rateLimits/updated' && params) {
        const quota = params as unknown as Quota
        if (quota.rateLimits) setStatuses(old => {
          const status = old[accountId]
          if (!status?.account) return old
          const incoming = quota.rateLimits
          const key = incoming.limitId ?? 'codex'
          const previous = status.quota?.rateLimitsByLimitId?.[key]
            ?? (status.quota?.rateLimits.limitId === incoming.limitId ? status.quota?.rateLimits : undefined)
          const data = {
            ...incoming,
            limitName: incoming.limitName ?? previous?.limitName ?? null,
            primary: incoming.primary ?? previous?.primary ?? null,
            secondary: incoming.secondary ?? previous?.secondary ?? null,
          }
          return { ...old, [accountId]: { ...status, quota: {
            rateLimits: status.quota?.rateLimits.limitId === incoming.limitId ? data : status.quota?.rateLimits ?? data,
            rateLimitsByLimitId: { ...status.quota?.rateLimitsByLimitId, [key]: data },
          } } }
        })
      } else if (method === 'connection/closed') {
        accountRefresh.current[accountId] = (accountRefresh.current[accountId] ?? 0) + 1
        setActiveLogin(current => current === accountId ? null : current)
        setStatuses(old => ({ ...old, [accountId]: { account: null, quota: null, loading: false, error: 'Codex disconnected.' } }))
        void getWorkspace().then(data => {
          const ids = data.chats.filter(item => item.accountId === accountId).map(item => item.id)
          setThreads(old => {
            const next = { ...old }
            ids.forEach(id => {
              const thread = next[id]
              if (thread?.turnId || thread?.approvals.length) next[id] = disconnectThread(thread, Date.now())
            })
            return next
          })
        }, report)
      }

      if (method === 'thread/tokenUsage/updated' && params?.threadId) {
        const id = params.threadId
        const contextUsage = reportedContext(params.tokenUsage)
        if (contextUsage) {
          rememberContext(id, contextUsage)
          setThreads(old => ({ ...old, [id]: { ...(old[id] ?? emptyThread), contextUsage } }))
        }
        return
      }
      if (method === 'turn/completed') setUsageRevision(value => value + 1)
      if (method === 'turn/completed' || (method === 'item/completed' && params?.item?.type === 'fileChange')) refresh()
      if (params?.threadId) {
        const id = params.threadId
        setThreads(old => ({ ...old, [id]: receive(old[id] ?? emptyThread, event) }))
        if (method === 'turn/completed' && params.turn) recordChatCompletion(id, params.turn)
      } else if (method === 'serverRequest/resolved' && params?.requestId !== undefined) {
        const resolved = params.requestId
        setThreads(old => Object.fromEntries(Object.entries(old).map(([id, state]) => [id, {
          ...state,
          approvals: state.approvals.filter(approval => approval.accountId !== accountId || approval.requestId !== resolved),
        }])))
      }
    })
    void unsubscribe.catch(report)
    getWorkspace().then(data => {
      updateWorkspace(data)
      setPermissionMode(data.permissionMode)
      const remembered = localStorage.getItem('kraiven-project')
      const visible = data.projects.filter(item => !item.archived)
      if (currentWorkspace.current === undefined) {
        setScope(remembered === 'standalone' ? null : visible.find(item => item.id === remembered)?.id ?? visible[0]?.id)
      }
      data.accounts.forEach(entry => void refreshProfile(entry.id))
    }, report).finally(() => setReady(true))
    return () => { void unsubscribe.then(unlisten => unlisten(), () => undefined) }
  }, [refresh, refreshProfile, report])

  useEffect(() => {
    if (!available) return
    const window = getCurrentWindow()
    const unlisten = window.onCloseRequested(async event => {
      if (!dirtyRef.current) return
      event.preventDefault()
      try {
        if (await ask('Some files have unsaved changes. Close Kraiven?', {
          title: 'Unsaved changes', kind: 'warning', okLabel: 'Close Without Saving', cancelLabel: 'Cancel',
        })) {
          await window.destroy()
        }
      } catch (value) { report(value) }
    })
    void unlisten.catch(report)
    return () => { void unlisten.then(dispose => dispose(), () => undefined) }
  }, [report])

  useEffect(() => {
    if (scopeKey) localStorage.setItem('kraiven-project', scopeKey)
  }, [scopeKey])

  useEffect(() => {
    localStorage.setItem('kraiven-standalone-expanded', String(standaloneExpanded))
  }, [standaloneExpanded])

  useEffect(() => {
    localStorage.setItem('kraiven-collapsed-project-folders', JSON.stringify(collapsedGroups))
  }, [collapsedGroups])

  useEffect(() => {
    if ((!standalone && view !== 'standalone-archives') || standalonePath) return
    let current = true
    getStandaloneFolder().then(path => { if (current) setStandalonePath(path) }, value => { if (current) report(value) })
    return () => { current = false }
  }, [standalone, standalonePath, view, report])

  useEffect(() => {
    if (folderId === undefined) return
    let current = true
    gitChanges(folderId).then(value => {
      if (current) { setChanges(value); setGitError('') }
    }, value => {
      if (current) { setChanges(null); setGitError(errorMessage(value)) }
    })
    return () => { current = false }
  }, [folderId, revision])

  const historyLoaded = !!threads[chatId]?.loaded
  useEffect(() => {
    if (!chatId || historyLoaded) return
    let current = true
    codex<History>({ type: 'readChat', chatId }).then(history => {
      if (current) {
        setThreads(old => ({ ...old, [chatId]: hydrate(old[chatId] ?? emptyThread, history) }))
        setHistoryErrors(old => ({ ...old, [chatId]: '' }))
      }
    }, value => {
      if (current) setHistoryErrors(old => ({ ...old, [chatId]: errorMessage(value) }))
    })
    return () => { current = false }
  }, [chatId, historyLoaded, historyRetry])

  useEffect(() => {
    if (!catalogProfileId || !catalogOnline || modelCatalog[catalogProfileId]) return
    let current = true
    codex<{ data: Model[] }>({ type: 'models', accountId: catalogProfileId }).then(result => {
      if (current) setModelCatalog(old => ({ ...old, [catalogProfileId]: result.data }))
    }, value => { if (current) report(value) })
    return () => { current = false }
  }, [catalogProfileId, catalogOnline, modelCatalog, report])

  useEffect(() => {
    let lastWidth = window.innerWidth
    const resize = () => {
      const newWidth = window.innerWidth
      if (lastWidth > 820 && newWidth <= 820) setShowProjects(false)
      setWidth(newWidth)
      lastWidth = newWidth
    }
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [])

  const closeInspector = useCallback(() => {
    setInspector(false)
    inspectorToggle.current?.focus()
  }, [])

  useEffect(() => {
    const panel = projectsOverlay ? projectsPanel.current
      : inspectorOverlay ? document.querySelector<HTMLElement>('.inspector') : null
    if (panel && !panel.contains(document.activeElement)) panel.focus()
  }, [inspectorOverlay, projectsOverlay])

  const escape = useEffectEvent((event: KeyboardEvent) => {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || event.repeat) return
    if (!overlay && !activeMenu) return
    event.preventDefault()
    if (projectsOverlay) {
      setShowProjects(false)
      projectsToggle.current?.focus()
    } else if (inspectorOverlay) closeInspector()
    else closeMenu()
  })

  useEffect(() => {
    window.addEventListener('keydown', escape)
    return () => window.removeEventListener('keydown', escape)
  }, [])

  function leaveProjects() {
    if (projectsOverlay) {
      setShowProjects(false)
      requestAnimationFrame(() => content.current?.focus())
    }
  }

  function openMenu(screen: MenuScreen) {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null
    const entry = { key: ++menuCounter.current, screen, opener, projectsOverlay }
    setMenuStack(stack => [...stack, entry])
    if (projectsOverlay) setShowProjects(false)
    requestAnimationFrame(() => {
      if (!content.current?.contains(document.activeElement)) content.current?.focus()
    })
  }

  function closeMenu() {
    if (!activeMenu) return
    setMenuStack(stack => stack.slice(0, -1))
    const restoreSidebar = activeMenu.projectsOverlay && width <= 820
    if (restoreSidebar) setShowProjects(true)
    requestAnimationFrame(() => {
      const { opener } = activeMenu
      if (opener?.isConnected && opener.getClientRects().length && !opener.closest('[inert]')) {
        opener.focus({ preventScroll: true })
      } else if (!restoreSidebar) content.current?.focus({ preventScroll: true })
    })
  }

  function openAccounts() {
    if (screen?.type === 'accounts') closeMenu()
    else openMenu({ type: 'accounts' })
  }

  function switchWorkspace(id: Scope) {
    if (id !== scope) {
      setRenamingChat(null)
      setActiveChatPage(0)
      setChanges(null)
      setGitError('')
      setEditingKey('')
      setChatId('')
      setProfileChoice('')
    }
    setScope(id)
    setWorkView('chat')
    setMenuStack([])
    leaveProjects()
  }

  function newChat() {
    leaveProjects()
    setChatId('')
    if (project) setProfileChoice('')
    if (standalone) setStandalonePage(0)
    else setActiveChatPage(0)
    setModelChoices(old => Object.fromEntries(Object.entries(old).filter(([key]) => key !== draftModelKey)))
    setWorkView('chat')
    setMenuStack([])
  }

  function newStandaloneChat() {
    setStandaloneExpanded(true)
    setStandalonePage(0)
    if (standalone) newChat()
    else switchWorkspace(null)
  }

  function openStandaloneArchives() {
    if (screen?.type !== 'standalone-archives') openMenu({ type: 'standalone-archives' })
    else leaveProjects()
  }

  function openProjectSettings(item: Project) {
    if (screen?.type !== 'project' || screen.projectId !== item.id) openMenu({ type: 'project', projectId: item.id })
    else leaveProjects()
  }

  function openGroupSettings(id: string | null) {
    if (screen?.type !== 'project-group' || screen.groupId !== id) openMenu({ type: 'project-group', groupId: id })
    else leaveProjects()
  }

  function expandGroup(id: string) {
    setCollapsedGroups(old => old.filter(groupId => groupId !== id))
  }

  async function changeProjectGroup(item: Project, groupId: string | null) {
    try {
      const saved = await moveProject(item.id, groupId)
      updateWorkspace(old => ({
        ...old,
        projects: old.projects.map(project => project.id === saved.id ? { ...project, groupId: saved.groupId } : project),
      }))
      if (groupId) expandGroup(groupId)
    } catch (value) { report(value) }
  }

  async function saveGroupName(menuKey: number, groupId: string | null, name: string) {
    if (groupId) {
      const saved = await renameProjectGroup(groupId, name)
      updateWorkspace(old => ({
        ...old,
        projectGroups: old.projectGroups.map(group => group.id === saved.id ? { ...group, name: saved.name } : group),
      }))
    } else {
      const created = await createProjectGroup(name)
      updateWorkspace(old => ({ ...old, projectGroups: [...old.projectGroups, created] }))
      setMenuStack(stack => stack.map(entry => entry.key === menuKey
        ? { ...entry, screen: { type: 'project-group', groupId: created.id } } : entry))
    }
  }

  async function removeGroup(group: ProjectGroup) {
    await removeProjectGroup(group.id)
    updateWorkspace(old => ({
      ...old,
      projectGroups: old.projectGroups.filter(entry => entry.id !== group.id),
      projects: old.projects.map(item => item.groupId === group.id ? { ...item, groupId: null } : item),
    }))
    expandGroup(group.id)
    setMenuStack(stack => stack.filter(entry => entry.screen.type !== 'project-group' || entry.screen.groupId !== group.id))
  }

  function openChat(chat: Chat) {
    if (chat.projectId !== scope) switchWorkspace(chat.projectId)
    setChatId(chat.id)
    setWorkView('chat')
    setMenuStack([])
    leaveProjects()
  }

  function busy(chat: Chat) {
    return pendingChat === chat.id || !!threads[chat.id]?.turnId || !!threads[chat.id]?.approvals.length
  }

  function projectBusy(item: Project) {
    return pendingChat === `new-${item.id}` || workspace.chats.some(chat => chat.projectId === item.id && busy(chat))
  }

  async function removeProject(item: Project) {
    try {
      await archiveProject(item.id)
      const data = await getWorkspace()
      updateWorkspace(data)
      setTerminals(old => old.filter(tab => tab.projectId !== item.id))
      if (currentWorkspace.current === item.id) switchWorkspace(data.projects.find(project => !project.archived)?.id)
      else setMenuStack(stack => stack.filter(entry => entry.screen.type !== 'project' || entry.screen.projectId !== item.id))
    } catch (value) { report(value) }
  }

  async function saveChat(entry: Chat, change: { title?: string; archived?: boolean }) {
    try {
      const updated = await updateChat(entry.id, change)
      updateWorkspace(old => ({
        ...old,
        chats: old.chats.map(chat => chat.id === entry.id ? {
          ...chat,
          title: change.title === undefined ? chat.title : updated.title,
          archived: change.archived === undefined ? chat.archived : updated.archived,
        } : chat),
      }))
      setRenamingChat(current => current?.id === entry.id ? null : current)
      if (change.archived === false && currentWorkspace.current === entry.projectId) {
        const active = workspace.chats.filter(chat => chat.projectId === entry.projectId && (!chat.archived || chat.id === entry.id)).reverse()
        const index = active.findIndex(chat => chat.id === entry.id)
        if (index >= 0) {
          const setPage = entry.projectId === null ? setStandalonePage : setActiveChatPage
          setPage(Math.floor(index / chatsPerPage))
        }
      }
      return true
    } catch (value) { report(value); return false }
  }

  function newTerminal(item: Project, run?: QuickCommand) {
    const activeRun = run && terminals.find(tab => tab.projectId === item.id && tab.run?.id === run.id && !tab.finished)
    if (activeRun) {
      setWorkView({ terminalId: activeRun.id })
      setTerminalFocus(value => value + 1)
      return
    }
    const id = ++nextTerminalId.current
    setTerminals(old => {
      const number = run ? 0 : Math.max(0, ...old.filter(tab => tab.projectId === item.id).map(tab => tab.number)) + 1
      return [...old, { id, projectId: item.id, number, run }]
    })
    if (item.id !== scope) switchWorkspace(item.id)
    if (projectsOverlay) setShowProjects(false)
    if (inspectorOverlay) setInspector(false)
    setMenuStack([])
    setWorkView({ terminalId: id })
  }

  async function closeTerminalTab(id: number) {
    const tab = terminals.find(item => item.id === id)
    if (!tab || closingTerminals.current.has(id)) return
    if (tab.run && !tab.finished) {
      closingTerminals.current.add(id)
      try {
        if (!await ask(`Stop “${tab.run.name}” and close its terminal?`, {
          title: 'Close terminal', kind: 'warning', okLabel: 'Stop and close',
        })) return
      } catch (value) {
        report(value)
        return
      } finally {
        closingTerminals.current.delete(id)
      }
    }
    setTerminals(old => old.filter(tab => tab.id !== id))
    setWorkView(current => {
      if (typeof current === 'string' || current.terminalId !== id) return current
      const remaining = projectTerminals.filter(tab => tab.id !== id)
      const next = remaining.at(-1)
      return next ? { terminalId: next.id } : draft ? 'editor' : 'chat'
    })
  }

  function projectMenu(item: Project): MenuItem[] {
    return [
      { label: 'New chat', icon: Plus, run: () => item.id === scope ? newChat() : switchWorkspace(item.id) },
      ...(terminalsAvailable ? [{ label: 'New terminal', icon: SquareTerminal, run: () => newTerminal(item) }] : []),
      { label: 'Project settings', icon: SlidersHorizontal, run: () => openProjectSettings(item) },
      { label: 'Reveal in Finder', icon: FolderOpen, divider: true, run: () => void revealProjectItem(item.id).catch(report) },
      { label: 'Copy project path', icon: Copy, run: () => void copyText(item.path) },
      { label: 'Remove from projects', icon: Archive, divider: true, disabled: projectBusy(item), run: () => void removeProject(item) },
    ]
  }

  function chatMenu(entry: Chat): MenuItem[] {
    return [
      { label: 'Open chat', icon: MessageSquare, run: () => openChat(entry) },
      { label: 'Rename chat…', icon: Pencil, run: () => {
        if (entry.archived && entry.projectId === null && view !== 'standalone-archives') openStandaloneArchives()
        else if (entry.archived && entry.projectId !== null && settingsProject?.id !== entry.projectId) {
          const owner = projects.find(item => item.id === entry.projectId)
          if (owner) openProjectSettings(owner)
        }
        if (!entry.archived) {
          if (inspectorOverlay) setInspector(false)
          setShowProjects(true)
        }
        setRenamingChat({ id: entry.id, title: entry.title })
      } },
      { label: 'Copy chat ID', icon: Copy, run: () => void copyText(entry.id) },
      entry.archived
        ? { label: 'Restore chat', icon: ArchiveRestore, divider: true, run: () => void saveChat(entry, { archived: false }) }
        : { label: 'Archive chat', icon: Archive, divider: true, disabled: busy(entry), run: () => void saveChat(entry, { archived: true }) },
    ]
  }

  function renderChatRow(entry: Chat) {
    const activity = chatActivity(threads[entry.id], pendingChat === entry.id, unread.has(entry.id))
    return renamingChat?.id === entry.id ? <form key={entry.id} className="chat-rename" onSubmit={event => {
      event.preventDefault()
      const title = renamingChat.title.trim()
      if (title && title !== entry.title) void saveChat(entry, { title })
      else setRenamingChat(null)
    }}>
      <input value={renamingChat.title} maxLength={100} autoFocus aria-label="Chat name"
        onFocus={event => event.currentTarget.select()}
        onChange={event => setRenamingChat({ id: entry.id, title: event.target.value })}
        onKeyDown={event => {
          if (event.key === 'Escape') {
            event.stopPropagation()
            setRenamingChat(null)
          }
        }}/>
      <button type="submit" className="icon-btn" title="Save chat name" aria-label="Save chat name"
        disabled={!renamingChat.title.trim()}><Check size={15}/></button>
    </form> : <button key={entry.id} className={`chat-row ${activity ?? ''} ${chatId === entry.id && view === 'chat' ? 'selected' : ''}`}
      title={entry.title} aria-current={chatId === entry.id && view === 'chat' ? 'true' : undefined}
      {...context.bind(`Options for ${entry.title}`, () => chatMenu(entry))}
      onClick={() => openChat(entry)}>
      <MessageSquare size={14}/><span>{entry.title}</span>
      {activity && <ChatActivityIcon activity={activity}/>}
    </button>
  }

  async function pickProject(groupId: string | null = null) {
    if (!available) { report('Open the Kraiven desktop app to select a folder.'); return }
    try {
      const path = await chooseFolder()
      if (typeof path !== 'string') return
      const next = await addProject(path, groupId)
      updateWorkspace(old => ({
        ...old,
        projects: old.projects.some(item => item.id === next.id)
          ? old.projects.map(item => item.id === next.id ? next : item)
          : [...old.projects, next],
      }))
      if (next.groupId) expandGroup(next.groupId)
      switchWorkspace(next.id)
    } catch (value) { report(value) }
  }

  async function operateProfile(id: string, operation: ProfileOperation) {
    if (operation === 'refresh') { await refreshProfile(id); return }
    setPendingProfile(id)
    if (operation === 'login') setActiveLogin(id)
    try {
      await codex({ type: operation, accountId: id })
      if (operation === 'cancelLogin') setActiveLogin(null)
      if (operation === 'removeProfile') {
        updateWorkspace(await getWorkspace())
        if (profileChoice === id) setProfileChoice('')
      }
      if (operation === 'logout') {
        accountRefresh.current[id] = (accountRefresh.current[id] ?? 0) + 1
        setStatuses(old => ({ ...old, [id]: { account: null, quota: null, error: '', loading: false } }))
        setModelCatalog(old => Object.fromEntries(Object.entries(old).filter(([key]) => key !== id)))
      }
    } catch (value) {
      if (operation === 'login') setActiveLogin(null)
      report(value)
    } finally { setPendingProfile(null) }
  }

  async function createProfile(label: string) {
    try {
      const entry = await codex<Profile>({ type: 'addProfile', label })
      updateWorkspace(await getWorkspace())
      await operateProfile(entry.id, 'login')
      return true
    } catch (value) { report(value); return false }
  }

  async function choosePermissions(mode: PermissionMode) {
    if (!ready || changingPermissions || mode === permissionMode) return
    setChangingPermissions(true)
    try {
      if (mode === 'full' && !await ask(
        'Full access lets Codex run commands and modify files outside the project without asking. Enable it for all chats?',
        { title: 'Enable full access?', kind: 'warning', okLabel: 'Enable Full Access', cancelLabel: 'Cancel' },
      )) return
      await savePermissionMode(mode)
      setPermissionMode(mode)
    } catch (value) { report(value) }
    finally { setChangingPermissions(false) }
  }

  function changeInput(text: string, skill?: Skill) {
    setInputs(old => ({ ...old, [inputKey]: text }))
    const names = new Set(mentionedSkills(text))
    setSkillChoices(old => {
      const current = old[skillKey]
      if (!current && !skill) return old
      const next = Object.fromEntries(Object.entries(current ?? {}).filter(([name]) => names.has(name)))
      if (skill) next[skill.name] = skill.path
      return { ...old, [skillKey]: next }
    })
  }

  async function startChat(targetProject: string | null, title: string) {
    const started = await codex<Chat>({
      type: 'startChat', accountId: profileId, projectId: targetProject, text: title, model: modelSettings.model,
    })
    setModelChoices(old => ({ ...old, [started.id]: { ...modelSettings, model: started.model } }))
    updateWorkspace(old => ({ ...old, chats: [...old.chats, started] }))
    setThreads(old => ({ ...old, [started.id]: { ...emptyThread, loaded: true } }))
    if (collaborationMode) {
      setCollaborationModes(old => {
        const next = { ...old, [started.id]: collaborationMode }
        delete next[inputKey]
        return next
      })
    }
    if (currentWorkspace.current === targetProject) {
      if (targetProject === null) setStandalonePage(0)
      else setActiveChatPage(0)
      setChatId(started.id)
    }
    return started
  }

  async function runSlashCommand(command: NonNullable<ReturnType<typeof slashCommand>>) {
    if (!folder || pendingChat || changingPermissions || thread.turnId || chat?.archived) return
    if (attachments.items.length || attachments.reading) {
      report('Remove the attached images before running a slash command.')
      return
    }
    const { name, argument } = command
    if (argument && name !== 'review' && name !== 'rename') {
      report(`/${name} takes no arguments.`)
      return
    }
    if (name === 'model' || name === 'skills') {
      report(online ? 'The model catalog is unavailable. Try again once it has loaded.'
        : 'Connect a Codex account to use this command.')
      return
    }
    if (name === 'new') {
      changeInput('')
      setCollaborationModes(old => {
        const next = { ...old }
        delete next[`new-${scopeKey}`]
        return next
      })
      newChat()
      return
    }
    if (name === 'rename') {
      if (!chat || !argument) { report('Use /rename followed by a new name in an existing chat.'); return }
      if (await saveChat(chat, { title: argument })) changeInput('')
      return
    }
    if (!online) { report('Connect a Codex account to use this command.'); return }
    if (name === 'plan') {
      setCollaborationModes(old => ({ ...old, [inputKey]: old[inputKey] === 'plan' ? 'default' : 'plan' }))
      changeInput('')
      return
    }
    if (!chat && name !== 'review') { report(`/${name} requires an existing chat.`); return }
    if (chat && !thread.loaded) { report('Load the chat before running commands.'); return }

    setPendingChat(inputKey)
    let active = chat
    try {
      active ??= await startChat(folder.id, 'Code review')
      const id = active.id
      const result = await codex<{ chat?: Chat; turn?: Turn }>({
        type: 'threadCommand', chatId: id, command: name, argument, settings: modelSettings,
      })
      setInputs(old => old[inputKey] === input ? { ...old, [inputKey]: '' } : old)
      if (result.turn) {
        const turn = result.turn
        setThreads(old => ({ ...old, [id]: startTurn(old[id] ?? emptyThread, turn, Date.now()) }))
      }
      if (result.chat) {
        const fork = result.chat
        updateWorkspace(old => ({ ...old, chats: [...old.chats, fork] }))
        if (currentWorkspace.current === fork.projectId) {
          if (fork.projectId === null) setStandalonePage(0)
          else setActiveChatPage(0)
          openChat(fork)
        }
      }
    } catch (value) {
      if (active && !chat) {
        const id = active.id
        setInputs(old => ({ ...old, [inputKey]: '', [id]: old[id] || (argument ? `/review ${argument}` : '/review') }))
      }
      report(value)
    } finally { setPendingChat(null) }
  }

  async function send(value: string) {
    const command = slashCommand(value)
    if (command) { await runSlashCommand(command); return }
    const images = attachments.items
    const text = value.trim()
    if (!folder || !online || changingPermissions || (!text && !images.length) || pendingChat || thread.turnId || chat?.archived
      || (chat && !thread.loaded) || attachments.reading || (images.length > 0 && !supportsImages)) return
    const skills = mentionedSkills(text).map(name => ({ name, path: skillChoices[skillKey]?.[name] }))
    const targetProject = folder.id
    setPendingChat(inputKey)
    let active = chat
    const clientId = crypto.randomUUID()
    try {
      active ??= await startChat(targetProject, text)
      const id = active.id
      setInputs(old => ({ ...old, [inputKey]: '', [id]: '' }))
      attachments.clear(inputKey)
      setThreads(old => ({ ...old, [id]: queueMessage(old[id] ?? emptyThread, clientId, text,
        images.map(image => ({ type: 'image', url: image.url, name: image.name }))) }))
      const response = await codex<{ turn: Turn; chat?: Chat }>({
        type: 'send', chatId: id, text, clientId, images: images.map(image => image.url), skills, collaborationMode,
        settings: modelChoices[modelKey] ?? (!chat && (modelSettings.model || modelSettings.effort) ? modelSettings : undefined),
      })
      setSkillChoices(old => {
        const next = { ...old }
        delete next[skillKey]
        return next
      })
      setThreads(old => {
        const state = old[id] ?? emptyThread
        if (!response.turn || state.turnId === response.turn.id || !state.queued) return old
        return { ...old, [id]: startTurn(state, response.turn, Date.now()) }
      })
      const saved = response.chat
      if (saved) {
        updateWorkspace(old => ({
          ...old,
          chats: old.chats.map(item => item.id === id
            ? { ...item, model: saved.model, effort: saved.effort, serviceTier: saved.serviceTier }
            : item),
        }))
        setModelChoices(old => {
          const next = { ...old }
          delete next[id]
          return next
        })
      }
    } catch (value) {
      if (active) {
        const id = active.id
        setInputs(old => ({ ...old, [id]: old[id] || text }))
        if (!chat && skillChoices[skillKey]) {
          setSkillChoices(old => ({ ...old, [JSON.stringify([id, profileId])]: old[skillKey] }))
        }
        attachments.restore(id, images)
        setThreads(old => ({ ...old, [id]: failSend(old[id] ?? emptyThread, clientId, errorMessage(value)) }))
      } else report(value)
    } finally { setPendingChat(null) }
  }

  async function respond(event: CodexEvent, accepted: boolean, answers?: Record<string, { answers: string[] }>) {
    if (event.requestId === null || !event.params?.threadId) return
    const id = event.params.threadId
    const requestId = event.requestId
    try {
      await codex({ type: 'approve', accountId: event.accountId, requestId, accepted, answers })
      setThreads(old => ({ ...old, [id]: resolveApproval(old[id] ?? emptyThread, requestId) }))
    } catch (value) { report(value) }
  }

  const openFile = useCallback(async (path: string, position?: FilePosition, reload = false) => {
    if (folderId === undefined) return
    const id = folderId
    const key = `${scopeKey}:${path}`
    if (trashingFile.current?.(key)) return
    const request = { key }
    openingFiles.current.add(request)
    setFileOpenError(undefined)
    setEditorError('')
    try {
      if (reload && drafts[key] && isDirty(drafts[key]) && !await ask('Discard your edits and reload the file?', {
        title: 'Unsaved changes', kind: 'warning', okLabel: 'Discard and Reload', cancelLabel: 'Cancel',
      })) return
      if (reload || !drafts[key]) {
        const file = await readFile(id, path)
        if (file.type === 'unsupported') {
          if (currentWorkspace.current === id) setFileOpenError({ projectId: id, path, message: file.message })
          return
        }
        setDrafts(old => ({ ...old, [key]: makeDraft(path, file.content) }))
      }
      if (currentWorkspace.current === id) {
        setEditorPosition(position && { ...position })
        setEditingKey(key)
        setWorkView('editor')
      }
    } catch (value) { report(value) }
    finally { openingFiles.current.delete(request) }
  }, [drafts, folderId, report, scopeKey])

  const openLink = useCallback((link: ChatLink) => {
    if (link.type === 'web') {
      void openWebLink(link.url).catch(report)
      return
    }
    if (folderId === undefined) return
    const path = link.path.replace(/^(?:\.\/)+/, '')
    const workspacePath = pathInProject(path, folder?.path)
    if (workspacePath) {
      void openFile(workspacePath, link.position)
    } else if (path.startsWith('/')) {
      setFileOpenError({ projectId: folderId, path, message: 'This file is outside the current workspace.' })
    } else {
      report('This link does not point to a file in the current workspace.')
    }
  }, [folderId, folder?.path, openFile, report])

  async function openWithDefaultApp() {
    if (!fileOpenError || openingExternalFile) return
    const { projectId, path } = fileOpenError
    setOpeningExternalFile(true)
    try {
      await openFileExternally(projectId, path)
      setFileOpenError(current => current === fileOpenError ? undefined : current)
    } catch (value) { report(value) }
    finally { setOpeningExternalFile(false) }
  }

  async function trashFile(path: string) {
    if (folderId === undefined || trashingFile.current) return false
    const key = `${scopeKey}:${path}`
    const affected = (candidate: string) => candidate === key || candidate.startsWith(key + '/')
    if (affected(savingKey) || [...openingFiles.current].some(request => affected(request.key))) {
      report('Wait for the file to finish opening or saving before moving it to the Trash.')
      return false
    }

    trashingFile.current = affected
    try {
      const unsaved = Object.entries(drafts).some(([key, draft]) => affected(key) && isDirty(draft))
      const warning = unsaved ? '\n\nUnsaved editor changes will be discarded.' : ''
      if (!await ask(`Move “${path}” to the Trash?${warning}`, {
        title: 'Move to Trash', kind: 'warning', okLabel: 'Move to Trash', cancelLabel: 'Cancel',
      })) return false

      await moveToTrash(folderId, path)
      setDrafts(current => Object.fromEntries(Object.entries(current).filter(([key]) => !affected(key))))
      setFileOpenError(current => current?.projectId === folderId && affected(`${scopeKey}:${current.path}`) ? undefined : current)
      if (affected(currentEditingKey.current)) {
        setEditingKey('')
        setWorkView(current => current === 'editor' ? 'chat' : current)
      }
      return true
    } catch (value) {
      report(value)
      return false
    } finally { trashingFile.current = null }
  }

  async function closeFile() {
    if (!draft || closingFile.current || savingKey === editingKey) return
    const key = editingKey
    closingFile.current = true
    try {
      if (isDirty(draft) && !await ask('Discard your changes and close this file?', {
        title: 'Unsaved changes', kind: 'warning', okLabel: 'Discard and Close', cancelLabel: 'Cancel',
      })) return
      setDrafts(old => {
        const next = { ...old }
        delete next[key]
        return next
      })
      if (currentEditingKey.current === key) {
        setEditingKey('')
        setWorkView(current => current === 'editor' ? 'chat' : current)
      }
    } catch (value) { report(value) }
    finally { closingFile.current = false }
  }

  const closeActiveTab = useEffectEvent(() => {
    if (view === 'terminal' && activeTerminal) void closeTerminalTab(activeTerminal.id)
    else if (view === 'editor' && draft) void closeFile()
    else if (view === 'chat' && chatId) {
      setChatId('')
      if (draft) setWorkView('editor')
    }
  })

  useEffect(() => {
    if (available) {
      const unlisten = onCloseTab(closeActiveTab)
      void unlisten.catch(report)
      return () => { void unlisten.then(dispose => dispose(), () => undefined) }
    }

    const shortcut = (event: KeyboardEvent) => {
      if (event.key.toLowerCase() !== 'w' || !event.metaKey || event.shiftKey || event.altKey || event.ctrlKey) return
      event.preventDefault()
      if (!event.repeat) closeActiveTab()
    }
    window.addEventListener('keydown', shortcut)
    return () => window.removeEventListener('keydown', shortcut)
  }, [report])

  async function writeFile() {
    if (!draft || savingKey || folderId === undefined || trashingFile.current?.(editingKey)) return
    const key = editingKey
    setEditorError('')
    setSavingKey(key)
    try {
      const content = draftContent(draft)
      await saveFile(folderId, draft.path, draft.original, content)
      setDrafts(old => ({ ...old, [key]: { ...old[key], original: content } }))
      refresh()
    } catch (value) { setEditorError(errorMessage(value)) }
    finally { setSavingKey('') }
  }

  const activeChats = paginateChats(workspace.chats.filter(item => item.projectId === scope && !item.archived).reverse(), activeChatPage)
  const standaloneChats = paginateChats(workspace.chats.filter(item => item.projectId === null && !item.archived).reverse(), standalonePage)
  function archivedChats(projectId: string | null) {
    return workspace.chats.filter(item => item.projectId === projectId && item.archived).reverse()
  }

  function renderMenu({ key, screen }: MenuEntry) {
    switch (screen.type) {
      case 'usage': return <Usage projects={workspace.projects} accounts={workspace.accounts} revision={usageRevision}/>
      case 'accounts': return <Accounts profiles={workspace.accounts} statuses={statuses} activeLogin={activeLogin} pending={pendingProfile}
        addProfile={createProfile} operate={(id, op) => void operateProfile(id, op)} usedProfiles={new Set(workspace.chats.map(item => item.accountId))}/>
      case 'project-group': {
        const group = workspace.projectGroups.find(item => item.id === screen.groupId)
        const groupId = screen.groupId
        if (groupId && !group) return null
        const accountId = group?.defaultAccount ?? workspaceProfileId
        return <ProjectGroupSettings key={groupId ?? 'new'}
          group={group} accounts={workspace.accounts} catalog={modelCatalog[accountId]} online={!!statuses[accountId]?.account}
          onSaveName={name => saveGroupName(key, groupId, name)} onError={report}
          onAddProject={() => { if (groupId) void pickProject(groupId) }}
          onRemove={async () => { if (group) await removeGroup(group) }}
          onSaveAccount={async accountId => {
            if (!groupId) return
            const saved = await setProjectGroupDefaultAccount(groupId, accountId)
            updateWorkspace(old => ({
              ...old,
              projectGroups: old.projectGroups.map(group => group.id === saved.id
                ? { ...group, defaultAccount: saved.defaultAccount } : group),
            }))
            const currentProject = projects.find(project => project.id === currentWorkspace.current)
            if (currentProject?.groupId === saved.id && inheritsAccount(currentProject)) setProfileChoice('')
          }}
          onSaveDefaults={async defaults => {
            if (!groupId) return
            const saved = await setProjectGroupModelDefaults(groupId, defaults)
            updateWorkspace(old => ({
              ...old,
              projectGroups: old.projectGroups.map(group => group.id === saved.id
                ? { ...group, defaultModel: saved.defaultModel, defaultEffort: saved.defaultEffort } : group),
            }))
          }}/>
      }
      case 'project': {
        const item = projects.find(project => project.id === screen.projectId)
        if (!item) return null
        const parent = workspace.projectGroups.find(group => group.id === item.groupId)
        const accountId = effectiveProjectAccount(item, parent) ?? workspaceProfileId
        return <ProjectSettings project={item} groups={workspace.projectGroups} accounts={workspace.accounts}
          catalog={modelCatalog[accountId]} online={!!statuses[accountId]?.account}
          archivedChats={archivedChats(item.id)} busy={projectBusy(item)} onError={report}
          onSaved={change => {
            updateWorkspace(old => ({ ...old, projects: old.projects.map(project => project.id === item.id ? { ...project, ...change } : project) }))
            if ('defaultAccount' in change && currentWorkspace.current === item.id) setProfileChoice('')
          }}
          onMove={groupId => changeProjectGroup(item, groupId)} onRemove={() => void removeProject(item)}
          renderChat={renderChatRow} restore={entry => void saveChat(entry, { archived: false })}/>
      }
      case 'standalone-archives': return <section className="project-settings">
        <div className="page-heading"><h1>{standaloneLabel}</h1><p className="path-label">{standalonePath}</p></div>
        <ArchivedChats chats={archivedChats(null)} renderChat={renderChatRow} restore={entry => void saveChat(entry, { archived: false })}/>
      </section>
    }
  }
  const breadcrumbProject = settingsProject ?? project
  const projectActivity = new Map<string | null, ChatActivity>()
  for (const entry of workspace.chats) {
    if (entry.archived) continue
    const activity = chatActivity(threads[entry.id], pendingChat === entry.id, unread.has(entry.id))
    const highest = higherActivity(projectActivity.get(entry.projectId), activity)
    if (highest) projectActivity.set(entry.projectId, highest)
  }
  const standaloneActivity = projectActivity.get(null)
  function renderProjectRow(item: Project) {
    const activity = pendingChat === `new-${item.id}` ? higherActivity(projectActivity.get(item.id), 'working') : projectActivity.get(item.id)
    return <section key={item.id} className="project-group">
      <button className={'project-row ' + (item.id === scope && view !== 'project-group' ? 'selected' : '')} title={item.path}
        aria-current={item.id === scope && view !== 'project-group' ? 'true' : undefined}
        {...context.bind(`Project options for ${item.name}`, () => projectMenu(item))}
        onClick={() => switchWorkspace(item.id)}>
        {item.id === scope ? <FolderOpen size={16}/> : <Folder size={16}/>}<span>{item.name}</span>
        {activity && <ChatActivityIcon activity={activity}/>}
      </button>
      {item.id === scope && view !== 'project-group' && <div className="project-chats">
        <button className="new-chat" onClick={newChat}><Plus size={15}/> New chat</button>
        {activeChats.items.map(renderChatRow)}
        <ChatPagination label="Active chat pages" page={activeChats.page} offset={activeChats.offset}
          total={activeChats.total} onPage={setActiveChatPage}/>
      </div>}
    </section>
  }

  return <div className={`shell ${showProjects ? 'with-projects' : ''} ${inspectorVisible ? 'with-inspector' : ''} ${macTitleBar ? 'mac-titlebar' : ''}`} style={panelStyle}
    onDragOver={event => { if (event.dataTransfer.types.includes('Files')) event.preventDefault() }}
    onDrop={event => { if (event.dataTransfer.files.length) event.preventDefault() }}>
    <header className="topbar" data-tauri-drag-region={macTitleBar ? 'deep' : undefined}>
      <div className="wordmark"><Mark/><span>Kraiven</span></div>
      <div className="breadcrumbs">
        <button ref={projectsToggle} className="icon-btn" title="Toggle projects" aria-label="Toggle projects" aria-pressed={showProjects}
          onClick={() => { if (!showProjects && width <= 940) setInspector(false); setShowProjects(old => !old) }}><PanelLeft size={17}/></button>
        <span className="breadcrumb-divider"/>
        {view === 'project-group' ? <FolderTree size={15}/> : <Folder size={15}/>}
        {view === 'project-group' ? <span className="crumb-project">{groupSettings?.name ?? 'New project folder'}</span>
          : view === 'standalone-archives' ? <span className="crumb-project">{standaloneLabel}</span>
          : breadcrumbProject
          ? <span className="crumb-project" data-tauri-drag-region="false" title={breadcrumbProject.path} tabIndex={showProjects ? undefined : 0}
            {...context.bind(`Project options for ${breadcrumbProject.name}`, () => projectMenu(breadcrumbProject))}>{breadcrumbProject.name}</span>
          : <span className="crumb-project" title={folder?.path}>{standalone ? standaloneLabel : 'Workspace'}</span>}
        {(folder || activeMenu) && view !== 'project-group' && <><ChevronRight size={13}/>{view === 'chat' && chat
          ? <span className="crumb-title" data-tauri-drag-region="false" title={chat.title} tabIndex={showProjects ? undefined : 0}
            {...context.bind(`Options for ${chat.title}`, () => chatMenu(chat))}>{chat.title}</span>
          : <span className="crumb-title">{view === 'usage' ? 'Usage' : view === 'accounts' ? 'Accounts' : view === 'project' ? 'Settings' : view === 'standalone-archives' ? 'Archived'
            : view === 'editor' ? draft?.path.split('/').pop() : view === 'terminal' ? 'Terminal' : 'Chat'}</span>}</>}
      </div>
      <div className="top-actions">
        <button className={'account-trigger ' + (view === 'usage' ? 'active' : '')} aria-pressed={view === 'usage'} aria-label="Usage"
          onClick={() => view === 'usage' ? closeMenu() : openMenu({ type: 'usage' })}>
          <ChartNoAxesColumnIncreasing size={17}/><span>Usage</span>
        </button>
        <button className={'account-trigger ' + (view === 'accounts' ? 'active' : '')} aria-pressed={view === 'accounts'}
          aria-label="Accounts" title={activeProfile ? profile?.label : 'Accounts'} onClick={openAccounts}>
          <CircleUserRound size={17}/><span>{activeProfile ? profile?.label : 'Accounts'}</span>
        </button>
        {activeMenu
          ? <button type="button" className="icon-btn" title="Close (Esc)" aria-label="Close screen" aria-keyshortcuts="Escape"
            onClick={closeMenu}><X size={18}/></button>
          : <button ref={inspectorToggle} className="icon-btn" title="Toggle file explorer" aria-label="Toggle file explorer" aria-pressed={inspector}
            onClick={() => { if (!inspector && width <= 820) setShowProjects(false); setInspector(value => !value) }}><PanelRight size={17}/></button>}
      </div>
    </header>

    {showProjects && <aside ref={projectsPanel} className="sidebar" tabIndex={-1} inert={inspectorOverlay && !projectsOverlay} aria-label="Projects and chats">
      <PanelResizer panel="projects" size={panels.projects} onResize={projectsWidth.update}/>
      <div className="sidebar-title">
        <h2>Projects</h2>
        <div className="sidebar-actions">
          <button type="button" className="icon-btn" title="New project folder" aria-label="New project folder"
            disabled={!ready} onClick={() => openGroupSettings(null)}><FolderPlus size={17}/></button>
          <button type="button" className="icon-btn" title="Add project" aria-label="Add project" onClick={() => void pickProject()}><Plus size={17}/></button>
        </div>
      </div>
      <div className="sidebar-scroll">
        {workspace.projectGroups.map(group => {
          const expanded = !collapsedGroups.includes(group.id)
          const selected = view === 'project-group' ? groupSettingsId === group.id : !expanded && parentGroup?.id === group.id
          const children = projects.filter(item => item.groupId === group.id)
          const activity = !expanded && children.reduce<ChatActivity | undefined>(
            (highest, item) => higherActivity(highest, projectActivity.get(item.id)), undefined)
          const childListId = `project-folder-${group.id}`
          return <section key={group.id} className="project-folder">
            <div className={`project-folder-header ${selected ? 'selected' : ''}`}>
              <button type="button" className="project-row project-folder-toggle" title={group.name}
                aria-expanded={expanded} aria-controls={childListId}
                {...context.bind(`Folder options for ${group.name}`, () => [
                  { label: 'Add project', icon: Plus, run: () => void pickProject(group.id) },
                  { label: 'Folder settings', icon: SlidersHorizontal, run: () => openGroupSettings(group.id) },
                ])}
                onClick={() => setCollapsedGroups(old => expanded ? [...old, group.id] : old.filter(id => id !== group.id))}>
                {expanded ? <ChevronDown size={13}/> : <ChevronRight size={13}/>}
                <FolderTree size={16}/><span>{group.name}</span>
                {activity && <ChatActivityIcon activity={activity}/>}
              </button>
              <button type="button" className="icon-btn" title="Add project"
                aria-label={`Add project to ${group.name}`} onClick={() => void pickProject(group.id)}><Plus size={15}/></button>
              <button type="button" className="icon-btn project-folder-settings" title="Folder settings"
                aria-label={`Folder settings for ${group.name}`} aria-current={view === 'project-group' && selected ? 'page' : undefined}
                onClick={() => openGroupSettings(group.id)}><SlidersHorizontal size={15}/></button>
            </div>
            <div id={childListId} className="project-folder-children" hidden={!expanded}>
              {expanded && children.map(renderProjectRow)}
              {expanded && !children.length && <button type="button" className="new-chat" onClick={() => void pickProject(group.id)}>
                <Plus size={14}/> Add project
              </button>}
            </div>
          </section>
        })}
        {projects.filter(item => !workspace.projectGroups.some(group => group.id === item.groupId)).map(renderProjectRow)}
        {!projects.length && !workspace.projectGroups.length && <p className="sidebar-empty">{ready ? 'Your projects will appear here.' : 'Loading projects…'}</p>}
        <section className="standalone-group" aria-label="Standalone chats">
          <div className="standalone-heading">
            <button type="button" className="standalone-toggle" aria-expanded={standaloneExpanded}
              {...context.bind('Standalone chat options', () => [
                { label: 'New standalone chat', icon: Plus, run: newStandaloneChat },
                { label: 'Archived chats', icon: Archive, run: openStandaloneArchives },
                { label: 'Reveal working folder', icon: FolderOpen, divider: true, run: () => void revealProjectItem(null).catch(report) },
              ])}
              onClick={() => setStandaloneExpanded(expanded => !expanded)}>
              {standaloneExpanded ? <ChevronDown size={14}/> : <ChevronRight size={14}/>}
              <span>{standaloneLabel}</span>
              {standaloneActivity && <ChatActivityIcon activity={standaloneActivity}/>}
            </button>
            <button className="icon-btn" type="button" title="New standalone chat" aria-label="New standalone chat"
              onClick={newStandaloneChat}><Plus size={17}/></button>
          </div>
          {standaloneExpanded && <div className="standalone-list">
            {standaloneChats.items.map(renderChatRow)}
            <ChatPagination label="Standalone chat pages" page={standaloneChats.page} offset={standaloneChats.offset}
              total={standaloneChats.total} onPage={setStandalonePage}/>
          </div>}
        </section>
      </div>
      <div className="sidebar-bottom">
        <button className="workspace-account" onClick={openAccounts}><CircleUserRound size={17}/><span>Manage accounts</span><ChevronRight size={14}/></button>
      </div>
    </aside>}

    <main ref={content} tabIndex={-1} inert={overlay}>
      {!!error && <div className="global-error" role="alert"><span>{error}</span><button className="icon-btn" aria-label="Dismiss notice" onClick={() => setError('')}><X size={15}/></button></div>}
      {fileOpenError && fileOpenError.projectId === folderId && <div className="global-error">
        <span role="alert">{fileOpenError.message} <span className="file-open-path">{fileOpenError.path}</span></span>
        <div className="file-open-actions">
          <button type="button" className="secondary-button" disabled={openingExternalFile} onClick={() => void openWithDefaultApp()}>Open with default app</button>
          <button type="button" className="icon-btn" aria-label="Dismiss file notice" onClick={() => setFileOpenError(undefined)}><X size={15}/></button>
        </div>
      </div>}
      {menuStack.map(entry => <Activity key={entry.key} mode={entry === activeMenu ? 'visible' : 'hidden'}>
        {renderMenu(entry)}
      </Activity>)}
      <Activity mode={activeMenu ? 'hidden' : 'visible'}>
        {folder && (draft || (project && terminalsAvailable)) && <div className="work-tabs">
          <button type="button" aria-pressed={workView === 'chat'} className={workView === 'chat' ? 'current' : ''} onClick={() => setWorkView('chat')}><MessageSquare size={14}/> Chat</button>
          {draft && <div className={`file-tab ${workView === 'editor' ? 'current' : ''}`}>
            <button type="button" className="file-tab-label" aria-pressed={workView === 'editor'} onClick={() => setWorkView('editor')}>
              <FileCode2 size={14}/><span>{draft.path.split('/').pop()}</span>{isDirty(draft) && <i className="unsaved-dot" title="Unsaved"/>}
            </button>
            <button type="button" className="file-tab-close" title="Close file" aria-label="Close file"
              aria-keyshortcuts={workView === 'editor' ? 'Meta+W' : undefined} disabled={savingKey === editingKey}
              onClick={() => void closeFile()}><X size={14}/></button>
          </div>}
          {projectTerminals.map(tab => {
            const label = terminalLabel(tab)
            const current = tab.id === terminalId
            return <div key={tab.id} className={`file-tab terminal-tab ${current ? 'current' : ''}`}>
              <button type="button" className="file-tab-label" aria-pressed={current} onClick={() => setWorkView({ terminalId: tab.id })}>
                <SquareTerminal size={14}/><span>{label}</span>
              </button>
              <button type="button" className="file-tab-close" title={`Close ${label}`} aria-label={`Close ${label}`}
                aria-keyshortcuts={current ? 'Meta+W' : undefined} onClick={() => void closeTerminalTab(tab.id)}><X size={14}/></button>
            </div>
          })}
          {project && terminalsAvailable && <button type="button" className="new-terminal-tab" title="New terminal" aria-label="New terminal"
            onClick={() => newTerminal(project)}><SquareTerminal size={15}/><Plus size={12}/></button>}
          {project && terminalsAvailable && <QuickCommands key={project.id} projectId={project.id}
            run={command => newTerminal(project, command)} report={report}/>}
        </div>}
        {workView === 'editor' && draft ? <Editor key={editingKey} draft={draft} position={editorPosition} saving={savingKey === editingKey} error={editorError}
          onChange={value => {
            if (!trashingFile.current?.(editingKey)) {
              setDrafts(old => old[editingKey] ? { ...old, [editingKey]: { ...old[editingKey], value } } : old)
            }
          }}
          onSave={() => void writeFile()} onReload={() => void openFile(draft.path, undefined, true)}/>
        : !activeTerminal && <Conversation folder={folder} standalone={standalone} chat={chat} thread={thread} profiles={workspace.accounts} profileId={profileId} online={online}
          models={modelCatalog[profileId] ?? []} modelSettings={modelSettings} permissionMode={permissionMode}
          setPermissionMode={mode => void choosePermissions(mode)} showArchives={() => { if (standalone) openStandaloneArchives(); else if (project) openProjectSettings(project) }}
          input={input} pending={!ready || !!pendingChat || changingPermissions} attachments={attachments.items} readingAttachments={attachments.reading}
          addAttachments={files => void attachments.add(files)} removeAttachment={attachments.remove}
          supportsImages={supportsImages} contextUsage={thread.contextUsage ?? savedContext}
          historyLoading={!!chatId && !thread.loaded && !historyErrors[chatId]} historyError={historyErrors[chatId] ?? ''}
          retryHistory={() => { setHistoryErrors(old => ({ ...old, [chatId]: '' })); setHistoryRetry(count => count + 1) }}
          setProfile={setProfileChoice} setModel={settings => setModelChoices(old => ({ ...old, [modelKey]: settings }))}
          setInput={changeInput} send={text => void send(text)} planMode={collaborationMode === 'plan'}
          stop={() => { if (chatId && thread.turnId) void codex({ type: 'interrupt', chatId, turnId: thread.turnId }).catch(report) }}
          addProject={() => void pickProject()} newStandaloneChat={newStandaloneChat} openAccounts={openAccounts} respond={respond}
          openFile={openFile} openLink={openLink}/>}
      </Activity>
      <Suspense fallback={null}>{terminals.filter(tab => projects.some(item => item.id === tab.projectId)).map(tab => {
        const visible = view === 'terminal' && activeTerminal?.id === tab.id
        return <TerminalPane key={tab.id} projectId={tab.projectId} label={terminalLabel(tab)} visible={visible}
          focus={visible && !overlay} focusRequest={terminalFocus} run={tab.run}
          onFinished={() => setTerminals(old => old.map(item => item.id === tab.id ? { ...item, finished: true } : item))}/>
      })}</Suspense>
    </main>

    {inspector && <Activity mode={inspectorVisible ? 'visible' : 'hidden'}>
      <Inspector key={scopeKey} folder={folder} tab={inspectorTab} setTab={setInspectorTab}
        revision={revision} changes={changes} gitError={gitError} refresh={refresh} activePath={draft?.path}
        openFile={(path, position) => {
          if (currentWorkspace.current !== folderId) return
          if (position && inspectorOverlay) setInspector(false)
          void openFile(path, position).then(() => {
            if (!position && inspectorOverlay && currentWorkspace.current === folderId) {
              setInspector(false)
              requestAnimationFrame(() => content.current?.focus())
            }
          })
        }} onClose={closeInspector} turnDiff={thread.diff} inactive={projectsOverlay}
        bindMenu={context.bind} copyPath={path => void copyText(path)}
        reveal={path => { if (folderId !== undefined) void revealProjectItem(folderId, path).catch(report) }}
        moveToTrash={macTitleBar ? trashFile : undefined}
        resizeHandle={<PanelResizer panel="inspector" size={panels.inspector} onResize={inspectorWidth.update}/>}/>
    </Activity>}

    <footer className="statusbar" inert={overlay}>
      <span className="status-location" title={folder?.path}>{changes?.branch ? <GitBranch size={13}/> : <Folder size={13}/>}
        {changes?.branch ?? folder?.name ?? 'Local workspace'}</span>
      {!!changes?.files.length && <button onClick={() => { setMenuStack([]); setInspector(true); setInspectorTab('changes') }}>{changes.files.length} {changes.files.length === 1 ? 'change' : 'changes'}</button>}
      <span className={'status-codex ' + (online ? 'online' : '')}><i/>{online ? `Codex · ${profile?.label}` : 'Codex disconnected'}</span>
    </footer>
    <div className={copyNotice ? 'copy-notice' : 'visually-hidden'} role="status">{copyNotice ? 'Copied to clipboard' : ''}</div>
    {context.element}
  </div>
}
