import { useId, useState } from 'react'
import type { Profile } from './api'
import { Select } from './Select'

const inherit = '__inherit__'

export function DefaultAccountPicker({ accounts, accountId, parent, inheriting, onSave, onError }: {
  accounts: Profile[]
  accountId: string | null
  parent?: boolean
  inheriting?: boolean
  onSave: (accountId: string | null, inheritAccount: boolean) => Promise<void>
  onError: (value: unknown) => void
}) {
  const id = useId()
  const [saving, setSaving] = useState(false)

  async function save(value: string) {
    setSaving(true)
    try { await onSave(value === inherit ? null : value || null, value === inherit) }
    catch (value) { onError(value) }
    finally { setSaving(false) }
  }

  return <>
    <label htmlFor={id}>Default account</label>
    <Select id={id} value={parent && inheriting ? inherit : accountId ?? ''} disabled={saving}
      onChange={event => void save(event.target.value)}>
      {parent && <option value={inherit}>Inherit from parent</option>}
      <option value="">Workspace default</option>
      {accounts.map(account => <option key={account.id} value={account.id}>{account.label}</option>)}
    </Select>
  </>
}
