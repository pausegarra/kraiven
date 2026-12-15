import type { Model, ModelSettings, Project } from './api'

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

export function projectModelSettings(project: Project | undefined, catalog: Model[] | undefined): ModelSettings {
  const model = project?.defaultModel ?? null
  const effort = project?.defaultEffort ?? null
  if (!catalog) return { model, effort, serviceTier: null }

  const resolved = resolveModel(catalog, model)
  return {
    model: resolved ? model : null,
    effort: supportsEffort(resolved, effort) ? effort : null,
    serviceTier: null,
  }
}
