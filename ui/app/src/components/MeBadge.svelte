<script lang="ts">
  // The profile circle at the top right of the issue 360 mockups: this device's profile, its colour
  // and first letter (or emoji). Hidden when Remote isn't installed or no profile is linked.
  import { call } from '../lib/engine'
  interface Avatar { kind: 'letter' | 'emoji' | 'image', emoji?: string, url?: string }
  interface Profile { name: string, color?: string, avatar?: Avatar, me?: boolean, this_device?: boolean }
  let { size = 32, withName = false }: { size?: number, withName?: boolean } = $props()
  let me = $state<Profile | null>(null)
  $effect(() => {
    call<Profile[] | { profiles: Profile[] }>('remote', 'profiles').then(r => {
      const list = Array.isArray(r) ? r : r.profiles
      me = list.find(p => p.this_device) ?? list.find(p => p.me) ?? null
    }).catch(() => { me = null })
  })
  const letter = $derived(me ? (me.avatar?.kind === 'emoji' && me.avatar.emoji ? me.avatar.emoji : (me.name.trim()[0] ?? '?').toUpperCase()) : '')
</script>

{#if me && withName}<a class="who" href="#/remote"><span class="me" aria-hidden="true" style:--s="{size}px" style:background={me.color || 'var(--amp-accent)'}>{letter}</span>{me.name} ▾</a>
{:else if me}<span class="me" title={me.name} aria-label="Profile: {me.name}" role="img" style:--s="{size}px" style:background={me.color || 'var(--amp-warn)'}>{letter}</span>{/if}

<style>
  .who { display: flex; align-items: center; gap: 10px; height: 42px; padding: 0 6px; color: var(--amp-text); font-weight: 600; font-size: 15px; text-decoration: none; }
  .me { width: var(--s); height: var(--s); border-radius: 50%; color: var(--amp-on-accent); display: grid; place-items: center; font-weight: 800; flex: none; }
</style>
