<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog, Pill } from '@amp/kit'
  import type { SongRow as Song, Page } from '@amp/api/library'
  import { call } from '../lib/engine'

  let { stages, refresh, onchanged }: { stages: Map<string, string>, refresh: number, onchanged: () => Promise<void> } = $props()
  type Plan = {
    job: string, bulk_edit: boolean, moves: number, conflicts: number, skipped: number, unchanged: number,
    examples: { from: string, to: string, tag_changes?: { field: string, from: string, to: string }[] }[]
  }
  type Status = { bulk_job?: string, sort: { job: string, state: string, done: number, total: number, failed: number, skipped: number } | null }
  const fields = { artist: 'Artist / Author', album: 'Album / Series', genre: 'Genre', media_kind: 'Media type' }
  type Field = keyof typeof fields
  const keys = Object.keys(fields) as Field[]
  const types = ['music', 'audiobook', 'speech']
  const names = ['{artist} - {title}', '{title}']
  const structures = ['{artist}/{album}', '{artist}', '{genre}/{artist}', '{type}/{artist}']
  const limit = 50, max = 100
  let page = $state.raw<Page>()
  let offset = $state(0), query = $state(''), media = $state(''), filter = $state('All files')
  let problem = $state(''), request = 0
  let selected = $state.raw<Song[]>([])
  let duplicates = $state.raw<Set<string>>()
  let duplicateNote = $state('')
  let status = $state.raw<Status>()
  let denied = $state(''), note = $state(''), busy = $state(false)
  let plan = $state.raw<Plan>()
  let folders = $state<string[]>([]), root = $state(''), folderProblem = $state('')
  let checked = $state<Partial<Record<Field, boolean>>>({})
  let values = $state({ artist: '', album: '', genre: '', media_kind: types[0] })
  function splitPath(path: string) {
    const start = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1
    return { folder: path.slice(0, start), name: path.slice(start) }
  }
  const review = $derived((plan?.examples ?? []).map(item => {
    const before = splitPath(item.from), after = splitPath(item.to)
    const renamed = before.name !== after.name
    const moved = before.folder !== after.folder
    const tags = (item.tag_changes ?? []).filter(t => (t.from ?? '') !== (t.to ?? ''))
    const prefix = renamed && before.name && after.name.endsWith(before.name) ? after.name.slice(0, -before.name.length) : ''
    const actions = [renamed && 'Rename', moved && 'Move', tags.length && 'Edit tags'].filter(Boolean)
    return { before, after, tags, prefix, action: actions.join(' · ') || 'Unchanged',
      placeholder: renamed && after.name.startsWith('Unknown artist - ') && !before.name.startsWith('Unknown artist - ') }
  }))
  const placeholders = $derived(review.filter(r => r.placeholder).length)
  let rename = $state(false), sort = $state(false), pattern = $state(names[0]), structure = $state(structures[0])
  const patch = $derived(Object.fromEntries(keys.filter(k => checked[k]).map(k => [k, values[k].trim()])))
  const running = $derived(status?.sort?.state === 'running')
  const blocked = $derived(!status || busy || running)
  const ids = $derived(new Set(selected.map(s => s.id)))
  const local = (s: Song) => !s.id.startsWith('server:')
  const shown = $derived((page?.songs ?? []).filter(s =>
    (!media || (s.media_kind || 'music') === media) &&
    (filter === 'All files' || (filter === 'Possible duplicates' ? duplicates?.has(s.path) :
      filter === 'Ready' ? ready(s) : !ready(s)))))
  const eligible = $derived(shown.filter(local))
  const count = $derived(eligible.filter(s => ids.has(s.id)).length)
  const first = $derived.by(() => {
    const song = selected[0]
    if (!song?.path) return ''
    const vars: Record<string, string> = { title: song.title, artist: song.artist || '', album: song.album || '',
      genre: song.genre || '', ...patch, type: patch.media_kind || song.media_kind || 'music' }
    const format = (s: string) => s.replace(/\{(\w+)\}/g, (_, k) => vars[k] || 'Unknown')
    const filename = song.path.split(/[\\/]/).pop() || ''
    const folder = sort ? root + '/' + format(structure) + '/' : song.path.slice(0, -filename.length)
    return folder + (rename ? format(pattern) + (filename.match(/\.[^.]+$/)?.[0] ?? '') : filename)
  })

  function ready(song: Song) {
    return !stages.has(song.id) && ['done','yours','new_cues'].includes(song.analysis)
  }
  function label(song: Song) {
    const stage = stages.get(song.id)
    if (song.analysis === 'running') return stage ? 'Running · ' + stage : 'Running'
    if (stage) return stage === 'queued' ? 'Queued' : 'Queued · ' + stage
    if (song.analysis === 'failed') return 'Failed'
    return song.analysis === 'waiting' ? 'Waiting' : 'Done'
  }
  async function load(start: number) {
    const id = ++request
    try {
      const result = await call<Page>('library', 'songs', { query: query.trim(), offset: start, limit })
      if (request !== id) return
      if (start && result.total <= start) return void load(0)
      page = result
      offset = start
      problem = ''
    } catch (e) { if (request === id) problem = (e as Error).message }
  }
  $effect(() => {
    const search = query.trim()
    request++
    const timer = setTimeout(() => void load(0), search ? 250 : 0)
    return () => clearTimeout(timer)
  })
  $effect(() => {
    if (!refresh) return
    const timer = setTimeout(() => void load(offset), 0)
    return () => clearTimeout(timer)
  })
  async function check() {
    try {
      const previous = status?.sort
      const polling = previous?.state === 'running'
      const result = await call<Status>('library', 'organize_status', polling ? {} : { include_bulk: true })
      status = polling && result.sort?.state !== 'running'
        ? await call<Status>('library', 'organize_status', { include_bulk: true })
        : result
      denied = ''
      if (!running && status.sort && (previous?.state === 'running' || busy)) {
        const { done, failed, skipped } = status.sort
        note = (done - failed - skipped) + ' changed · ' + skipped + ' skipped · ' + failed + ' failed'
        await load(offset)
        void onchanged()
      }
    } catch (e) { status = undefined; denied = (e as Error).message }
  }
  onMount(() => { void check() })
  $effect(() => {
    if (status?.sort?.state !== 'running') return
    const timer = setTimeout(check, 1500)
    return () => clearTimeout(timer)
  })
  $effect(() => {
    if (!sort) return
    root = ''
    call<string[]>('library', 'folders').then(list => {
      folders = list
      root = list[0] || ''
      folderProblem = list.length ? '' : 'Add a Library folder first.'
    }).catch(e => folderProblem = e.message)
  })
  async function choose(name: string) {
    filter = name
    if (name !== 'Possible duplicates' || duplicates) return
    duplicateNote = 'Checking fingerprints…'
    try {
      const result = await call<{ limited: boolean, pairs: { first: string, second: string }[] }>('library', 'possible_duplicates')
      duplicates = new Set(result.pairs.flatMap(p => [p.first, p.second]))
      duplicateNote = result.limited ? 'Showing matches from the first 200 pairs.' : ''
    } catch (e) { duplicateNote = (e as Error).message }
  }
  function select(rows: Song[], add: boolean) {
    const changed = new Set(rows.map(s => s.id))
    selected = add ? [...selected, ...rows.filter(s => !ids.has(s.id))] : selected.filter(s => !changed.has(s.id))
    note = ''
  }
  async function preview() {
    if (blocked || !selected.length) return
    for (const key of keys) {
      if (checked[key] && (!patch[key] || new TextEncoder().encode(patch[key]).length > 256)) {
        note = 'Enter a value up to 256 bytes for ' + fields[key] + ' or uncheck it.'
        return
      }
    }
    busy = true
    note = ''
    try {
      const p = await call<Plan>('library', 'organize_plan', {
        kind: 'music', scope: 'ids', ids: [...ids], edit: patch,
        ...(rename ? { rename: pattern } : {}), ...(sort ? { root, sort: structure } : {}),
      })
      if (!p.bulk_edit || !p.job || p.moves > selected.length || p.moves > p.examples.length) {
        note = 'The library could not preview every change. Check for updates before applying.'
        return
      }
      plan = p
    } catch (e) { note = (e as Error).message }
    finally { busy = false }
  }
  async function submit(undo: boolean) {
    const job = undo ? status?.bulk_job : plan?.job
    if (!job || blocked) return
    busy = true
    try {
      if (undo) {
        const result = await call<{ undone: number }>('library', 'organize_undo', { job })
        note = 'Undid changes to ' + result.undone + ' files.'
        await load(offset)
        void onchanged()
      } else {
        await call('library', 'organize_run', { job })
        note = 'Applying changes…'
      }
      selected = []
      checked = {}
      sort = rename = false
      duplicates = undefined
      filter = 'All files'
      await check()
    } catch (e) { note = (e as Error).message }
    finally { plan = undefined; busy = false }
  }
