<script lang="ts">
  // If the link to the server drops (server restarted, Wi-Fi blip), cover the screen with the
  // boot animation and "Reconnecting…", try again every 2 s, and step aside when it's back.
  // A short blip (under 1.5 s) shows nothing.
  import { onMount } from 'svelte'
  import { onConnection } from '@amp/api'
  import { call } from '../lib/engine'

  let down = $state(false)
  let tries = $state(0)
  let showTimer: ReturnType<typeof setTimeout> | undefined
  let retry: ReturnType<typeof setInterval> | undefined

  function lost() {
    clearTimeout(showTimer)
    // While the boot screen is still up (the app opened before the server), it shows the waiting;
    // showing this cover too put two animations on screen.
    const show = () => { if (document.getElementById('amp-boot')) showTimer = setTimeout(show, 500); else down = true }
    showTimer = setTimeout(show, 1500)
    clearInterval(retry)
    tries = 0
    retry = setInterval(() => { tries++; void call('core', 'ping').catch(() => {}) }, 2000)
  }
  function back() {
    clearTimeout(showTimer); clearInterval(retry)
    down = false
  }
  onMount(() => {
    const off = onConnection(up => (up ? back() : lost()))
    return () => { off(); clearTimeout(showTimer); clearInterval(retry) }
  })
</script>

{#if down}
  <div class="cover" role="alert" aria-live="assertive">
    <picture><source type="image/webp" srcset="/boot.webp" /><img src="/boot.gif" alt="" /></picture>
    <div class="t">Reconnecting to AMP Verse…</div>
    <div class="s">{tries > 4 ? 'The server isn\'t answering. Check it\'s running, then this reconnects by itself.' : 'Trying again every few seconds.'}</div>
  </div>
{/if}

<style>
  .cover {
    position: fixed; inset: 0; z-index: 9000; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px;
    background: color-mix(in srgb, #030202 88%, transparent); color: #f2d9a8; font: 600 14px var(--amp-font); text-align: center; padding: 20px;
    animation: in 220ms var(--amp-ease-out);
  }
  img { width: min(150px, 34vmin); border-radius: 22%; box-shadow: 0 0 50px #ff9d0022; }
  .s { font-weight: 500; font-size: 13px; color: #c9a56a; max-width: 420px; }
  @keyframes in { from { opacity: 0 } }
  @media (prefers-reduced-motion: reduce) { .cover { animation: none; } img { content: url(/boot-still.png); } }
</style>
