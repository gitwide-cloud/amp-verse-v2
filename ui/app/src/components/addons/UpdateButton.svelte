<script lang="ts" module>
  function amount(n: number, total?: number | null) {
    const bytes = total || n
    const scale = bytes >= 1048576 ? 1048576 : bytes >= 1024 ? 1024 : 1
    const unit = scale === 1 ? 'B' : scale === 1024 ? 'KB' : 'MB'
    const show = (value: number) => +(value / scale).toFixed(scale > 1 && value < scale * 10 ? 1 : 0)
    return `${show(n)}${total ? '/' + show(total) : ''} ${unit}`
  }
</script>

<script lang="ts">
  import { GeniusWorking } from '@amp/kit'
  import type { UpdateProgress as Transfer } from '@amp/api/updater'
  let { label, progress, disabled = false, onclick }: {
    label: string, progress?: Transfer | null, disabled?: boolean, onclick: () => void
  } = $props()
  const received = $derived(progress?.received ?? 0)
  const total = $derived(progress?.total)
  const downloading = $derived(progress?.stage === 'download')
  const pct = $derived(downloading && total ? Math.min(100, Math.floor(received * 100 / total)) : undefined)
  const stage = $derived(downloading ? 'Downloading' : progress?.stage === 'verify' ? 'Verifying' : 'Installing')
</script>

{#if !progress || progress.stage === 'failed'}
  <button class="amp-btn primary action" {disabled} {onclick}>{progress ? 'Retry' : label}</button>
{:else if progress.stage === 'handoff'}
  <span class="action done" role="status">Restart required</span>
{:else}
  <div class="action meter" role="progressbar" aria-label={stage}
    aria-valuenow={pct} aria-valuemin="0" aria-valuemax="100"
    aria-valuetext={downloading ? `${received} bytes${total ? ' of ' + total : ''}` : stage}
    style:--fill={(pct ?? 0) + '%'} class:unknown={pct === undefined}>
    {#if downloading}
      <span class="head" aria-hidden="true"><GeniusWorking size={44} /></span>
      <span class="amount" class:left={(pct ?? 0) >= 50}>
        <strong>{pct === undefined ? 'Downloading' : pct + '%'}</strong>
        {amount(received, total)}
      </span>
    {:else}
      <strong>{stage}…</strong>
    {/if}
  </div>
{/if}

<style>
  .action { box-sizing: border-box; width: min(100%, 212px); flex: none; height: 44px; }
  .done, .meter { display: grid; place-items: center; border-radius: var(--amp-radius); font-size: 14px; }
  .done { color: var(--amp-accent); background: var(--amp-raised); }
  .meter { position: relative; background: linear-gradient(90deg, var(--amp-update-fill) var(--fill), var(--amp-raised) var(--fill)); color: var(--amp-text); }
  .unknown { background: repeating-linear-gradient(110deg, var(--amp-raised) 0 12px, color-mix(in srgb, var(--amp-update-fill) 16%, var(--amp-raised)) 12px 24px); }
  .head {
    position: absolute; left: clamp(0px, calc(var(--fill) - 22px), 100% - 44px); top: 0;
    height: 100%; width: 44px; filter: drop-shadow(0 0 2px var(--amp-on-text)) drop-shadow(0 0 5px var(--amp-update-fill));
  }
  .amount { position: absolute; right: 0; display: grid; justify-items: center; width: calc(50% - 22px);
    font: 600 12px/16px var(--amp-font); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .amount.left { left: 0; color: var(--amp-on-update-fill); }
  .unknown .amount { width: calc(100% - 44px); }
  strong { font-size: 14px; }
</style>
