<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { Dialog, Icon } from '@amp/kit'
  import { errorText, icq, type Directory } from './api'
  import { refreshCounts } from './unread.svelte'

  type Topic = { id:number, name:string }
  type Access = Topic & { members:string[] | null }
  type Thread = { id:number, topic:number, title:string, author:string, pinned:boolean,
    unread:boolean, posts:number, last:string, created:number }
  type Post = { id:number, name:string, body:string, created:number }
  type Index = { topics:Topic[], threads:Thread[], more:boolean }
  let { directory, drafts = $bindable() }: { directory:Directory, drafts:Record<string,string> } = $props()
  const admin = $derived(directory.me.admin && !directory.me.child)
  const people = $derived([directory.me, ...directory.profiles])
  let board = $state<Index>({ topics:[], threads:[], more:false })
  let topic = $state(0)
  let offset = $state(0)
  let query = $state('')
  let thread = $state<Thread>()
  let posts = $state<Post[]>([])
  let hasMore = $state(false)
  let content = $state<HTMLDivElement>()
  let busy = $state(false)
  let loading = $state(true)
  let error = $state('')
  let dialog = $state<'manage'|'compose'>()
  let settings = $state<Access[]>([])
  let editing = $state<number>()
  let name = $state('')
  let restricted = $state(false)
  let members = $state<string[]>([])
  let target = $state(0)
  let title = $state('')
  let sequence = 0
  let timer:ReturnType<typeof setTimeout>

  const forum = <T,>(action:string, args:object = {}) => icq<T>('forum',{ action,...args })
  const time = (seconds:number) => new Date(seconds * 1000).toLocaleString(undefined,{ dateStyle:'short', timeStyle:'short' })
  const topicName = (id:number) => board.topics.find(t => t.id === id)?.name

  async function refresh(scroll = false) {
    clearTimeout(timer)
    const request = ++sequence
    loading = true
    try {
      if (thread) {
        const result = await forum<{posts:Post[],more:boolean}>('posts',{ thread:thread.id, after:posts.at(-1)?.id ?? 0 })
        if (request !== sequence) return
        hasMore = result.more
        if (result.posts.length) {
          posts.push(...result.posts)
          void refreshCounts()
        }
        await tick()
        if (scroll && content) content.scrollTop = content.scrollHeight
      } else {
        const result = await forum<Index>('index',{ topic, offset, search:query })
        if (request !== sequence) return
        board = result
        if (topic && !topicName(topic)) { list(); return }
      }
      if (!dialog && request === sequence) error = ''
    } catch(e) {
      if (request !== sequence) return
      if (thread) posts = []
      else board = { topics:[], threads:[], more:false }
      error = errorText(e)
    } finally {
      if (request === sequence) loading = false
    }
  }

  function list(id = 0, page = 0) {
    thread = undefined
    posts = []
    topic = id
    offset = page
    board.threads = []
    board.more = false
    void refresh()
  }
  function search() {
    clearTimeout(timer)
    sequence++
    loading = true
    timer = setTimeout(() => list(topic), 300)
  }
  function open(row:Thread) {
    posts = []
    thread = row
    void refresh()
  }
  onMount(() => {
    void refresh()
    const interval = setInterval(() => {
      if (!loading && !busy && !dialog && !document.hidden) void refresh()
    },15000)
    return () => { sequence++; clearInterval(interval); clearTimeout(timer) }
  })

  function select(item?:Access) {
    editing = item?.id
    name = item?.name ?? ''
    restricted = !!item?.members
    members = item?.members?.filter(id => people.some(p => p.id === id)) ?? [directory.me.id]
  }
  async function run(action:()=>Promise<void>) {
    if (busy) return
    busy = true
    error = ''
    try { await action() }
    catch(e) { error = errorText(e) }
    finally { busy = false }
  }
  function manage(action?:string, args?:object) {
    void run(async () => {
      if (action) {
        await forum(action,args)
        select()
        list()
      }
      settings = (await forum<{topics:Access[]}>('manage')).topics
      dialog = 'manage'
    })
  }
  function create() {
    void run(async () => {
      const { thread:id } = await forum<{thread:number}>('start',{ topic:target,title,text:drafts.start })
      dialog = undefined
      open({ id, title, topic:target, author:directory.me.name, posts:1,
        pinned:false, unread:false, last:directory.me.name, created:Date.now()/1000 })
      title = ''
      drafts.start = ''
    })
  }
  function reply(id:number) {
    void run(async () => {
      await forum('reply',{ thread:id, text:drafts['forum:'+id] })
      drafts['forum:'+id] = ''
      await refresh(true)
    })
  }
