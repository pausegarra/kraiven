import { useId, useState } from 'react'
import type { Model, ModelDefaults, Profile, ProjectGroup } from './api'
import { DefaultAccountPicker } from './DefaultAccountPicker'
import { ProjectModelDefaults } from './ProjectModelDefaults'

export function ProjectGroupSettings({ group, accounts, catalog, online, onSaveName, onSaveAccount, onSaveDefaults, onAddProject, onRemove, onError }: {
  group: ProjectGroup | undefined
  accounts: Profile[]
  catalog: Model[] | undefined
  online: boolean
  onSaveName: (name: string) => Promise<void>
  onSaveAccount: (accountId: string | null) => Promise<void>
  onSaveDefaults: (defaults: ModelDefaults) => Promise<void>
  onAddProject: () => void
  onRemove: () => Promise<void>
  onError: (value: unknown) => void
}) {
  const nameId = useId()
  const [name, setName] = useState(group?.name ?? '')
  const [saving, setSaving] = useState(false)

  async function saveName() {
    setSaving(true)
    try { await onSaveName(name.trim()) }
    catch (value) { onError(value) }
    finally { setSaving(false) }
  }

  async function remove() {
    setSaving(true)
    try { await onRemove() }
    catch (value) { onError(value) }
    finally { setSaving(false) }
  }

  return <section className="project-settings">
    <div className="page-heading"><h1>{group?.name ?? 'New project folder'}</h1></div>
    <form className="profile-form" onSubmit={event => { event.preventDefault(); void saveName() }}>
      <label htmlFor={nameId}>Folder name</label>
      <div>
        <input id={nameId} value={name} maxLength={100} autoFocus={!group} disabled={saving}
          onChange={event => setName(event.target.value)}/>
        <button type="submit" className="secondary-button" disabled={saving || !name.trim() || name.trim() === group?.name}>
          {group ? 'Save name' : 'Create folder'}
        </button>
      </div>
    </form>
    {group && <>
      <DefaultAccountPicker accounts={accounts} accountId={group.defaultAccount} onSave={onSaveAccount} onError={onError}/>
      <ProjectModelDefaults defaults={group} group catalog={catalog} online={online} onSave={onSaveDefaults} onError={onError}/>
      <div className="project-group-actions">
        <button type="button" className="secondary-button" disabled={saving} onClick={onAddProject}>Add project</button>
        <button type="button" className="secondary-button" disabled={saving} onClick={() => void remove()}>Remove folder</button>
        <p>Removing this folder moves its projects back to the main list.</p>
      </div>
    </>}
  </section>
}
