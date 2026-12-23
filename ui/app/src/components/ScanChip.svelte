<script lang="ts">
  // Small progress chip while folders scan in the background; a short "done" line after.
  import { folderName, scans } from '../lib/scans.svelte'
  const job = $derived(scans.running[0])
  const more = $derived(Math.max(0, scans.running.length - 1))
  const pct = $derived(job && job.done !== null && job.total ? Math.min(100, (job.done / job.total) * 100) : null)
  const fmt = (n: number) => n.toLocaleString()
</script>

{#if job}
  <a class="chip" href="#/library/folders" data-part="toast" role="status" aria-live="polite">
    <span class="spin" aria-hidden="true"></span>
    <span class="txt">Scanning {folderName(job.folder)}{job.done !== null && job.total ? ` · ${fmt(job.done)} of ${fmt(job.total)}` : job.state === 'counting' ? ' · counting files' : ''}{more ? ` · ${more} more waiting` : ''}</span>
    {#if pct !== null}<span class="bar" aria-hidden="true"><span style:width="{pct}%"></span></span>{/if}
  </a>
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
  .txt { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .spin { width: 14px; height: 14px; flex: none; border-radius: 50%; border: 2px solid var(--amp-border); border-top-color: var(--amp-accent); animation: turn 900ms linear infinite; }
  .bar { width: 70px; height: 4px; flex: none; border-radius: 2px; background: var(--amp-field); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); transition: width var(--amp-dur) linear; }
  @keyframes turn { to { transform: rotate(360deg) } }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) } }
  @media (prefers-reduced-motion: reduce) { .spin { animation: none; } .chip { animation: none; } }
</style>
