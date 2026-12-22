<script lang="ts">
  // A fader (Pedro prefers faders to knobs). Native range input for keyboard and screen readers.
  // Double-click or press 0 to snap back to `home` (centre detent for EQ, filter and tempo).
  interface Props {
    value: number, min: number, max: number, step?: number, label: string, home?: number,
    vertical?: boolean, tone?: string, show?: (v: number) => string, oninput: (v: number) => void, size?: number,
  }
  let { value, min, max, step = 0.01, label, home, vertical = false, tone = 'var(--amp-accent)', show, oninput, size }: Props = $props()
  const pct = $derived(((value - min) / (max - min)) * 100)
  const homePct = $derived(home == null ? null : ((home - min) / (max - min)) * 100)
  function set(v: number) { oninput(Math.min(max, Math.max(min, v))) }
</script>

<label class="fader" class:vertical style:--tone={tone} style:--from="{Math.min(pct, homePct ?? 0)}%" style:--to="{Math.max(pct, homePct ?? 0)}%" style:--size={size ? `${size}px` : null}>
  <span class="name">{label}</span>
  <span class="track">
    {#if homePct != null}<span class="detent" style:--at="{homePct}%"></span>{/if}
    <input type="range" {min} {max} {step} {value} aria-label={label} aria-valuetext={show?.(value)}
      oninput={e => set(Number(e.currentTarget.value))}
      ondblclick={() => home != null && set(home)}
      onkeydown={e => { if (e.key === '0' && home != null) { e.preventDefault(); set(home) } }} />
  </span>
  {#if show}<span class="value">{show(value)}</span>{/if}
</label>

<style>
  .fader { display: flex; align-items: center; gap: 8px; min-width: 0; font-size: 11px; color: var(--amp-text-dim); user-select: none; }
  .fader.vertical { flex-direction: column; gap: 6px; }
  .name { font-weight: 700; letter-spacing: .06em; text-transform: uppercase; white-space: nowrap; }
  .value { font-variant-numeric: tabular-nums; color: var(--amp-text-soft); min-width: 4ch; text-align: center; }
  .track { position: relative; flex: 1; display: grid; place-items: center; }
  .vertical .track { flex: 0 0 auto; height: var(--size, 150px); width: 34px; }
  .detent { position: absolute; background: var(--amp-text-dim); opacity: .6; pointer-events: none; }
  .fader:not(.vertical) .detent { left: var(--at); top: 50%; width: 2px; height: 16px; translate: -1px -50%; }
  .vertical .detent { bottom: var(--at); left: 50%; height: 2px; width: 22px; translate: -50% 1px; }
  input { -webkit-appearance: none; appearance: none; background: transparent; margin: 0; cursor: pointer; width: 100%; height: 34px; touch-action: none; }
  .vertical input { writing-mode: vertical-lr; direction: rtl; width: 34px; height: 100%; }
  input::-webkit-slider-runnable-track { height: 6px; border-radius: 3px; background: linear-gradient(to right, var(--amp-raised) var(--from), var(--tone) var(--from) var(--to), var(--amp-raised) var(--to)); }
  .vertical input::-webkit-slider-runnable-track { width: 6px; height: 100%; background: linear-gradient(to top, var(--amp-raised) var(--from), var(--tone) var(--from) var(--to), var(--amp-raised) var(--to)); }
  input::-webkit-slider-thumb { -webkit-appearance: none; width: 30px; height: 16px; margin-top: -5px; border-radius: 4px; background: var(--amp-text); border: 2px solid var(--amp-bg-deep); box-shadow: 0 1px 4px rgb(0 0 0 / .5); }
  .vertical input::-webkit-slider-thumb { width: 16px; height: 30px; margin-top: 0; margin-left: -5px; }
  input::-moz-range-track { height: 6px; border-radius: 3px; background: var(--amp-raised); }
  input::-moz-range-progress { height: 6px; border-radius: 3px; background: var(--tone); }
  input::-moz-range-thumb { width: 28px; height: 14px; border-radius: 4px; background: var(--amp-text); border: 2px solid var(--amp-bg-deep); }
  input:focus-visible { outline: 2px solid var(--amp-accent); outline-offset: 2px; border-radius: 4px; }
</style>
