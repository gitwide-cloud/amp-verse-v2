<script lang="ts">
  // Mixer: per deck high/mid/low EQ, filter and channel fader; the crossfader under them.
  import Fader from './Fader.svelte'
  import { dj } from '../../lib/dj.svelte'
  const db = (v: number) => `${v > 0 ? '+' : ''}${v.toFixed(0)}`
  const BANDS = [[2, 'High'], [1, 'Mid'], [0, 'Low']] as const
  const filterText = (v: number) => Math.abs(v) < 0.02 ? 'Off' : v < 0 ? `LP ${Math.round(-v * 100)}` : `HP ${Math.round(v * 100)}`
</script>

<section data-part="mixer" class="mixer" aria-label="Mixer">
  <div class="channels">
    {#each ['a', 'b'] as const as deck}
      {@const s = dj.deck(deck)}
      <div class="channel" style:--deck="var(--amp-deck-{deck})" role="group" aria-label="Channel {deck.toUpperCase()}">
        <b class="tag">{deck.toUpperCase()}</b>
        <div class="eqs">
          {#each BANDS as [band, name]}
            <Fader vertical size={80} label={name} min={-24} max={12} step={0.5} home={0} value={s?.eq[band] ?? 0}
              tone="var(--deck)" show={db} oninput={v => dj.eq(deck, band, v)} />
          {/each}
        </div>
        <Fader label="Filter" min={-1} max={1} step={0.01} home={0} value={dj.sweep[deck]} tone="var(--deck)" show={filterText}
          oninput={v => dj.filter(deck, Math.abs(v) < 0.03 ? 0 : v)} />
        <Fader vertical size={130} label="Volume" min={0} max={1} step={0.01} value={s?.fader ?? 1} tone="var(--deck)"
          show={v => `${Math.round(v * 100)}`} oninput={v => dj.fader(deck, v)} />
      </div>
    {/each}
  </div>
  <div data-part="crossfader" class="cross">
    <span class="end a">A</span>
    <Fader label="Crossfader" min={-1} max={1} step={0.01} home={0} value={dj.state?.crossfader ?? 0} tone="var(--amp-text-soft)"
      show={v => Math.abs(v) < 0.02 ? 'Centre' : v < 0 ? `A ${Math.round(-v * 100)}` : `B ${Math.round(v * 100)}`}
      oninput={v => dj.crossfader(Math.abs(v) < 0.03 ? 0 : v)} />
    <span class="end b">B</span>
  </div>
</section>

<style>
  .mixer { display: flex; flex-direction: column; gap: 14px; padding: 14px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); min-width: 0; }
  .channels { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .channel { display: flex; flex-direction: column; align-items: center; gap: 12px; padding: 10px 6px; border-radius: var(--amp-radius); background: var(--amp-bg); }
  .tag { color: var(--deck); font-size: 13px; }
  .eqs { display: flex; gap: 2px; }
  .channel :global(.fader:not(.vertical)) { width: 100%; flex-direction: column; gap: 2px; }
  .cross { display: flex; align-items: center; gap: 8px; }
  .cross :global(.fader), .channel :global(.fader:not(.vertical)) { flex: 1; flex-direction: column; align-items: stretch; gap: 2px; text-align: center; }
  .end { font-weight: 800; font-size: 13px; }
  .end.a { color: var(--amp-deck-a); }
  .end.b { color: var(--amp-deck-b); }
</style>
