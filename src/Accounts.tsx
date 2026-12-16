import { useId, useState } from 'react'
import { ArrowUpRight, CircleUserRound, KeyRound, Plus, RefreshCw, X } from 'lucide-react'
import type { Account, Profile, Quota, Window } from './api'

export type ProfileStatus = { account: Account | null; quota: Quota | null; error: string; loading: boolean }
export type ProfileOperation = 'login' | 'cancelLogin' | 'logout' | 'removeProfile' | 'refresh'

function QuotaWindow({ window }: { window: Window }) {
  const minutes = window.windowDurationMins
  const label = !minutes ? 'Usage window' : minutes % 1440 === 0 ? `${minutes / 1440} d`
    : minutes % 60 === 0 ? `${minutes / 60} h` : `${minutes} min`
  const reset = window.resetsAt != null
    ? new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'short' }).format(window.resetsAt * 1000)
    : null
  return <div className="quota-window">
    <div><span>{label}</span><strong>{Math.round(window.usedPercent)}% used</strong></div>
    <progress max={100} value={window.usedPercent} aria-label={`${label} usage`}/>
    {reset && <small>Resets · {reset}</small>}
  </div>
}

export function Accounts({ profiles, statuses, activeLogin, pending, addProfile, operate, usedProfiles }: {
  profiles: Profile[]
  statuses: Record<string, ProfileStatus>
  activeLogin: string | null
  pending: string | null
  addProfile: (label: string) => Promise<boolean>
  operate: (id: string, operation: ProfileOperation) => void
  usedProfiles: Set<string>
}) {
  const id = useId()
  const [label, setLabel] = useState('')
  const [adding, setAdding] = useState(false)
  return <div className="accounts-scroll">
    <section className="accounts-content" aria-labelledby={`${id}-title`}>
      <header className="page-heading">
        <h1 id={`${id}-title`}>Codex accounts</h1>
        <p>Connect your ChatGPT accounts and check their usage limits.</p>
      </header>
      <form className="profile-form" onSubmit={async event => {
        event.preventDefault()
        if (adding || !label.trim()) return
        setAdding(true)
        try { if (await addProfile(label)) setLabel('') }
        finally { setAdding(false) }
      }}>
        <label htmlFor={`${id}-name`}>Profile name</label>
        <div>
          <input id={`${id}-name`} autoComplete="off" placeholder="e.g. Personal" value={label} maxLength={60}
            onChange={event => setLabel(event.target.value)}/>
          <button type="submit" className="primary-button" disabled={!label.trim() || adding || !!activeLogin || !!pending}>
            <Plus size={16}/> {adding ? 'Creating…' : 'Add account'}
          </button>
        </div>
      </form>
      {profiles.map(profile => {
        const status = statuses[profile.id]
        const connected = !!status?.account
        const busy = pending === profile.id
        const waiting = activeLogin === profile.id
        const quotas = status?.quota
          ? Object.values(status.quota.rateLimitsByLimitId ?? {}).filter(limit => limit.primary || limit.secondary)
          : []
        if (!quotas.length && status?.quota?.rateLimits) quotas.push(status.quota.rateLimits)
        const showDisconnect = connected || !!status?.error
        return <article className="profile" key={profile.id}>
          <div className="profile-heading">
            <div className="account-avatar" aria-hidden="true"><CircleUserRound size={20}/></div>
            <div className="profile-identity">
              <h2>{profile.label}</h2>
              <p>{status?.account?.email ?? profile.email ?? 'ChatGPT'}{status?.account?.workspaceName ? ` · ${status.account.workspaceName}` : ''}</p>
            </div>
            <span className={'profile-state ' + (connected ? 'connected' : '')}><i/>{waiting ? 'Sign-in pending' : connected ? 'Connected' : status?.loading ? 'Checking…' : 'Disconnected'}</span>
          </div>
          {status?.error && <p className="profile-error" role="alert">{status.error}</p>}
          {waiting && <p className="muted" role="status">In your browser, sign in with the ChatGPT account for this profile.</p>}
          {connected && <div className="quota-list">
            {!quotas.length && !status?.loading && <p className="muted">Codex has not reported usage limits for this account.</p>}
            {quotas.map((limit, index) => <div key={limit.limitId ?? index} className="quota-limit">
              {quotas.length > 1 && <h3>{limit.limitName ?? limit.limitId ?? 'Codex'}</h3>}
              {limit.primary && <QuotaWindow window={limit.primary}/>}
              {limit.secondary && <QuotaWindow window={limit.secondary}/>}
            </div>)}
          </div>}
          <div className="profile-actions">
            {waiting
              ? <button className="secondary-button" disabled={busy} onClick={() => operate(profile.id, 'cancelLogin')}><X size={15}/> Cancel sign-in</button>
              : <>
                {!connected && <button className="secondary-button" disabled={!!activeLogin || !!pending}
                  onClick={() => operate(profile.id, 'login')}><ArrowUpRight size={15}/> Connect in browser</button>}
                {connected && <button className="secondary-button" disabled={busy || status?.loading}
                  onClick={() => operate(profile.id, 'refresh')}><RefreshCw size={14}/> Refresh usage</button>}
                {showDisconnect && <button className="text-button" disabled={busy || !!activeLogin}
                  onClick={() => operate(profile.id, 'logout')}>Disconnect</button>}
                {!connected && !usedProfiles.has(profile.id) && <button className="text-button" disabled={busy || !!activeLogin}
                  onClick={() => operate(profile.id, 'removeProfile')}>Remove profile</button>}
              </>}
          </div>
        </article>
      })}
      <p className="account-note"><KeyRound size={15}/> Codex handles sign-in in your browser.</p>
    </section>
  </div>
}
