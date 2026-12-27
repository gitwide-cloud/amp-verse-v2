<script lang="ts">
  // "This PC ▾" in the player bar (issue 360): where the audio plays. This computer's outputs come
  // from the Player; speakers, TVs and other AMP Verse devices come from Cast when it's installed.
  import { Menu, type MenuItem } from '@amp/kit'
  import { call } from '../lib/engine'
  import { installed } from '../lib/modules.svelte'

  interface Named { id: string, name: string }
  interface CastOut { id: string, name: string, active: boolean }
  let button: HTMLButtonElement | undefined = $state()
  let open = $state(false)
  let outs: Named[] = $state([])
  let device = $state('default')
  let casts: CastOut[] = $state([])
  let problem = $state('')

  const label = (id: string) => id === 'default' ? 'This PC' : id === 'null' ? 'No sound' : outs.find(o => o.id === id)?.name ?? id
  const live = $derived(casts.filter(c => c.active))
  const shown = $derived(live.length ? (live.length === 1 ? live[0].name : `${live.length} devices`) : label(device))

  async function load() {
    problem = ''
    try {
      const [named, settings] = await Promise.all([
        call<Named[]>('player', 'outputs_named', {}).catch(async () => (await call<string[]>('player', 'outputs', {})).map(id => ({ id, name: id }))),
        call<{ device_id?: string | null, output?: string | null }>('player', 'settings', {}).catch(() => ({} as { device_id?: string | null })),
      ])
      outs = named.filter(o => o.id !== 'null'); device = settings.device_id ?? 'default'
    } catch (e) { problem = (e as Error).message }
    if (installed.has('cast')) casts = await call<CastOut[]>('cast', 'outputs', {}).catch(() => [])
  }
  $effect(() => { void load() })
  async function pick(id: string) {
    try { await call('player', 'set_output', { device_id: id }); device = id } catch (e) { problem = (e as Error).message }
  }
  async function cast(o: CastOut) {
    try { casts = o.active ? await call<CastOut[]>('cast', 'stop', { output: o.id }) : await call<CastOut[]>('cast', 'start', { outputs: [o.id] }) }
    catch (e) { problem = (e as Error).message }
  }
  const items = (): MenuItem[] => [
    ...outs.map((o, i) => ({ label: (device === o.id ? '✓ ' : '') + (o.id === 'default' ? 'This PC (system default)' : o.name), hint: i === 0 ? 'On this computer' : undefined, onselect: () => pick(o.id) })),
    ...casts.map((c, i) => ({ label: (c.active ? '✓ ' : '') + c.name, hint: i === 0 ? 'Cast to' : undefined, divider: i === 0, onselect: () => cast(c) })),
    ...(problem ? [{ label: problem, disabled: true, divider: true, onselect: () => {} }] : []),
  ]
</script>

<button class="out" bind:this={button} aria-haspopup="menu" aria-expanded={open} aria-label="Plays on {shown}. Change" onclick={() => { open = !open; if (open) void load() }}>
  {shown} ▾
</button>
{#if open && button}<Menu anchor={button} title="Play on" width={280} onclose={() => (open = false)} items={items()} />{/if}

<style>
  .out { height: 34px; padding: 0 12px; border-radius: 9px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: 700 13px var(--amp-font); white-space: nowrap; cursor: pointer; max-width: 160px; overflow: hidden; text-overflow: ellipsis; }
  .out:hover { border-color: var(--amp-accent); }
</style>
