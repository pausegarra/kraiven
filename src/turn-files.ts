import type { FileChange } from './api'
import type { TimelineTurn } from './thread'

export type ChangedFile = {
  path: string
  relativePath?: string
  diff: string
  added: number
  removed: number
  deleted: boolean
}

export function pathInProject(path: string, root?: string) {
  const prefix = root && (root.endsWith('/') ? root : root + '/')
  const relative = prefix && path.startsWith(prefix) ? path.slice(prefix.length) : path
  const parts = relative.split('/')
  return parts.every(part => part && part !== '.' && part !== '..' && part !== '.git') && !/^[a-zA-Z]:[\\/]/.test(relative)
    ? relative : undefined
}

function numbers(diff: string) {
  let added = 0
  let removed = 0
  let inHunk = false
  for (const line of diff.split('\n')) {
    if (line.startsWith('@@')) inHunk = true
    if (!inHunk) continue
    if (line.startsWith('+')) added += 1
    if (line.startsWith('-')) removed += 1
  }
  return { added, removed }
}

function fileRow(path: string, diff: string, deleted: boolean, root?: string): ChangedFile {
  const relativePath = pathInProject(path, root)
  return { path: relativePath ?? path, relativePath, diff, deleted, ...numbers(diff) }
}

function decodeGitPath(raw: string) {
  if (!raw.startsWith('"')) return raw
  const encoder = new TextEncoder()
  const bytes = []
  const quoted = raw.endsWith('"') ? raw.slice(1, -1) : raw
  for (const match of quoted.matchAll(/\\([0-7]{3}|.)|([^\\]+)/g)) {
    const [, escape, text] = match
    if (text) bytes.push(...encoder.encode(text))
    else if (/^[0-7]{3}$/.test(escape)) bytes.push(parseInt(escape, 8))
    else bytes.push(...encoder.encode(({ t: '\t', r: '\r', n: '\n' } as Record<string, string>)[escape] ?? escape))
  }
  return new TextDecoder().decode(Uint8Array.from(bytes))
}

function diffPaths(diff: string) {
  const lines = diff.split('\n')
  const hunk = lines.findIndex(line => line.startsWith('@@'))
  const metadata = hunk < 0 ? lines : lines.slice(0, hunk)
  const current = metadata.find(line => line.startsWith('+++ '))?.slice(4)
  const previous = metadata.find(line => line.startsWith('--- '))?.slice(4)
  const rename = metadata.find(line => line.startsWith('rename to '))?.slice(10)
  const fallback = lines[0]?.match(/^diff --git (?:"a\/.*?"|a\/.+) ("b\/.*"|b\/.*)$/)?.[1]
  const candidate = current === '/dev/null' ? previous : current ?? rename ?? fallback
  if (!candidate) return null
  const path = decodeGitPath(candidate.split('\t', 1)[0])
  return { path: !current && rename ? path : path.replace(/^[ab]\//, ''), deleted: current === '/dev/null' }
}

function patchText(change: FileChange) {
  const kind = change.kind?.type
  if ((kind !== 'add' && kind !== 'delete') || !change.diff) return change.diff
  const lines = change.diff.replace(/\n$/, '').split('\n')
  // An add or delete item can carry the full file contents in place of a unified diff.
  const header = kind === 'add' ? `@@ -0,0 +1,${lines.length} @@` : `@@ -1,${lines.length} +0,0 @@`
  const prefix = kind === 'add' ? '+' : '-'
  return [header, ...lines.map(line => prefix + line)].join('\n')
}

export function changedFiles(turn: TimelineTurn, root?: string) {
  const files = new Map<string, ChangedFile>()
  for (const item of turn.items) {
    if (item.type !== 'fileChange' || (item.status && item.status !== 'completed')) continue
    for (const change of item.changes ?? []) {
      const renamed = change.kind?.move_path
      if (renamed) files.delete(pathInProject(change.path, root) ?? change.path)
      const row = fileRow(renamed ?? change.path, patchText(change), change.kind?.type === 'delete', root)
      const previous = files.get(row.path)
      if (previous?.diff && row.diff && previous.diff !== row.diff) {
        row.diff = previous.diff + '\n' + row.diff
        row.added += previous.added
        row.removed += previous.removed
      } else if (previous?.diff && !row.diff) {
        row.diff = previous.diff
        row.added = previous.added
        row.removed = previous.removed
      }
      files.set(row.path, row)
    }
  }

  for (const section of turn.diff.split(/(?=^diff --git )/m)) {
    const paths = diffPaths(section)
    if (!paths) continue
    const row = fileRow(paths.path, section, paths.deleted, root)
    files.set(row.path, row)
  }
  return [...files.values()]
}
