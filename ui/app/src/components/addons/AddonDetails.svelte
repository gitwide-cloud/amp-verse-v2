<script lang="ts">
  // One installed add-on: what it is, who made it, what it may do (with switches), what it uses,
  // its recent calls, update and remove.
  import { AddonMark, Dialog, Pill } from '@amp/kit'
  import type { AddonCall, AddonInfo } from '@amp/api/addons'
  import Permissions from './Permissions.svelte'
  import { call } from '../../lib/engine'
  import { NOT_SANDBOXED, size, stateText, trustText, warnText } from '../../lib/addons'
  interface Props { addon: AddonInfo | null, onclose: () => void, onupdate: (a: AddonInfo) => void, onremove: (a: AddonInfo) => void, onchanged: () => void, letter?: string }
  let { addon, onclose, onupdate, onremove, onchanged, letter = '' }: Props = $props()
  let calls: AddonCall[] = $state([])
  let busy: string | null = $state(null)
  let problem = $state('')
  $effect(() => {
    const a = addon; calls = []; problem = ''
    if (a) call<AddonCall[]>('addons', 'log', { id: a.id }).then(c => (calls = c.slice(-30).reverse())).catch(() => {})
  })
  async function grant(permission: string, on: boolean) {
    if (!addon) return
    busy = permission; problem = ''
    try { await call('addons', 'grant', { id: addon.id, permission, on }); onchanged() }
    catch (e) { problem = (e as Error).message }
    busy = null
  }
  const when = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit', second: '2-digit' })
  const st = $derived(addon ? stateText(addon) : null)
</script>

<Dialog open={!!addon} title={addon?.name ?? 'Add-on'} {onclose} width={560}>
  {#if addon && st}
    <div class="top">
      {#if letter}<AddonMark letter={letter} size={44} />{/if}
      <Pill tone={st.tone}>{st.text}</Pill>
      <span>Version {addon.version}</span>
      {#if addon.size_bytes}<span>{size(addon.size_bytes)}</span>{/if}
    </div>
    {#if addon.description}<p>{addon.description}</p>{/if}
    <p class="trust" class:official={addon.official}>{trustText(addon)}{#if addon.publisher.url} · <a href={addon.publisher.url} target="_blank" rel="noreferrer noopener">{addon.publisher.name}</a>{/if}</p>
    {#if !addon.official}<p class="warn">{warnText(addon)}</p>{/if}
    {#each addon.warnings as w}<p class="warn">{w}</p>{/each}

    <h3>What it may do</h3>
    <Permissions permissions={addon.permissions} ongrant={grant} {busy} />
    {#if problem}<p class="error" role="alert">{problem}</p>{/if}

    {#if Object.keys(addon.uses).length || addon.needs.length}
      <h3>Works with</h3>
      <ul class="plain">
        {#each Object.entries(addon.uses) as [engine, why]}<li><b>{engine}</b> {why}</li>{/each}
        {#each addon.needs as engine}<li><b>{engine}</b> needs to be installed first</li>{/each}
      </ul>
    {/if}
    {#if addon.skin_parts.length}
      <h3>Parts skins can style</h3>
      <ul class="plain">{#each addon.skin_parts as p}<li><b>{p.name}</b> {p.about}</li>{/each}</ul>
    {/if}

    <h3>Recent activity</h3>
    {#if calls.length}
      <ol class="log">
        {#each calls as c}<li><span>{when(c.unix_ms)}</span><b>{c.method}</b><span class:bad={c.outcome !== 'ok'}>{c.outcome}</span><span>{c.elapsed_ms} ms</span></li>{/each}
      </ol>
    {:else}<p class="dim">Nothing yet.</p>{/if}
  {/if}
  {#snippet actions()}
    {#if addon}
      <button class="amp-btn danger" onclick={() => onremove(addon)}>Remove…</button>
      <span class="grow"></span>
      {#if addon.state === 'update_ready'}<button class="amp-btn primary" onclick={() => onupdate(addon)}>Update</button>{/if}
      <button class="amp-btn" onclick={onclose}>Close</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .top { display: flex; align-items: center; gap: 10px; font-size: 12px; color: var(--amp-text-dim); }
  p { margin: 10px 0 0; font-size: 14px; }
  .trust { font-size: 12px; color: var(--amp-text-dim); }
  .trust.official { color: var(--amp-ok, var(--amp-accent)); }
  .warn { padding: 8px 10px; border-radius: var(--amp-radius-sm); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .error { color: var(--amp-danger-soft); font-size: 13px; }
  h3 { margin: 16px 0 6px; font-size: 13px; color: var(--amp-text-soft); }
  .plain { margin: 0; padding-left: 18px; font-size: 13px; color: var(--amp-text-dim); }
  .plain b { color: var(--amp-text); margin-right: 4px; }
  .log { list-style: none; margin: 0; padding: 0; max-height: 160px; overflow: auto; font-size: 12px; font-variant-numeric: tabular-nums; }
  .log li { display: grid; grid-template-columns: 90px 1fr auto 60px; gap: 8px; padding: 3px 0; border-bottom: 1px solid var(--amp-line); color: var(--amp-text-dim); }
  .log b { color: var(--amp-text); font-weight: 500; }
  .bad { color: var(--amp-danger-soft); }
  .dim { color: var(--amp-text-dim); font-size: 13px; }
  .grow { flex: 1; }
  .danger { color: var(--amp-danger-soft); }
</style>
