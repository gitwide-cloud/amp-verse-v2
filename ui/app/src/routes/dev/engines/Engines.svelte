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

  let setup = $state<{url:string, setup:string, fingerprint:string} | null>(null)
  let invite = $state<{link:string, qr_svg:string} | null>(null)
  let browserCode = $state('')
  let problem = $state('')
  let clearCode: ReturnType<typeof setTimeout>
  let clearInvite: ReturnType<typeof setTimeout>
  async function pairFor(kind: 'app' | 'browser' | 'status') {
    problem = ''
    const status = await request('server', 'web_status', {})
    if ('error' in status) { problem = status.error.message; return }
    setup = status.ok as NonNullable<typeof setup>
    if (kind === 'status') return
    if (kind === 'app') {
      const result = await request('server', 'pair_start', {controller:true})
      if ('error' in result) { problem = result.error.message; return }
      invite = result.ok as NonNullable<typeof invite>
      clearTimeout(clearInvite)
      clearInvite = setTimeout(() => { invite = null }, 300000)
    } else {
      const result = await request('server', 'web_pair_code', {})
      if ('error' in result) { problem = result.error.message; return }
      browserCode = (result.ok as {code:string}).code
      clearTimeout(clearCode)
      clearCode = setTimeout(() => { browserCode = '' }, 120000)
    }
  }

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

{#if engines.some(e => e.id === 'server') && ['127.0.0.1', 'localhost'].includes(location.hostname) && location.protocol === 'http:'}
  <h1>Pair a device</h1>
  <p>Turn on network access in the server first. Share a one-time code only with the person pairing.</p>
  <button onclick={() => pairFor('status')}>Show web addresses</button>
  <button onclick={() => pairFor('browser')}>New browser code</button>
  <button onclick={() => pairFor('app')}>New Android pairing link</button>
  {#if problem}<p role="alert">{problem}</p>{/if}
  {#if setup}
    <p>Certificate setup <code>{setup.setup}</code> · Player <code>{setup.url}</code></p>
    <p>Check the CA fingerprint on your device before trusting it <code>{setup.fingerprint}</code></p>
  {/if}
  {#if browserCode}<p>Browser code (2 minutes) <strong>{browserCode}</strong></p>{/if}
  {#if invite?.link}
    <p>Scan or copy this private link within 5 minutes.</p>
    <img alt="One-time Android pairing QR" width="250" height="250" src={'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(invite.qr_svg)} />
    <p><input aria-label="Private pairing link" size="90" readonly value={invite.link} onclick={e => e.currentTarget.select()} /></p>
  {/if}
{/if}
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
