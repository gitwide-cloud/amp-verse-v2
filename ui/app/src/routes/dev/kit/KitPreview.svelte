<script lang="ts">
  // Dev-only preview of screens and kit pieces with made-up data. Not linked from the app.
  import { HoldButton, Pager, ProgressButton, Stage } from '@amp/kit'
  import Library from '../../../screens/Library.svelte'
  import { fixture } from './fixtures'

  let deleted = $state(false)
  let progress: number | null = $state(null)
  let done = $state(false)
  let timer: ReturnType<typeof setInterval>
  function prepare() {
    progress = 0; done = false
    timer = setInterval(() => {
      progress = Math.min(1, (progress ?? 0) + 0.08)
      if (progress >= 1) { clearInterval(timer); done = true }
    }, 120)
  }
  function cancel() { clearInterval(timer); progress = null }
  const pages = [
    { name: 'Deck A', color: 'var(--amp-accent-yellow)' },
    { name: 'Mixer', color: 'var(--amp-text)' },
    { name: 'Deck B', color: 'var(--amp-accent-cyan)' },
  ]
  let page = $state(0)
</script>

<div class="row"><Stage scene="music"><Library source={fixture} /></Stage></div>

<section class="kit" aria-label="Kit pieces">
  <h2 class="amp-display">Kit pieces</h2>
  <div class="items">
    <div class="item">
      <span class="amp-label">Hold to confirm</span>
      <HoldButton label="Hold to delete" done="Deleted" onconfirm={() => (deleted = true)} />
      <span class="note" data-testid="deleted">{deleted ? 'Song removed' : 'Nothing removed yet'}</span>
    </div>
    <div class="item">
      <span class="amp-label">Button becomes progress</span>
      <ProgressButton {progress} {done} label="Prepare stems" running="Preparing stems" finished="Stems ready ✓" onclick={prepare} oncancel={cancel} />
    </div>
    <div class="item wide">
      <span class="amp-label">Swipe pages (follow-through, rubber band at the ends)</span>
      <div class="phone">
        <Pager {pages} bind:page label="DJ panes">
          {#snippet children(p)}
            <div class="pane" style:color={p.color}>{p.name}</div>
          {/snippet}
        </Pager>
        <div class="dots">{#each pages as p, i}<span class={{ on: i === page }} aria-hidden="true"></span>{/each}</div>
      </div>
    </div>
  </div>
</section>

<style>
  .row { display: flex; flex-wrap: wrap; min-height: 100vh; }
  .kit { padding: 24px; display: flex; flex-direction: column; gap: 16px; }
  h2 { margin: 0; font-size: 22px; }
  .items { display: flex; flex-wrap: wrap; gap: 16px; }
  .item { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 16px; display: flex; flex-direction: column; gap: 10px; align-items: flex-start; }
  .note { color: var(--amp-text-muted); font-size: 13px; }
  .phone { width: 320px; border-radius: 18px; background: var(--amp-bg-deep); overflow: hidden; }
  .pane { height: 160px; display: flex; align-items: center; justify-content: center; font: 700 26px var(--amp-font-display); user-select: none; }
  .dots { display: flex; justify-content: center; gap: 6px; padding: 10px; }
  .dots span { width: 6px; height: 6px; border-radius: 3px; background: var(--amp-border); transition: width var(--amp-dur) var(--amp-ease-in-out); }
  .dots span.on { width: 22px; background: var(--amp-text); }
</style>
