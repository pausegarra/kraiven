import { useId, useState } from 'react'
import type { ReactNode } from 'react'
import { renameProject, setDefaultAccount, setProjectModelDefaults } from './api'
import type { Chat, Model, Profile, Project, ProjectGroup } from './api'
import { ArchivedChats } from './ArchivedChats'
import { inheritsAccount } from './account-preferences'
import { DefaultAccountPicker } from './DefaultAccountPicker'
import { ProjectModelDefaults } from './ProjectModelDefaults'
import { Select } from './Select'

export function ProjectSettings({ project, groups, accounts, catalog, online, archivedChats, busy,
  onSaved, onMove, onRemove, onError, renderChat, restore }: {
  project: Project
  groups: ProjectGroup[]
  accounts: Profile[]
  catalog: Model[] | undefined
  online: boolean
  archivedChats: Chat[]
  busy: boolean
  onSaved: (change: Partial<Project>) => void
  onMove: (groupId: string | null) => Promise<void>
  onRemove: () => void
  onError: (value: unknown) => void
  renderChat: (chat: Chat) => ReactNode
  restore: (chat: Chat) => void
}) {
  const id = useId()
  const [name, setName] = useState(project.name)
  const [moving, setMoving] = useState(false)
  const parent = groups.find(group => group.id === project.groupId)

  return <section className="project-settings">
    <div className="page-heading"><h1>{project.name}</h1><p className="path-label">{project.path}</p></div>
    <form className="profile-form" onSubmit={async event => {
      event.preventDefault()
      try {
        await renameProject(project.id, name)
        onSaved({ name: name.trim() })
      } catch (value) { onError(value) }
    }}>
      <label htmlFor={`${id}-name`}>Project name</label>
      <div><input id={`${id}-name`} value={name} maxLength={100} onChange={event => setName(event.target.value)}/>
        <button type="submit" className="secondary-button" disabled={!name.trim() || name.trim() === project.name}>Save name</button></div>
    </form>
    <DefaultAccountPicker accounts={accounts} accountId={project.defaultAccount} parent={!!parent}
      inheriting={inheritsAccount(project)} onError={onError} onSave={async (accountId, inheritAccount) => {
        const saved = await setDefaultAccount(project.id, accountId, inheritAccount)
        onSaved({ defaultAccount: saved.defaultAccount, inheritAccount: saved.inheritAccount })
      }}/>
    {!!groups.length && <>
      <label htmlFor={`${id}-folder`}>Project folder</label>
      <Select id={`${id}-folder`} value={parent?.id ?? ''} disabled={moving} onChange={async event => {
        setMoving(true)
        try { await onMove(event.target.value || null) }
        finally { setMoving(false) }
      }}>
        <option value="">No folder</option>
        {groups.map(group => <option key={group.id} value={group.id}>{group.name}</option>)}
      </Select>
    </>}
    <ProjectModelDefaults defaults={project} parent={parent} catalog={catalog} online={online} onError={onError}
      onSave={async defaults => {
        const saved = await setProjectModelDefaults(project.id, defaults)
        onSaved({
          defaultModel: saved.defaultModel, defaultEffort: saved.defaultEffort,
          inheritModel: saved.inheritModel, inheritEffort: saved.inheritEffort,
        })
      }}/>
    <ArchivedChats chats={archivedChats} renderChat={renderChat} restore={restore}/>
    <div className="archive-project">
      <button className="secondary-button" disabled={busy} onClick={onRemove}>Remove from projects</button>
      <p>Add the folder again to restore its chats.</p>
    </div>
  </section>
}
