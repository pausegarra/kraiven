import { useEffect, useId, useMemo, useState } from 'react'
import { ChartNoAxesColumnIncreasing, RefreshCw, X } from 'lucide-react'
import { errorMessage, getUsage } from './api'
import { Select } from './Select'
import type { Profile, Project, UsageReport, UsageRow } from './api'

type Period = '7' | '30' | '90' | 'all' | 'custom'
type Breakdown = 'agents' | 'projects' | 'accounts' | 'models' | 'dates'
type Range = { start: string; end: string }
type Bucket = Range & { tokens: number }
type Group = { name: string; detail?: string; tokens: number; input: number; output: number; threads: Set<string> }

const DAY_MS = 86_400_000
const numbers = new Intl.NumberFormat('en')
const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 })
const dates = new Intl.DateTimeFormat('en', { month: 'short', day: 'numeric', timeZone: 'UTC' })
const fullDates = new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeZone: 'UTC' })
const breakdowns: Record<Breakdown, string> = { agents: 'Agents', projects: 'Projects', accounts: 'Accounts', models: 'Models', dates: 'Dates' }

function day(milliseconds: number) {
  return new Date(milliseconds).toISOString().slice(0, 10)
}

function daysAgo(days: number): Range {
  const now = new Date()
  const end = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate())
  return { start: day(end - (days - 1) * DAY_MS), end: day(end) }
}

function timestamp(date: string) {
  return Date.parse(date + 'T00:00:00Z')
}

function dateLabel(range: Range) {
  const start = fullDates.format(timestamp(range.start))
  return range.start === range.end ? start : `${start} – ${fullDates.format(timestamp(range.end))}`
}

function chartBuckets(start: string, end: string, rows: UsageRow[]) {
  const startTime = timestamp(start)
  const endTime = timestamp(end)
  const length = Math.round((endTime - startTime) / DAY_MS) + 1
  const stride = Math.max(1, Math.ceil(length / 30))
  const buckets: Bucket[] = Array.from({ length: Math.ceil(length / stride) }, (_, index) => {
    const first = startTime + index * stride * DAY_MS
    return { start: day(first), end: day(Math.min(first + (stride - 1) * DAY_MS, endTime)), tokens: 0 }
  })
  for (const row of rows) {
    const index = Math.floor((timestamp(row.date) - startTime) / DAY_MS / stride)
    if (buckets[index]) buckets[index].tokens += row.tokens.totalTokens
  }
  return { buckets, stride }
}

function roleLabel(role: string) {
  const readable = role.replaceAll('_', ' ')
  return readable.charAt(0).toUpperCase() + readable.slice(1)
}

function totals(rows: UsageRow[]) {
  const sums = { tokens: 0, input: 0, cached: 0, output: 0, reasoning: 0 }
  const chats = new Set<string>()
  const agents = new Set<string>()
  for (const row of rows) {
    sums.tokens += row.tokens.totalTokens
    sums.input += row.tokens.inputTokens
    sums.cached += row.tokens.cachedInputTokens
    sums.output += row.tokens.outputTokens
    sums.reasoning += row.tokens.reasoningOutputTokens
    chats.add(row.chatId)
    if (row.subagent) agents.add(row.threadId)
  }
  return { ...sums, chats: chats.size, agents: agents.size }
}

function summarize(rows: UsageRow[], breakdown: Breakdown, projects: Project[], accounts: Profile[]) {
  const namesByProject = new Map(projects.map(project => [project.id, project.name]))
  const namesByAccount = new Map(accounts.map(profile => [profile.id, profile.label]))
  const groups = new Map<string, Group>()

  for (const row of rows) {
    let identity: { key: string; name: string; detail?: string }
    switch (breakdown) {
      case 'agents':
        identity = row.subagent
          ? { key: row.threadId, name: row.agentName || (row.agentRole ? roleLabel(row.agentRole) : 'Codex subagent'),
              detail: row.agentRole && row.agentName ? roleLabel(row.agentRole) : 'Subagent' }
          : { key: 'main', name: 'Codex', detail: 'Main agent' }
        break
      case 'projects':
        identity = row.projectId === null
          ? { key: 'standalone', name: 'Standalone chats' }
          : { key: row.projectId, name: namesByProject.get(row.projectId) ?? 'Unknown project' }
        break
      case 'accounts':
        identity = { key: row.accountId, name: namesByAccount.get(row.accountId) ?? 'Unknown account' }
        break
      case 'models':
        if (!row.model && !row.tokens.totalTokens) continue
        identity = { key: row.model ?? '', name: row.model ?? 'Unknown model' }
        break
      case 'dates':
        identity = { key: row.date, name: fullDates.format(timestamp(row.date)) }
        break
    }
    const group = groups.get(identity.key) ?? { ...identity, tokens: 0, input: 0, output: 0, threads: new Set<string>() }
    group.tokens += row.tokens.totalTokens
    group.input += row.tokens.inputTokens
    group.output += row.tokens.outputTokens
    group.threads.add(row.threadId)
    groups.set(identity.key, group)
  }

  return [...groups.entries()]
    .sort(([leftKey, left], [rightKey, right]) =>
      breakdown === 'dates' ? rightKey.localeCompare(leftKey)
        : right.tokens - left.tokens || left.name.localeCompare(right.name))
    .map(([id, group]) => ({ id, ...group }))
}

