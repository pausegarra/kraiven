import type { Project, ProjectGroup } from './api'

export function inheritsAccount(project: Project) {
  return project.inheritAccount ?? (project.defaultAccount == null)
}

export function effectiveProjectAccount(project?: Project, parent?: ProjectGroup) {
  if (!project) return null
  return (inheritsAccount(project) ? parent?.defaultAccount : project.defaultAccount) ?? null
}
