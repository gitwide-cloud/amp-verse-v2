<script lang="ts">
  import { onMount } from 'svelte'
  import { request, subscribe } from '@amp/api'
  import type { Announcement, Manifest } from '@amp/api/types'

  let engines = $state<(Manifest & { state: string })[]>([])
  let engine = $state('core')
  let method = $state('ping')
  let methods = $derived(engines.find(item => item.id === engine)?.methods ?? [])
  let params = $state('{}')
  let reply = $state('')
  let clock = $state('')
  let filter = $state('')
  let messages = $state<Announcement[]>([])

  async function refresh() {
    const result = await request('core', 'manifest', {})
    if ('error' in result) throw new Error(result.error.message)
    engines = result.ok as typeof engines
  }

  function showError(error: unknown) {
    reply = String(error)
  }

  onMount(() => {
    const ready = refresh().then(() =>
      subscribe(engines.flatMap(item => item.topics), message => {
        if (message.topic === 'demo.clock') clock = String((message.data as { unix_ms: number }).unix_ms)
        if (message.topic === 'core.engines') refresh().catch(showError)
        messages = [message, ...messages.slice(0, 99)]
      })
    )
    ready.catch(showError)
    return () => { ready.then(stop => stop()).catch(showError) }
  })

  async function send(id: string, name: string, json: string) {
    try {
      const result = await request(id, name, JSON.parse(json))
      reply = JSON.stringify('ok' in result ? result.ok : result.error)
    } catch (error) {
      showError(error)
    }
  }
</script>

<h1>Engines</h1>
<table>
  <thead><tr><th>Engine</th><th>Version</th><th>State</th></tr></thead>
  <tbody>
    {#each engines as item}
      <tr><td>{item.id}</td><td>{item.version}</td><td>{item.state}</td></tr>
    {/each}
  </tbody>
</table>
<p>Clock <span data-testid="clock">{clock}</span></p>
<button onclick={() => send('demo', 'echo', '{"hello":"v2"}')}>Echo</button>

<h2>Method console</h2>
<label>Engine
  <select value={engine} onchange={event => {
    engine = event.currentTarget.value
    method = methods[0]?.name ?? ''
  }}>
    {#each engines as item}<option value={item.id}>{item.id}</option>{/each}
  </select>
</label>
<label>Method
  <select bind:value={method}>
    {#each methods as item}<option value={item.name}>{item.name}</option>{/each}
  </select>
</label>
<label>JSON params <textarea bind:value={params}></textarea></label>
<button disabled={!methods.length} onclick={() => send(engine, method, params)}>Send</button>
<pre aria-live="polite" data-testid="reply">{reply}</pre>

<h2>Announcements</h2>
<label>Filter by topic <input bind:value={filter}></label>
<ol>
  {#each messages.filter(message => message.topic.includes(filter)) as message}
    <li><code>{JSON.stringify(message)}</code></li>
  {/each}
</ol>