export function Usage({ projects, accounts, revision }: { projects: Project[]; accounts: Profile[]; revision: number }) {
  const id = useId()
  const [report, setReport] = useState<UsageReport | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [refresh, setRefresh] = useState(0)
  const [period, setPeriod] = useState<Period>('30')
  const [custom, setCustom] = useState<Range>(() => daysAgo(30))
  const [account, setAccount] = useState('')
  const [project, setProject] = useState('')
  const [picked, setPicked] = useState<Range | null>(null)
  const [breakdown, setBreakdown] = useState<Breakdown>('agents')
  const [limit, setLimit] = useState(20)
  const periodRange = period === 'custom' ? custom : period === 'all' ? null : daysAgo(Number(period))
  const rangeStart = periodRange?.start ?? ''
  const rangeEnd = periodRange?.end ?? ''
  const invalidRange = !!periodRange && (!rangeStart || !rangeEnd || rangeStart > rangeEnd)

  useEffect(() => {
    let current = true
    setLoading(true)
    setError('')
    getUsage().then(result => {
      if (current) setReport(result)
    }, value => {
      if (current) setError(errorMessage(value))
    }).finally(() => { if (current) setLoading(false) })
    return () => { current = false }
  }, [revision, refresh])

  const rows = useMemo(() => invalidRange ? [] : (report?.rows ?? []).filter(row =>
    (!account || row.accountId === account) && (!project || (row.projectId ?? 'standalone') === project)
    && (!rangeStart || row.date >= rangeStart) && (!rangeEnd || row.date <= rangeEnd)),
  [report, account, project, rangeStart, rangeEnd, invalidRange])
  const overview = useMemo(() => totals(rows), [rows])
  const { buckets, stride } = useMemo(() => {
    if (!rows.length) return { buckets: [], stride: 1 }
    return chartBuckets(rangeStart || rows[0].date, rangeEnd || rows[rows.length - 1].date, rows)
  }, [rangeStart, rangeEnd, rows])
  const maxTokens = Math.max(1, ...buckets.map(bucket => bucket.tokens))
  const tickCount = Math.min(5, buckets.length)
  const ticks = Array.from({ length: tickCount }, (_, index) =>
    tickCount === 1 ? 0 : Math.round(index * (buckets.length - 1) / (tickCount - 1)))
  const items = useMemo(() => summarize(
    picked ? rows.filter(row => row.date >= picked.start && row.date <= picked.end) : rows,
    breakdown, projects, accounts,
  ), [rows, picked, breakdown, projects, accounts])

  function changeFilters() {
    setPicked(null)
    setLimit(20)
  }

  return <div className="usage-scroll">
    <section className="usage-content" aria-labelledby={`${id}-title`}>
      <header className="usage-header">
        <div className="page-heading">
          <h1 id={`${id}-title`}>Usage</h1>
          <p>Token usage from local Codex sessions. Dates are in UTC.</p>
        </div>
        <button className="secondary-button" disabled={loading} onClick={() => setRefresh(count => count + 1)}>
          <RefreshCw size={15}/> Refresh
        </button>
      </header>

      <div className="usage-filters">
        <label>Period
          <Select value={period} onChange={event => {
            setPeriod(event.target.value as Period)
            changeFilters()
          }}>
            <option value="7">Last 7 days</option>
            <option value="30">Last 30 days</option>
            <option value="90">Last 90 days</option>
            <option value="all">All time</option>
            <option value="custom">Custom range</option>
          </Select>
        </label>
        {period === 'custom' && <>
          <label>Start date
            <input type="date" value={custom.start} onChange={event => {
              setCustom({ ...custom, start: event.target.value })
              changeFilters()
            }}/>
          </label>
          <label>End date
            <input type="date" value={custom.end} onChange={event => {
              setCustom({ ...custom, end: event.target.value })
              changeFilters()
            }}/>
          </label>
        </>}
        <label>Account
          <Select value={account} onChange={event => { setAccount(event.target.value); changeFilters() }}>
            <option value="">All accounts</option>
            {accounts.map(profile => <option key={profile.id} value={profile.id}>{profile.label}</option>)}
          </Select>
        </label>
        <label>Project
          <Select value={project} onChange={event => { setProject(event.target.value); changeFilters() }}>
            <option value="">All workspaces</option>
            {!!report?.rows.some(row => row.projectId === null) && <option value="standalone">Standalone chats</option>}
            {projects.map(entry => <option key={entry.id} value={entry.id}>{entry.name}</option>)}
          </Select>
        </label>
      </div>

      {invalidRange && <p className="error-banner" role="alert">Enter a start date and an end date in chronological order.</p>}
      {error && <p className="error-banner" role="alert">Could not read local usage. {error}</p>}
      {!!report?.unreadable && <p className="error-banner" role="status">Some session files could not be read. Totals reflect the files Kraiven could open.</p>}
      <span className="visually-hidden" role="status">{loading ? 'Reading local usage…' : ''}</span>

      {!invalidRange && (rows.length ? <>
        <dl className="usage-metrics">
          <div><dt>Total tokens</dt><dd>{numbers.format(overview.tokens)}</dd></div>
          <div><dt>Input tokens</dt><dd>{numbers.format(overview.input)}</dd><dd className="metric-context">{numbers.format(overview.cached)} cached</dd></div>
          <div><dt>Output tokens</dt><dd>{numbers.format(overview.output)}</dd><dd className="metric-context">{numbers.format(overview.reasoning)} reasoning</dd></div>
          <div><dt>Chats</dt><dd>{numbers.format(overview.chats)}</dd></div>
          <div><dt>Subagents</dt><dd>{numbers.format(overview.agents)}</dd></div>
        </dl>

        <section className="usage-chart-section" aria-labelledby={`${id}-chart-title`}>
          <div className="usage-section-heading">
            <h2 id={`${id}-chart-title`}>{stride === 1 ? 'Daily tokens' : 'Tokens over time'}</h2>
            <span>{dateLabel({ start: buckets[0].start, end: buckets[buckets.length - 1].end })}</span>
          </div>
          <div className="usage-chart">
            <div className="chart-scale" aria-hidden="true">
              <span>{compact.format(maxTokens)}</span>
              <span>{compact.format(maxTokens / 2)}</span>
              <span>0</span>
            </div>
            <div className="chart-plot">
              <div className="chart-rows" aria-hidden="true"><i/><i/><i/></div>
              <div className="chart-bars" role="group" aria-label="Select a date range to inspect its usage">
                {buckets.map(bucket => {
                  const active = picked?.start === bucket.start && picked.end === bucket.end
                  const label = `${dateLabel(bucket)}: ${numbers.format(bucket.tokens)} tokens`
                  return <button key={bucket.start} type="button" className="chart-bar" aria-pressed={active}
                    aria-label={label} title={label} disabled={!bucket.tokens}
                    onClick={() => { setPicked(active ? null : bucket); setLimit(20) }}>
                    <span style={{ height: `${100 * bucket.tokens / maxTokens}%` }}/>
                  </button>
                })}
              </div>
              <div className="chart-axis" aria-hidden="true" style={{ gridTemplateColumns: `repeat(${buckets.length}, minmax(0, 1fr))` }}>
                {ticks.map(index => <span key={index} style={{ gridColumn: index + 1 }}>
                  {dates.format(timestamp(buckets[index].start))}
                </span>)}
              </div>
            </div>
          </div>
        </section>

        <section className="usage-breakdown" aria-labelledby={`${id}-breakdown-title`}>
          <div className="usage-section-heading">
            <h2 id={`${id}-breakdown-title`}>Breakdown</h2>
            {!!picked && <button className="text-button" onClick={() => { setPicked(null); setLimit(20) }}
              aria-label={`Clear selected date range: ${dateLabel(picked)}`}>{dateLabel(picked)} <X size={14}/></button>}
          </div>
          <div className="usage-tabs" role="group" aria-label="Group usage by">
            {(Object.keys(breakdowns) as Breakdown[]).map(key =>
              <button key={key} type="button" aria-pressed={breakdown === key} onClick={() => { setBreakdown(key); setLimit(20) }}>
                {breakdowns[key]}
              </button>)}
          </div>
          {items.length > 0 ? <div className="usage-table-scroll">
            <table className="usage-table" aria-label={`Token usage by ${breakdowns[breakdown].toLowerCase()}`}>
              <thead><tr><th scope="col">{breakdowns[breakdown]}</th><th scope="col">Threads</th>
                <th scope="col">Input</th><th scope="col">Output</th><th scope="col">Total</th></tr></thead>
              <tbody>
                {items.slice(0, limit).map(entry => <tr key={entry.id}>
                  <th scope="row">{entry.name}{entry.detail && <small>{entry.detail}</small>}</th>
                  <td>{numbers.format(entry.threads.size)}</td><td>{numbers.format(entry.input)}</td>
                  <td>{numbers.format(entry.output)}</td><td>{numbers.format(entry.tokens)}</td>
                </tr>)}
              </tbody>
            </table>
          </div> : <p className="panel-note">No data for this breakdown.</p>}
          {items.length > limit && <button className="text-button usage-more" onClick={() => setLimit(count => count + 20)}>Show more</button>}
        </section>
      </> : !error && <div className="usage-empty">
        <ChartNoAxesColumnIncreasing size={23}/>
        <h2>{loading ? 'Reading local usage…' : report?.rows.length ? 'No usage in this range' : 'No local usage yet'}</h2>
        {!loading && <p>{report?.rows.length
          ? 'Try another date range, account, or project.'
          : 'Token counts and subagents appear here after Codex records activity in a Kraiven chat.'}</p>}
      </div>)}
    </section>
  </div>
}
