<script lang="ts">
  // Profiles report linked devices, without connection or sync status.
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

{#if count != null}<a class="sync" href="#/remote">{count} {count === 1 ? 'device' : 'devices'} linked</a>{/if}

<style>
  .sync { display: flex; align-items: center; gap: 6px; padding: 6px 10px; font-size: 13px; color: var(--amp-text-soft); text-decoration: none; }
</style>
