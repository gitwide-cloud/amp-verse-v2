<script lang="ts">
  // Small progress chip while folders scan in the background; a short "done" line after.
  import { folderName, scans } from '../lib/scans.svelte'
  const job = $derived(scans.running[0])
  const more = $derived(Math.max(0, scans.running.length - 1))
  const pct = $derived(job && job.done !== null && job.total ? Math.min(100, (job.done / job.total) * 100) : null)
  const fmt = (n: number) => n.toLocaleString()

  // Scanning only looks at what's there. When it finds new songs, offer what to do next and wait
  // for an answer: nothing is analysed or moved by itself.
  import { call } from '../lib/engine'
  import { inApp } from '@amp/api'
  const phone = inApp() && /Android/i.test(navigator.userAgent)
  let offer: { folder: string, added: number } | null = $state(null)
  let said = $state('')
  $effect(() => {
    const f = scans.finished
    if (f?.state === 'done' && f.added) { offer = { folder: f.folder, added: f.added }; said = '' }
  })
  async function analyse() {
    try {
      const r = await call<{ songs: number }>('genius', 'analyze', { scope: 'all_unanalysed', level: 'basic' })
      said = `Analysing ${fmt(r.songs ?? offer?.added ?? 0)} songs in the background.`
    } catch (e) { said = phone ? 'Your AMP Verse PC or server analyses them when this phone syncs with it.' : (e as Error).message }
    setTimeout(() => (offer = null), 4000)
  }
</script>

{#if job}
  <a class="chip" href="#/library/folders" data-part="toast" role="status" aria-live="polite">
    <span class="spin" aria-hidden="true"></span>
    <span class="txt">Scanning {folderName(job.folder)}{job.done !== null && job.total ? ` · ${fmt(job.done)} of ${fmt(job.total)}` : job.state === 'counting' ? ' · counting files' : ''}{more ? ` · ${more} more waiting` : ''}</span>
    {#if pct !== null}<span class="bar" aria-hidden="true"><span style:width="{pct}%"></span></span>{/if}
  </a>
{:else if offer}
  <div class="chip offer" data-part="toast" role="status" aria-live="polite">
    <span class="txt">{said || `Found ${fmt(offer.added)} new ${offer.added === 1 ? 'song' : 'songs'} in ${folderName(offer.folder)}. What next?`}</span>
    {#if !said}
      <div class="acts">
        <button class="amp-btn small primary" onclick={analyse}>{phone ? 'Analyse on my PC or server' : 'Analyse'}</button>
        <a class="amp-btn small" href="#/library/tools" onclick={() => (offer = null)}>Organise…</a>
        <a class="amp-btn small" href="#/library/songs" onclick={() => (offer = null)}>See them</a>
        <button class="amp-btn small" onclick={() => (offer = null)}>Later</button>
      </div>
    {/if}
  </div>
{:else if scans.finished}
  <div class="chip" data-part="toast" role="status" aria-live="polite">
    <span class="txt">{scans.finished.state === 'done' ? `Scanned ${folderName(scans.finished.folder)}${scans.finished.added ? ` · ${fmt(scans.finished.added)} new songs` : ''}` : scans.finished.state === 'cancelled' ? `Stopped scanning ${folderName(scans.finished.folder)}` : `Couldn't scan ${folderName(scans.finished.folder)}${scans.finished.message ? `: ${scans.finished.message}` : ''}`}</span>
  </div>
{/if}

<style>
  .chip {
    position: fixed; right: 16px; bottom: calc(var(--amp-playerbar-h, 84px) + 12px + var(--amp-safe-bottom, 0px)); z-index: 30;
    display: flex; align-items: center; gap: 10px; max-width: min(440px, calc(100vw - 32px));
    padding: 9px 14px; border-radius: var(--amp-radius-pill); background: var(--amp-raised); color: var(--amp-text);
    box-shadow: var(--amp-shadow-menu); font: 600 13px var(--amp-font); text-decoration: none;
    animation: rise var(--amp-dur) var(--amp-ease-out);
  }
  .offer { flex-direction: column; align-items: stretch; border-radius: var(--amp-radius-lg); white-space: normal; }
  .offer .txt { white-space: normal; }
  .acts { display: flex; flex-wrap: wrap; gap: 6px; }
  .acts .amp-btn { text-decoration: none; }
  .txt { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .spin { width: 14px; height: 14px; flex: none; border-radius: 50%; border: 2px solid var(--amp-border); border-top-color: var(--amp-accent); animation: turn 900ms linear infinite; }
  .bar { width: 70px; height: 4px; flex: none; border-radius: 2px; background: var(--amp-field); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); transition: width var(--amp-dur) linear; }
  @keyframes turn { to { transform: rotate(360deg) } }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) } }
  @media (prefers-reduced-motion: reduce) { .spin { animation: none; } .chip { animation: none; } }
</style>
