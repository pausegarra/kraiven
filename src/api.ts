import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'

export type ModelDefaults = { defaultModel?: string | null; defaultEffort?: string | null }
export type ProjectDefaults = ModelDefaults & { inheritModel?: boolean | null; inheritEffort?: boolean | null }
export type Project = ProjectDefaults & {
  id: string; name: string; path: string; groupId?: string | null; defaultAccount: string | null; inheritAccount?: boolean | null; archived: boolean
}
export type ProjectGroup = ModelDefaults & { id: string; name: string; defaultAccount: string | null }
export type WorkspaceFolder = { id: string | null; name: string; path: string }
export type Profile = { id: string; label: string; email: string | null; workspace: string | null }
export type ModelSettings = { model: string | null; effort: string | null; serviceTier: string | null }
export type Skill = { name: string; path: string; description: string; shortDescription?: string; scope: string }
export type SkillMention = { name: string; path?: string }
export type ThreadCommand = 'compact' | 'review' | 'fork'
export type PermissionMode = 'ask' | 'auto' | 'full'
export type Chat = { id: string; projectId: string | null; accountId: string; title: string; archived?: boolean } & ModelSettings
export type Workspace = { projects: Project[]; projectGroups: ProjectGroup[]; accounts: Profile[]; chats: Chat[]; permissionMode: PermissionMode }
export type Entry = { name: string; path: string; directory: boolean }
export type Change = { path: string; staged: string; unstaged: string }
export type Changes = { git: boolean; branch: string | null; files: Change[] }
export type Diff = { staged: string; unstaged: string }
export type Account = { type: 'chatgpt'; email: string | null; planType: string; workspaceName: string | null }
export type Model = {
  model: string
  displayName: string
  isDefault: boolean
  defaultReasoningEffort?: string
  supportedReasoningEfforts?: { reasoningEffort: string; description: string }[]
  defaultServiceTier?: string | null
  inputModalities?: string[]
  serviceTiers?: { id: string; name: string; description: string }[]
}
export type Window = { usedPercent: number; windowDurationMins: number | null; resetsAt: number | null }
export type Limits = { limitId: string | null; limitName: string | null; primary: Window | null; secondary: Window | null }
export type Quota = { rateLimits: Limits; rateLimitsByLimitId?: Record<string, Limits> | null }
export type UsageRow = {
  date: string
  chatId: string
  threadId: string
  projectId: string | null
  accountId: string
  subagent: boolean
  agentName: string | null
  agentRole: string | null
  model: string | null
  tokens: {
    totalTokens: number
    inputTokens: number
    cachedInputTokens: number
    outputTokens: number
    reasoningOutputTokens: number
  }
}
export type UsageReport = { rows: UsageRow[]; unreadable: number }
export type RequestId = string | number
export type FileChange = { path: string; diff: string; kind?: { type: 'add' | 'delete' | 'update'; move_path?: string | null } }
export type PlanStep = { step: string; status: 'pending' | 'inProgress' | 'completed' }
export type MessagePart = { type: string; text?: string; url?: string; path?: string; name?: string }
export type Item = {
  id: string
  type: string
  text?: string
  phase?: 'commentary' | 'partial_answer' | 'final_answer' | null
  clientId?: string | null
  content?: MessagePart[]
  result?: string
  savedPath?: string
  revisedPrompt?: string
  path?: string
  command?: string
  commandActions?: { type: 'read' | 'listFiles' | 'search' | 'unknown'; path?: string | null }[]
  status?: string
  exitCode?: number | null
  aggregatedOutput?: string | null
  changes?: FileChange[]
  server?: string
  tool?: string
  name?: string
  query?: string
  success?: boolean | null
  error?: { message?: string } | string | null
}
export type Turn = {
  id: string
  status: string
  items: Item[]
  startedAt?: number | null
  completedAt?: number | null
  durationMs?: number | null
  error?: { message: string } | null
}
export type Question = { id: string; question: string; isSecret: boolean; options: { label: string; description: string }[] | null }
export type CodexEvent = {
  accountId: string
  method: string
  requestId: RequestId | null
  params: {
    threadId?: string
    turnId?: string
    turn?: Turn
    item?: Item
    itemId?: string
    delta?: string
    diff?: string
    tokenUsage?: unknown
    changes?: FileChange[]
    plan?: PlanStep[]
    command?: string | null
    reason?: string | null
    cwd?: string | null
    grantRoot?: string | null
    permissions?: unknown
    questions?: Question[]
    requestId?: RequestId
    success?: boolean
    error?: string | { message: string } | null
  } | null
}
export type History = { thread: { turns: Turn[] }; approvals: CodexEvent[] }

type ProfileAction = { accountId: string; type: 'login' | 'cancelLogin' | 'logout' | 'removeProfile' | 'account' | 'quota' | 'models' }
type ChatAction =
  | { type: 'startChat'; accountId: string; projectId: string | null; text: string; model: string | null }
  | { type: 'readChat'; chatId: string }
  | { type: 'skills'; accountId: string; projectId: string | null }
  | { type: 'threadCommand'; chatId: string; command: ThreadCommand; argument: string; settings: ModelSettings }
  | { type: 'send'; chatId: string; text: string; clientId: string; images?: string[]; skills?: SkillMention[];
      settings?: ModelSettings; collaborationMode?: 'plan' | 'default' }
  | { type: 'interrupt'; chatId: string; turnId: string }
  | { type: 'approve'; accountId: string; requestId: RequestId; accepted: boolean; answers?: Record<string, { answers: string[] }> }

