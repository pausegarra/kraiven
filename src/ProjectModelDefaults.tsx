import { useId, useState } from 'react'
import type { Model, ModelDefaults, ProjectDefaults } from './api'
import { effectiveModelDefaults, effortLabel, inheritsEffort, inheritsModel, resolveModel, supportsEffort } from './model-preferences'
import { Select } from './Select'

const inherit = '__inherit__'

export function ProjectModelDefaults({ defaults, parent, group, catalog, online, onSave, onError }: {
  defaults: ProjectDefaults
  parent?: ModelDefaults
  group?: boolean
  catalog: Model[] | undefined
  online: boolean
  onSave: (defaults: ProjectDefaults) => Promise<void>
  onError: (value: unknown) => void
}) {
  const id = useId()
  const [saving, setSaving] = useState(false)
  const inheritModel = inheritsModel(defaults)
  const inheritEffort = inheritsEffort(defaults)
  const { model, effort } = effectiveModelDefaults(defaults, parent)
  const models = catalog ?? []
  const selected = resolveModel(models, model)
  const efforts = selected?.supportedReasoningEfforts ?? []
  const missingModel = model && !selected
  const missingEffort = effort && !supportsEffort(selected, effort)

  async function save(next: ProjectDefaults) {
    setSaving(true)
    try { await onSave(next) }
    catch (value) { onError(value) }
    finally { setSaving(false) }
  }

  function changeModel(value: string) {
    const nextInherits = value === inherit
    const nextModel = nextInherits ? null : value || null
    let nextEffort = defaults.defaultEffort ?? null
    if (catalog && nextEffort && !inheritEffort &&
      !supportsEffort(resolveModel(models, nextInherits ? parent?.defaultModel ?? null : nextModel), nextEffort)) {
      nextEffort = null
    }
    void save({ defaultModel: nextModel, defaultEffort: nextEffort, inheritModel: nextInherits, inheritEffort })
  }

  return <section className="project-model-defaults" aria-label="Model defaults">
    <div className="model-default-fields">
      <label htmlFor={`${id}-model`}>Default model
        <Select id={`${id}-model`} value={parent && inheritModel ? inherit : model ?? ''}
          disabled={saving || (!parent && !models.length && !model)} onChange={event => changeModel(event.target.value)}>
          {parent && <option value={inherit}>Inherit from parent</option>}
          <option value="">Account default</option>
          {missingModel && !(parent && inheritModel) && <option value={model}>{model}{catalog ? ' (unavailable)' : ''}</option>}
          {models.map(entry => <option key={entry.model} value={entry.model}>{entry.displayName}</option>)}
        </Select>
      </label>
      <label htmlFor={`${id}-effort`}>Reasoning effort
        <Select id={`${id}-effort`} value={parent && inheritEffort ? inherit : effort ?? ''}
          disabled={saving || (!parent && !efforts.length && !effort)} onChange={event => {
            const value = event.target.value
            void save({
              defaultModel: defaults.defaultModel ?? null, inheritModel,
              defaultEffort: value === inherit ? null : value || null, inheritEffort: value === inherit,
            })
          }}>
          {parent && <option value={inherit}>Inherit from parent</option>}
          <option value="">Model default</option>
          {missingEffort && !(parent && inheritEffort) && <option value={effort}>{effortLabel(effort)}{catalog ? ' (unavailable)' : ''}</option>}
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
      : group ? 'Used for new chats in projects that inherit these settings.'
      : 'Used for new chats in this project.'}</p>
  </section>
}
