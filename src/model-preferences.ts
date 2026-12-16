import type { Model, ModelDefaults, ModelSettings, ProjectDefaults } from './api'

export function effortLabel(effort: string) {
  if (effort === 'xhigh') return 'Extra high'
  if (effort === 'xhigher') return 'Extra higher'
  return effort.charAt(0).toUpperCase() + effort.slice(1).replaceAll('_', ' ')
}

export function resolveModel(models: Model[], model: string | null) {
  return model ? models.find(entry => entry.model === model) : models.find(entry => entry.isDefault) ?? models[0]
}

export function supportsEffort(model: Model | undefined, effort: string | null) {
  return !!model?.supportedReasoningEfforts?.some(option => option.reasoningEffort === effort)
}

export function inheritsModel(defaults?: ProjectDefaults) {
  return defaults?.inheritModel ?? (defaults?.defaultModel == null)
}

export function inheritsEffort(defaults?: ProjectDefaults) {
  return defaults?.inheritEffort ?? (defaults?.defaultEffort == null)
}

export function effectiveModelDefaults(defaults?: ProjectDefaults, parent?: ModelDefaults) {
  return {
    model: (inheritsModel(defaults) ? parent?.defaultModel : defaults?.defaultModel) ?? null,
    effort: (inheritsEffort(defaults) ? parent?.defaultEffort : defaults?.defaultEffort) ?? null,
  }
}

export function projectModelSettings(defaults: ProjectDefaults | undefined, parent: ModelDefaults | undefined,
  catalog: Model[] | undefined): ModelSettings {
  const { model, effort } = effectiveModelDefaults(defaults, parent)
  if (!catalog) return { model, effort, serviceTier: null }

  const resolved = resolveModel(catalog, model)
  return {
    model: resolved ? model : null,
    effort: supportsEffort(resolved, effort) ? effort : null,
    serviceTier: null,
  }
}
