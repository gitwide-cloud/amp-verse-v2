<script lang="ts">
  // What an add-on asks to do, in plain words, with why. Installed add-ons get a switch per permission.
  import type { PermissionInfo } from '@amp/api/addons'
  import Toggle from '../Toggle.svelte'
  interface Props { permissions: PermissionInfo[], ongrant?: (name: string, on: boolean) => void, busy?: string | null }
  let { permissions, ongrant, busy = null }: Props = $props()
</script>

{#if !permissions.length}
  <p class="none">Asks for no special access.</p>
{:else}
  <ul>
    {#each permissions as p (p.name)}
      <li>
        <div>
          <b>{p.label || p.name}{#if p.new}<span class="new">New</span>{/if}</b>
          {#if p.why}<span>“{p.why}”</span>{/if}
        </div>
        {#if ongrant}<Toggle on={p.granted} label="Allow: {p.label || p.name}" disabled={busy === p.name} onchange={on => ongrant(p.name, on)} />{/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  li { display: flex; align-items: center; gap: 12px; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); }
  li div { flex: 1; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  b { font-size: 13px; }
  span { font-size: 12px; color: var(--amp-text-dim); }
  .new { margin-left: 8px; padding: 1px 6px; border-radius: 6px; font-size: 10px; font-weight: 700; text-transform: uppercase; background: var(--amp-warn); color: var(--amp-bg-deep); }
  .none { margin: 0; font-size: 13px; color: var(--amp-text-dim); }
</style>
