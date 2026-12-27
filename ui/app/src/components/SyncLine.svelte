<script lang="ts">
  // "● N devices synced" above Settings, as in the issue 360 mockups: the devices linked to the
  // profiles this server knows. Hidden when Remote isn't installed.
  import { call } from '../lib/engine'
  interface Profile { devices?: unknown[] }
  let count = $state<number | null>(null)
  $effect(() => {
    call<Profile[] | { profiles: Profile[] }>('remote', 'profiles').then(r => {
      const list = Array.isArray(r) ? r : r.profiles
      count = list.reduce((n, p) => n + (p.devices?.length ?? 0), 0)
    }).catch(() => { count = null })
  })
</script>

{#if count != null}<a class="sync" href="#/remote"><span class="dot" aria-hidden="true">●</span> {count} {count === 1 ? 'device' : 'devices'} synced</a>{/if}

<style>
  .sync { display: flex; align-items: center; gap: 6px; padding: 6px 10px; font-size: 13px; color: var(--amp-text-soft); text-decoration: none; }
  .dot { color: var(--amp-ok); font-size: 10px; }
</style>