export const available = isTauri()
export const getWorkspace = () => invoke<Workspace>('workspace')
export const savePermissionMode = (mode: PermissionMode) => invoke<void>('set_permission_mode', { mode })
export const getStandaloneFolder = () => invoke<string>('standalone_folder')
export const getUsage = () => invoke<UsageReport>('usage_report')
export const addProject = (path: string, groupId: string | null) => invoke<Project>('add_project', { path, groupId })
export const chooseFolder = () => open({ directory: true, multiple: false, title: 'Add project' })
export const createProjectGroup = (name: string) => invoke<ProjectGroup>('create_project_group', { name })
export const renameProjectGroup = (groupId: string, name: string) => invoke<ProjectGroup>('rename_project_group', { groupId, name })
export const removeProjectGroup = (groupId: string) => invoke<void>('remove_project_group', { groupId })
export const moveProject = (projectId: string, groupId: string | null) => invoke<Project>('move_project', { projectId, groupId })
export const renameProject = (projectId: string, name: string) => invoke<void>('rename_project', { projectId, name })
export const archiveProject = (projectId: string) => invoke<void>('archive_project', { projectId })
export const updateChat = (chatId: string, change: { title?: string; archived?: boolean }) =>
  invoke<Chat>('update_chat', { chatId, ...change })
export const revealProjectItem = (projectId: string | null, path = '') =>
  invoke<void>('reveal_project_item', { projectId, path })
export const openFileExternally = (projectId: string | null, path: string) =>
  invoke<void>('open_file_externally', { projectId, path })
export const openWebLink = (url: string) => invoke<void>('open_web_link', { url })
export const setDefaultAccount = (projectId: string, accountId: string | null, inheritAccount: boolean) =>
  invoke<Project>('set_default_account', { projectId, accountId, inheritAccount })
export const setProjectGroupDefaultAccount = (groupId: string, accountId: string | null) =>
  invoke<ProjectGroup>('set_project_group_default_account', { groupId, accountId })
export const setProjectModelDefaults = (projectId: string, defaults: ProjectDefaults) =>
  invoke<Project>('set_project_model_defaults', {
    projectId, model: defaults.defaultModel, effort: defaults.defaultEffort,
    inheritModel: defaults.inheritModel, inheritEffort: defaults.inheritEffort,
  })
export const setProjectGroupModelDefaults = (groupId: string, defaults: ModelDefaults) =>
  invoke<ProjectGroup>('set_project_group_model_defaults', {
    groupId, model: defaults.defaultModel, effort: defaults.defaultEffort,
  })
export const listFiles = (projectId: string | null, path: string) => invoke<Entry[]>('list_files', { projectId, path })
export const createFile = (projectId: string | null, folder: string, name: string) =>
  invoke<string>('create_file', { projectId, folder, name })
export const moveToTrash = (projectId: string | null, path: string) => invoke<void>('move_to_trash', { projectId, path })
export const readChatImage = (chatId: string, path: string) => invoke<string>('read_chat_image', { chatId, path })
type FileRead = { type: 'text'; content: string } | { type: 'unsupported'; message: string }
export const readFile = (projectId: string | null, path: string) => invoke<FileRead>('read_file', { projectId, path })
export const saveFile = (projectId: string | null, path: string, original: string, content: string) =>
  invoke<void>('save_file', { projectId, path, original, content })
export const gitChanges = (projectId: string | null) => invoke<Changes>('git_changes', { projectId })
export const gitDiff = (projectId: string | null, path: string) => invoke<Diff>('git_diff', { projectId, path })
export const startTerminal = (projectId: string, cols: number, rows: number, run?: { command: string; directory: string }) =>
  invoke<string>('start_terminal', { projectId, cols, rows, run })
export const readTerminal = (id: string) => invoke<ArrayBuffer>('read_terminal', { id })
export const terminalExit = (id: string) => invoke<{ code: number; signal: string | null }>('terminal_exit', { id })
export const writeTerminal = (id: string, data: Uint8Array) =>
  invoke<void>('write_terminal', { id, data: Array.from(data) })
export const resizeTerminal = (id: string, cols: number, rows: number) =>
  invoke<void>('resize_terminal', { id, cols, rows })
export const closeTerminal = (id: string) => invoke<void>('close_terminal', { id })
export const codex = <T>(action: ProfileAction | ChatAction | { type: 'addProfile'; label: string }) =>
  invoke<T>('codex_action', { action })
export const onCloseTab = (handle: () => void) => listen('close-active-tab', handle)
export const onCodex = (handle: (value: CodexEvent) => void) => listen<CodexEvent>('codex-event', ({ payload }) => handle(payload))

export const errorMessage = (error: unknown) => error instanceof Error ? error.message : String(error)