</script>

<div class="forum">
{#if error && !dialog}
  <p role="alert">{error} <button class="amp-btn small" onclick={() => refresh()}>Try again</button></p>
{/if}
{#if thread}
  <div class="bar">
    <button class="amp-btn small" onclick={() => list(topic,offset)} disabled={busy}>← Boards / {topicName(thread.topic)}</button>
    {#if admin}
      {@const row = thread}
      <button class="amp-btn small" disabled={busy} onclick={() => run(async () => {
        await forum('pin',{thread:row.id,pinned:!row.pinned})
        row.pinned = !row.pinned
      })}>{thread.pinned ? 'Unpin' : 'Pin thread'}</button>
    {/if}
  </div>
  <strong>{thread.title}</strong>
  <div class="scroll" bind:this={content}>
    {#each posts as post,i (post.id)}
      <article>
        <span class="initial">{Array.from(post.name)[0]}</span>
        <div><b>{post.name}</b> <small>{time(post.created)} · #{i+1}</small><p>{post.body}</p></div>
      </article>
    {/each}
    {#if loading}<small>Loading posts…</small>
    {:else if hasMore}
      <button class="amp-btn" onclick={() => refresh()}>More posts</button>
    {/if}
  </div>
  {@const id = thread.id}
  <form class="bar" onsubmit={e => {e.preventDefault();reply(id)}}>
    <input class="amp-field" aria-label="Reply" placeholder="Write a reply…" maxlength="2000" bind:value={drafts['forum:'+id]} disabled={busy} />
    <button class="amp-btn primary" disabled={busy || !posts.length || !drafts['forum:'+id]?.trim()}>Post</button>
  </form>
{:else}
  <div class="bar">
    {#if admin}<button class="amp-btn small" disabled={busy} onclick={() => {select();manage()}}><Icon name="settings" size={16}/>Manage topics</button>{/if}
    <button class="amp-btn primary" disabled={!board.topics.length || busy} onclick={() => { target = topic || board.topics[0].id; dialog = 'compose' }}>+ New thread</button>
  </div>
  <input type="search" class="amp-field" aria-label="Search threads and posts" placeholder="Search threads and posts" maxlength="120" bind:value={query} oninput={search}/>
  <div class="topics" role="group" aria-label="Topics">
    <button aria-pressed={!topic} onclick={() => list()}>All threads</button>
    {#each board.topics as t}
      <button aria-pressed={topic === t.id} onclick={() => list(t.id)}>{t.name}</button>
    {/each}
  </div>
  <div class="scroll threads">
    {#each board.threads as row (row.id)}
      <button class="thread" onclick={() => open(row)}>
        <span class="initial">{Array.from(row.author)[0]}</span>
        <span>
          <small>{topicName(row.topic)}{row.pinned ? ' · Pinned' : ''}</small>
          <strong>{row.title}{#if row.unread} <em>New</em>{/if}</strong>
          <small>{row.author} · {row.posts} {row.posts === 1 ? 'post' : 'posts'}</small>
          <small>Last by {row.last} · {time(row.created)}</small>
        </span>
      </button>
    {:else}
      {#if !error}<p>{loading ? 'Loading threads…' : query ? 'No matching threads.' : 'No threads yet.'}</p>{/if}
    {/each}
    {#if offset}<button class="amp-btn small" onclick={() => list(topic,offset-50)}>Previous</button>{/if}
    {#if board.more}<button class="amp-btn small" onclick={() => list(topic,offset+50)}>Next</button>{/if}
  </div>
{/if}
</div>
{#if dialog}
  <Dialog open={true} title={dialog === 'manage' ? 'Manage topics' : 'New thread'} onclose={() => { if (!busy) dialog = undefined }}>
    {#if dialog === 'manage'}
      <div class="options">
        {#each settings as t,i}
          <div class="bar">
            <button class="name" aria-pressed={editing === t.id} onclick={() => select(t)}>{t.name}<small>{t.members ? 'Selected profiles' : 'Public'}</small></button>
            <button class="amp-btn small" aria-label="Move {t.name} up" disabled={busy || !i} onclick={() => manage('move_topic',{topic:t.id})}>↑</button>
            <button class="amp-btn small" disabled={busy} onclick={() => select(t)}>Edit</button>
          </div>
        {/each}
      </div>
      <form class="editor" onsubmit={e => {
        e.preventDefault()
        manage('save_topic',{topic:editing,name,members:restricted ? members : null})
      }}>
        <label>{editing ? 'Edit topic' : 'Add topic'}
          <input class="amp-field" required maxlength="40" placeholder="Topic name" bind:value={name} />
        </label>
        <small>Everyone who can see this topic can start threads and reply. Access changes apply to existing posts too.</small>
        <label><input type="radio" bind:group={restricted} value={false}/> Public · All paired profiles</label>
        <label><input type="radio" bind:group={restricted} value={true}/> Selected profiles only</label>
        {#if restricted}
          <div class="options">
            {#each people as person}
              <label><input type="checkbox" bind:group={members} value={person.id} /> {person.name}{person.uin ? ' #' + person.uin : ''}</label>
            {/each}
          </div>
        {/if}
        <div class="bar">
          <button class="amp-btn primary" disabled={busy || !name.trim() || restricted && !members.length}>{editing ? 'Save changes' : 'Add topic'}</button>
          {#if editing}
            <button type="button" class="amp-btn" onclick={() => select()}>Cancel</button>
            <button type="button" class="amp-btn danger" disabled={busy} onclick={() => manage('remove_topic',{topic:editing})}>Remove empty topic</button>
          {/if}
        </div>
      </form>
    {:else}
      <form class="editor" onsubmit={e => {e.preventDefault();create()}}>
        <label>Topic
          <select class="amp-field" bind:value={target}>
            {#each board.topics as t}<option value={t.id}>{t.name}</option>{/each}
          </select>
        </label>
        <label>Thread title<input class="amp-field" required maxlength="120" bind:value={title}/></label>
        <label>First post<textarea class="amp-field" required rows="5" maxlength="2000" bind:value={drafts.start}></textarea></label>
        <button class="amp-btn primary" disabled={busy || !title.trim() || !drafts.start?.trim()}>Create thread</button>
      </form>
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
  </Dialog>
{/if}

<style>
  .forum, .editor { display:flex; flex-direction:column; gap:10px; min-height:0; overflow-wrap:anywhere }
  .forum { padding:12px; flex:1 }
  .bar, .topics { display:flex; gap:6px; align-items:center; flex-wrap:wrap; flex:none }
  .bar { justify-content:space-between }
  form.bar { flex-wrap:nowrap }
  .bar input, .name { flex:1; min-width:0 }
  .topics { flex-wrap:nowrap; overflow-x:auto; padding-bottom:4px }
  .thread, .name, .topics button { appearance:none; background:transparent; border:0; color:var(--amp-text); font:inherit; cursor:pointer }
  .topics button { white-space:nowrap; padding:9px 12px; border:1px solid var(--amp-line); border-radius:20px }
  .scroll, .options { min-height:0; overflow:auto; flex:1 }
  .thread, article { display:flex; gap:10px; align-items:flex-start; border-bottom:1px solid var(--amp-line); width:100%; padding:14px 4px }
  .threads { padding:4px 5px 10px }
  .thread {
    padding:13px 12px;
    border:1px solid color-mix(in srgb, var(--amp-accent) 32%, var(--amp-border));
    border-radius:12px;
    background:linear-gradient(110deg, color-mix(in srgb, var(--amp-accent) 8%, var(--amp-panel)), var(--amp-field));
    box-shadow:0 3px 7px -2px var(--amp-scrim);
  }
  .thread + .thread { margin-top:10px }
  .thread:hover, .thread:focus-visible { border-color:var(--amp-accent) }
  .name, .thread { text-align:left; overflow-wrap:anywhere; justify-content:flex-start }
  .name { display:block; padding:8px }
  .initial { display:grid; place-items:center; width:34px; height:34px; flex:none; border-radius:50%; background:var(--amp-raised); color:var(--amp-accent) }
  .topics button:hover, .name:hover, button[aria-pressed=true] { background:color-mix(in srgb,var(--amp-accent) 12%,transparent) }
  button[aria-pressed=true], em { color:var(--amp-accent); font-style:normal }
  strong, small, label { display:block; line-height:1.5 }
  article p { white-space:pre-wrap; margin:6px 0 0 }
  small { color:var(--amp-text-soft) }
  .options { max-height:28vh; flex:auto; margin-bottom:12px }
  .options label { padding:6px }
  input:is([type=checkbox],[type=radio]) { accent-color:var(--amp-accent) }
  .amp-field { width:100%; min-width:0; flex:none }
  textarea { min-height:120px; resize:vertical }
  [role=alert] { margin:6px 0; color:var(--amp-danger) }
</style>
