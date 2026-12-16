import { Shield, ShieldAlert, ShieldCheck } from 'lucide-react'
import type { PermissionMode } from './api'
import { Select } from './Select'

const captions: Record<PermissionMode, string> = {
  ask: 'Ask for approval',
  auto: 'Approve for me',
  full: 'Full access',
}

const descriptions: Record<PermissionMode, string> = {
  ask: 'Ask before actions need elevated permissions',
  auto: 'Codex reviews requests for elevated permissions',
  full: 'Commands and file changes run without sandbox restrictions',
}

export function PermissionSelector({ mode, disabled, onChange }: {
  mode: PermissionMode
  disabled: boolean
  onChange: (mode: PermissionMode) => void
}) {
  const Icon = mode === 'full' ? ShieldAlert : mode === 'auto' ? ShieldCheck : Shield
  return <div className={'permission-control ' + (mode === 'full' ? 'full' : '')}>
    <Icon size={16} aria-hidden="true"/>
    <Select inline aria-label="Global permissions" title={descriptions[mode]} value={mode} disabled={disabled}
      onChange={event => onChange(event.target.value as PermissionMode)}>
      {Object.entries(captions).map(([value, caption]) => <option key={value} value={value}>{caption}</option>)}
    </Select>
  </div>
}
