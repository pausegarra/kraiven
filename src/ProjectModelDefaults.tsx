import { useState } from 'react'
import { setProjectModelDefaults } from './api'
import type { Model, Project } from './api'
import { effortLabel, resolveModel, supportsEffort } from './model-preferences'
import { Select } from './Select'

export function ProjectModelDefaults({ project, catalog, online, onSaved, onError }: {
  project: Project
  catalog: Model[] | undefined
  online: boolean
  onSaved: (project: Project) => void
  onError: (value: unknown) => void
}) {
  const [saving, setSaving] = useState(false)
  const model = project.defaultModel ?? null
  const effort = project.defaultEffort ?? null
  const models = catalog ?? []
  const selected = resolveModel(models, model)
  const efforts = selected?.supportedReasoningEfforts ?? []
  const missingModel = model && !selected
  const missingEffort = effort && !supportsEffort(selected, effort)

  async function save(nextModel: string | null, nextEffort: string | null) {
    setSaving(true)
    try { onSaved(await setProjectModelDefaults(project.id, nextModel, nextEffort)) }
    catch (value) { onError(value) }
    finally { setSaving(false) }
  }

  return <section className="project-model-defaults" aria-label="Model defaults">
    <div className="model-default-fields">
      <label htmlFor="default-model">Default model
        <Select id="default-model" value={model ?? ''} disabled={saving || (!models.length && !model)}
          onChange={event => {
            const nextModel = event.target.value || null
            const nextEffort = supportsEffort(resolveModel(models, nextModel), effort) ? effort : null
            void save(nextModel, nextEffort)
          }}>
          <option value="">Account default</option>
          {missingModel && <option value={model}>{model}{catalog ? ' (unavailable)' : ''}</option>}
          {models.map(entry => <option key={entry.model} value={entry.model}>{entry.displayName}</option>)}
        </Select>
      </label>
      <label htmlFor="default-effort">Reasoning effort
        <Select id="default-effort" value={effort ?? ''} disabled={saving || (!efforts.length && !effort)}
          onChange={event => void save(model, event.target.value || null)}>
          <option value="">Model default</option>
          {missingEffort && <option value={effort}>{effortLabel(effort)}{catalog ? ' (unavailable)' : ''}</option>}
          {efforts.map(option => <option key={option.reasoningEffort} value={option.reasoningEffort}>
            {effortLabel(option.reasoningEffort)}
          </option>)}
        </Select>
      </label>
    </div>
    <p role="status">{saving ? 'Saving defaults…' : !online ? 'Connect a Codex account to load models.'
      : !catalog ? 'Loading the account’s models…'
      : !models.length ? 'This account has no selectable models.'
      : missingModel ? 'The saved model is unavailable for this account. New chats use the account default.'
      : missingEffort ? 'The saved reasoning level is unavailable. New chats use the model default.'
      : 'Used for new chats in this project.'}</p>
  </section>
}