</script>

<div class="bulk">
  <div class="filters">
    {#each ['All files', 'Needs review', 'Possible duplicates', 'Ready'] as f}
      <button class="amp-btn small" aria-pressed={filter === f} onclick={() => choose(f)}>{f}</button>
    {/each}
  </div>
  <div class="layout">
    <section aria-label="Library files">
      <div class="tools">
        <input class="amp-field" type="search" aria-label="Search files" placeholder="Search titles, artists or filenames" bind:value={query} />
        <select class="amp-field" aria-label="Media filter" bind:value={media}>
          <option value="">All media</option>
          {#each types as kind}<option value={kind}>{kind[0].toUpperCase() + kind.slice(1)}</option>{/each}
        </select>
      </div>
      {#if media || filter !== 'All files'}
        <p class="info">Filtering this page. {filter === 'Possible duplicates' ? duplicateNote : ''}</p>
      {/if}
      <div class="file head">
        <input type="checkbox" aria-label="Select visible files" checked={count > 0 && count === eligible.length}
          indeterminate={count > 0 && count < eligible.length}
          disabled={blocked || !eligible.length || selected.length + eligible.length - count > max}
          onchange={e => select(eligible, e.currentTarget.checked)} />
        <span>Title / Artist</span><span class="type">Type</span><span>Genius review</span>
      </div>
      {#if problem}<p role="alert" class="info">{problem} <button class="amp-btn small" onclick={() => load(offset)}>Retry</button></p>{/if}
      {#if !page && !problem}<p class="info">Loading songs…</p>
      {:else if page && !shown.length}<p class="info">{page.total ? 'No matches on this page.' : query ? 'No matching files.' : 'No songs yet.'}</p>
      {/if}
      <ul aria-label="Song analysis status">
        {#each shown as song (song.id)}
          <li class="file" class:chosen={ids.has(song.id)}>
            <input type="checkbox" id={'bulk-' + song.id} checked={ids.has(song.id)} aria-label={'Select ' + song.title}
              disabled={blocked || !local(song) || (selected.length >= max && !ids.has(song.id))}
              onchange={e => select([song], e.currentTarget.checked)} />
            <div>
              <label for={'bulk-' + song.id}><strong>{song.title}</strong>
                <small>{[song.artist, song.album, song.genre].filter(Boolean).join(' · ')}</small>
              </label>
              {#if song.path && local(song)}<details><summary>File location</summary>{song.path}</details>{/if}
              {#if !local(song)}<small>Server file · Read only</small>{/if}
            </div>
            <small class="type">{song.media_kind || 'music'}</small>
            <div class="review">
              <Pill tone={ready(song) ? 'ok' : 'warn'}>{duplicates?.has(song.path) ? 'Possible copy' : label(song)}</Pill>
              {#if song.analysis === 'failed' && song.analysis_error}<small>{song.analysis_error}</small>{/if}
              {#if local(song)}<a href={'#/library/songs/edit/' + encodeURIComponent(song.id)} aria-label={'Edit ' + song.title}>Edit</a>{/if}
            </div>
          </li>
        {/each}
      </ul>
      <footer>
        <b>{count} of {shown.length} visible selected</b>
        <button class="amp-btn small" disabled={!selected.length || busy} onclick={() => select(selected,false)}>Clear selection</button>
      </footer>
      {#if page && page.total > limit}
        <footer>
          <button class="amp-btn small" disabled={!offset} onclick={() => load(Math.max(0, offset - limit))}>Previous</button>
          <span>{offset + 1}–{offset + page.songs.length} of {page.total}</span>
          <button class="amp-btn small" disabled={offset + limit >= page.total} onclick={() => load(offset + limit)}>Next</button>
        </footer>
      {/if}
    </section>

    <aside>
      <div class="line"><h2>Edit selected files</h2><output>{selected.length} selected</output></div>
      {#if denied}
        <p role="alert">Read only. {denied}</p>
        <button class="amp-btn" onclick={check}>Retry</button>
      {:else}
        <small>Only checked fields change. Choose up to {max} local files across pages.</small>
        <small>Tag edits update the Library. Renaming or sorting changes files on disk.</small>
        <fieldset disabled={blocked}>
          {#each keys as k}
            <label><input type="checkbox" bind:checked={checked[k]} />{fields[k]}</label>
            {#if k === 'media_kind'}
              <select class="amp-field" aria-label={fields[k]} bind:value={values[k]} onchange={() => checked[k] = true}>
                {#each types as kind}<option value={kind}>{kind[0].toUpperCase() + kind.slice(1)}</option>{/each}
              </select>
            {:else}
              <input class="amp-field" aria-label={fields[k]} placeholder="Keep existing values" bind:value={values[k]} oninput={() => checked[k] = true} />
            {/if}
          {/each}
          <h2>Filename editor</h2>
          <label><input type="checkbox" bind:checked={rename} />Rename files</label>
          <select class="amp-field" aria-label="Filename format" disabled={!rename} bind:value={pattern}>
            {#each names as name}<option>{name}</option>{/each}
          </select>
          <h2>Sort into folders</h2>
          <label><input type="checkbox" bind:checked={sort} />Organize selected files</label>
          <label for="bulk-root">Library destination</label>
          <select class="amp-field" id="bulk-root" disabled={!sort} bind:value={root}>
            {#each folders as folder}<option>{folder}</option>{/each}
          </select>
          {#if sort && folderProblem}<p role="alert">{folderProblem}</p>{/if}
          <label for="bulk-folders">Folder structure</label>
          <select class="amp-field" id="bulk-folders" disabled={!sort} bind:value={structure}>
            {#each structures as s}<option>{s}</option>{/each}
          </select>
        </fieldset>
        {#if first}<small>First selected file · estimate</small><output>{first}</output>{/if}
        {#if running && status?.sort}<p role="status">Processing {status.sort.done} of {status.sort.total} files…</p>
        {:else if note}<p role="status">{note}</p>{/if}
        <button class="amp-btn primary" onclick={preview} disabled={blocked || !selected.length || (!rename && !sort && !Object.keys(patch).length) || (sort && !root)}>Preview selected changes</button>
        <button class="amp-btn" disabled={blocked || !status?.bulk_job} onclick={() => submit(true)}>Undo last batch</button>
      {/if}
    </aside>
  </div>
</div>

<Dialog open={!!plan} title="Review changes" width={680} onclose={() => { if (!busy) plan = undefined }}>
  {#if plan}
    <p>Selected files across all pages · {plan.moves} to change · {plan.unchanged} unchanged · {plan.skipped} skipped · {plan.conflicts} name conflicts</p>
    {#if placeholders}
      <p class="warning">“Unknown artist - ” will be added to {placeholders} {placeholders === 1 ? 'filename' : 'filenames'}. Go back to enter the artist or choose the title-only format.</p>
    {/if}
    <small>Names use Library tags and your edits. This step doesn’t identify songs.</small>
    {#each review as row}
      <div class="change">
        <b>{row.action}</b>
        {#if row.before.name !== row.after.name}
          {#if row.prefix}<span>Add prefix <strong>“{row.prefix}”</strong></span>{/if}
          <span>Before · {row.before.name}</span>
          <output>After · {row.after.name}</output>
        {:else}
          <span>{row.before.name}</span>
        {/if}
        {#if row.before.folder !== row.after.folder}
          <span>From folder · {row.before.folder}</span>
          <output>To folder · {row.after.folder}</output>
        {:else if row.before.folder}
          <details><summary>File location</summary>{row.before.folder}</details>
        {/if}
        {#each row.tags as tag}
          <output>{fields[tag.field as Field] || tag.field} · {tag.from || 'Empty'} → {tag.to || 'Empty'}</output>
        {/each}
      </div>
    {/each}
  {/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={busy} onclick={() => plan = undefined}>Back</button>
    <button class="amp-btn primary" disabled={blocked || !plan?.moves} onclick={() => submit(false)}>Apply changes</button>
  {/snippet}
</Dialog>

<style>
  .bulk { container-type: inline-size; margin-bottom: 16px; }
  .layout { display: grid; grid-template-columns: minmax(0,1fr) clamp(300px,32%,410px); align-items: start; gap: 16px; }
  .filters, .tools, .line, footer, label { display: flex; align-items: center; gap: 8px; }
  .filters { flex-wrap: wrap; margin-bottom: 12px; }
  .filters button { border-radius: var(--amp-radius-pill); }
  .filters [aria-pressed="true"] { background: var(--amp-selected); border-color: var(--amp-accent); color: var(--amp-accent); }
  section, aside { background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-lg); overflow: hidden; min-width: 0; }
  .tools, .info, footer { padding: 12px 15px; }
  .tools { flex-wrap: wrap; }
  .tools input { flex: 1 1 200px; }
  .amp-field { min-width: 0; max-width: 100%; }
  .tools select { width: auto; }
  ul { list-style: none; margin: 0; padding: 0; max-height: min(74dvh,730px); overflow-y: auto; }
  .file { display: grid; grid-template-columns: 20px minmax(0,1fr) minmax(72px,16%) 122px; gap: 10px; padding: 12px 15px; align-items: center; border-top: 1px solid var(--amp-line); overflow-wrap: anywhere; }
  .head { background: var(--amp-raised-low); font-size: 12px; }
  .chosen { background: color-mix(in srgb,var(--amp-accent) 8%,transparent); box-shadow: inset 3px 0 var(--amp-accent); }
  li label { display: block; cursor: pointer; }
  input[type="checkbox"] { width: 17px; height: 17px; accent-color: var(--amp-accent); flex: none; margin: 0; }
  .type { text-transform: capitalize; }
  small, details, .info { display: block; color: var(--amp-text-muted); font-size: 13px; }
  summary { cursor: pointer; padding: 5px 0; }
  .review { display: grid; justify-items: start; gap: 7px; font-size: 13px; }
  .review :global(span) { white-space: normal; }
  a, output { color: var(--amp-accent); }
  .line, footer { flex-wrap: wrap; justify-content: space-between; }
  footer, fieldset h2, .change { border-top: 1px solid var(--amp-line); font-size: 13px; }
  aside, fieldset, .change { display: grid; gap: 9px; min-width: 0; grid-template-columns: minmax(0,1fr); overflow-wrap: anywhere; }
  aside { font-size: 14px; padding: 16px; }
  fieldset { padding: 0; margin: 0; border: none; }
  h2 { font-size: 17px; margin: 0; }
  fieldset h2 { font-size: 17px; margin-top: 4px; padding-top: 12px; }
  .warning { border-left: 3px solid var(--amp-accent); padding: 8px 12px; overflow-wrap: anywhere; }
  .change strong { color: var(--amp-accent); white-space: pre-wrap; }
  .change { padding: 12px 0; flex: none; }
  @container (max-width: 810px) { .layout { grid-template-columns: minmax(0,1fr); } }
  @container (max-width: 570px) {
    .file { grid-template-columns: 20px minmax(0,1fr) 99px; padding: 10px; gap: 6px; }
    .type { display: none; }
    .review a, summary, fieldset label { padding-block: 9px; }
    ul { max-height: 50dvh; }
  }
</style>
