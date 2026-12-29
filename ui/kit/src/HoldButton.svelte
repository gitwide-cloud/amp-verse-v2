<script lang="ts">
  // Hold to confirm (deletes and other things you can't undo).
  // Press and hold: the fill sweeps across; let go early and it eases back.
  // Keyboard: hold Enter or Space the same way.
  import { onDestroy } from 'svelte'
  import { HOLD_MS, reducedMotion } from './motion'
  interface Props {
    label: string             // "Hold to delete"
    done?: string             // "Deleted"
    tone?: 'danger' | 'accent'
    onconfirm: () => void
  }
  let { label, done = 'Done', tone = 'danger', onconfirm }: Props = $props()

  let progress = $state(0)       // 0..1
  let finished = $state(false)
  let raf = 0, start = 0, from = 0

  onDestroy(() => cancelAnimationFrame(raf))

  function run(target: 0 | 1) {
    cancelAnimationFrame(raf)
    const total = target === 1 ? HOLD_MS : HOLD_MS / 3
    // Motion preferences affect only the fill. Every new press must last a full hold.
    const quiet = reducedMotion()
    from = target === 1 ? 0 : progress
    start = performance.now()
    const step = (now: number) => {
      const t = quiet && target === 0 ? 1 : Math.min(1, Math.max(0, now - start) / total)
      progress = quiet && t < 1 ? 0 : from + (target - from) * t
      if (t < 1) raf = requestAnimationFrame(step)
      else if (target === 1) { finished = true; onconfirm() }
    }
    raf = requestAnimationFrame(step)
  }
  const down = () => { if (!finished) run(1) }
  const up = () => { if (!finished) run(0) }
  const key = (e: KeyboardEvent, pressed: boolean) => {
    if (e.key !== 'Enter' && e.key !== ' ') return
    e.preventDefault()
    if (pressed && !e.repeat) down(); else if (!pressed) up()
  }
</script>

<svelte:window onblur={up} />
<button type="button" class={['hold', tone, { finished }]}
  aria-label={finished ? done : `${label}. Press and hold to confirm.`}
  onblur={up} onpointerdown={e => { if (e.button === 0) down() }} onpointerup={up} onpointerleave={up} onpointercancel={up}
  onkeydown={e => key(e, true)} onkeyup={e => key(e, false)}
  style:--p={progress}>
  <span class="fill" aria-hidden="true"></span>
  <span class="text">{finished ? done : label}</span>
</button>

<style>
  .hold {
    position: relative; overflow: hidden; height: 44px; padding: 0 18px; border-radius: var(--amp-radius);
    font: 700 14px var(--amp-font); cursor: pointer; touch-action: none; user-select: none;
    background: var(--amp-raised-low); border: 1px solid var(--tone); color: var(--tone);
    transition: transform var(--amp-dur-fast) var(--amp-ease-in-out);
  }
  .hold:active { transform: scale(.98); }
  .danger { --tone: var(--amp-danger-soft); --fill: var(--amp-danger); }
  .accent { --tone: var(--amp-accent); --fill: var(--amp-accent); }
  .fill { position: absolute; inset: 0; background: var(--fill); transform-origin: left; transform: scaleX(var(--p)); }
  .text { position: relative; }
  .finished { color: var(--amp-bg); }
  .finished .fill { transform: none; }
</style>
