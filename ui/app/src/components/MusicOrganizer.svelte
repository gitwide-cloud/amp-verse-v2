<script lang="ts">
  import { call } from '../lib/engine'
  import SpokenReview from './SpokenReview.svelte'

  let { remote = false, openAnalysis }: { remote?: boolean, openAnalysis?: () => void } = $props()
  type Status = {
    stats: { analysed?: number, waiting: number }
    sort: { kind: string, state: string, done: number, total: number, skipped: number, failed: number } | null
    auto_sorted: number
  }
  type Plan = {
    job: string, moves: number, skipped: number, unchanged: number, conflicts: number, unknown_tags: number,
    examples: { from: string, to: string }[]
  }
  let expanded = $state(false)
  let status = $state<Status>()
  let unavailable = $state('')
  let busy = $state(false)
  let problem = $state('')
  let mode = $state('rename')
  let pattern = $state('{artist} - {title}')
  let plan = $state<Plan>()
  let refreshing = false
  const sort = $derived(status?.sort)
  const running = $derived(status?.sort?.state === 'running')

  async function refresh() {
    if (refreshing) return
    refreshing = true
    try {
      status = remote
        ? await call<Status>('server', 'admin', { engine: 'library', method: 'organize_status', params: {} })
        : await call<Status>('library', 'organize_status')
      unavailable = ''
    } catch (e) { unavailable = (e as Error).message }
    finally { refreshing = false }
  }
  $effect(() => {
    if (!expanded) return
    void refresh()
    const timer = setInterval(() => { if (!document.hidden && !busy) void refresh() }, remote ? 6000 : 3000)
    return () => clearInterval(timer)
  })
  type Matches = {checked:number,limited:boolean,pairs:{first:string,second:string,reason:string}[]}
  let matches = $state<Matches>()
  async function duplicates() {
    problem = ''
    busy = true
    matches = undefined
    try { matches = await call<Matches>('library','possible_duplicates') }
    catch (e) { problem = (e as Error).message }
    finally { busy = false }
  }
  async function review() {
    problem = ''
    plan = undefined
    busy = true
    try {
      plan = await call<Plan>('library', 'organize_plan', {
        kind: 'music', scope: 'analysed', mode, pattern: pattern.trim(), strip_junk: true
      })
    } catch (e) { problem = (e as Error).message }
    finally { busy = false }
  }
  async function apply() {
    if (!plan?.moves || busy || running) return
    matches = undefined
    busy = true
    problem = ''
    try {
      await call('library', 'organize_run', { job: plan.job })
      await refresh()
    } catch (e) { problem = (e as Error).message }
    finally { plan = undefined; busy = false }
  }
</script>

<details bind:open={expanded}>
  <summary>{remote ? 'Server analysis and sorting' : 'Sort analysed music and fix filenames'}</summary>
  {#if expanded}
    {#if unavailable}
      <p role="alert">{unavailable} <button class="amp-btn small" onclick={refresh}>Retry</button></p>
    {:else if status}
      <p>{status.stats.analysed ?? 0} analysed · {status.stats.waiting} waiting · {status.auto_sorted} moved during analysis since startup</p>
      {#if sort}
        <p role="status">{sort.kind} batch · {running ? 'Sorting' : sort.state === 'failed' ? 'Finished with errors' : 'Finished'} · {sort.done} of {sort.total} processed · {sort.skipped} skipped · {sort.failed} failed</p>
        {#if running}<progress value={sort.done} max={sort.total || 1} aria-label="Files processed"></progress>{/if}
      {:else}<p class="amp-help">No batch running.</p>{/if}
    {:else}<p role="status">Checking progress...</p>{/if}
    {#if remote}
      <button class="amp-btn small" onclick={openAnalysis}>Open server analysis</button>
    {:else}
      <SpokenReview />
      <button class="amp-btn small" disabled={busy || running} onclick={duplicates}>Find possible duplicates</button>
      {#if matches}
        <p role="status">Genius · {matches.checked} audio fingerprints · {matches.limited ? 'First ' : ''}{matches.pairs.length} possible matches. Review only. No files changed.</p>
        <ol>{#each matches.pairs as pair}<li><strong>{pair.reason}</strong><br />{pair.first}<br />{pair.second}</li>{/each}</ol>
      {/if}
      <p class="amp-help">Only analysed music in this library is eligible. Review the paths before applying. Embedded tags stay unchanged.</p>
      <div class="options">
        <select class="amp-field" aria-label="How to organise files" disabled={busy || running} bind:value={mode}
          onchange={e => { plan = undefined; pattern = e.currentTarget.value === 'rename' ? '{artist} - {title}' : '{album_artist}/{album}/{track:02} {title}' }}>
          <option value="rename">Fix filenames in place</option>
          <option value="sort">Sort into folders</option>
        </select>
        <input class="amp-field" aria-label="File naming pattern" disabled={busy || running} bind:value={pattern} oninput={() => plan = undefined} />
        <button class="amp-btn" disabled={busy || running || !pattern.trim()} onclick={review}>{busy ? 'Working...' : 'Preview changes'}</button>
      </div>
      {#if problem}<p role="alert">{problem}</p>{/if}
      {#if plan}
        <p>{plan.moves} changes · {plan.unchanged} unchanged · {plan.skipped} skipped · {plan.conflicts} name conflicts · {plan.unknown_tags} unknown tags</p>
        {#if plan.moves > plan.examples.length}<p>Showing the first {plan.examples.length} changes.</p>{/if}
        <ol>{#each plan.examples as item}<li>{item.from}<br /><strong>→ {item.to}</strong></li>{/each}</ol>
        {#if plan.moves}
          <button class="amp-btn primary" disabled={busy || running} onclick={apply}>Apply {plan.moves} file changes</button>
          <button class="amp-btn" disabled={busy} onclick={() => plan = undefined}>Cancel</button>
        {/if}
      {/if}
    {/if}
  {/if}
</details>

<style>
  details { margin: 10px 0; padding: 12px; background: var(--amp-panel); border-radius: var(--amp-radius); overflow-wrap: anywhere; }
  summary { font-weight: 700; cursor: pointer; }
  p, li { font-size: 14px; margin: 10px 0; }
  .options { display: flex; flex-wrap: wrap; gap: 8px; }
  input, select { min-width: 0; max-width: 100%; flex: 1 1 220px; }
  progress { width: 100%; accent-color: var(--amp-accent); }
  ol { max-height: 230px; overflow: auto; padding-inline-start: 28px; }
  strong { color: var(--amp-accent); }
</style>
