<script lang="ts">
  // Holds the current module. When `scene` changes, the old one steps back and blurs out
  // while the new one opens through a circular mask from wherever you tapped.
  // While a menu or sheet is open the whole stage steps back (see focusStage).
  import type { Snippet } from 'svelte'
  import { stageIn, stageOut } from './motion'

  let { scene, children }: { scene: unknown, children: Snippet } = $props()
</script>

<div class="stage" data-part="stage">
  {#key scene}
    <div class="scene" data-part="screen" data-screen={String(scene)} in:stageIn out:stageOut>{@render children()}</div>
  {/key}
</div>

<style>
  .stage {
    flex: 1 1 600px; min-width: 0; display: grid; isolation: isolate;
    transition: transform var(--amp-dur-slow) var(--amp-ease-in-out),
                filter var(--amp-dur-slow) var(--amp-ease-in-out);
  }
  /* Both scenes share one cell during the handover, so nothing jumps. */
  .scene { grid-area: 1 / 1; min-width: 0; display: flex; flex-wrap: wrap; align-items: stretch; }
  :global(html[data-amp-focus]) .stage {
    transform: scale(var(--amp-focus-scale)); filter: blur(var(--amp-focus-blur)) brightness(.75);
  }
  @media (prefers-reduced-motion: reduce) {
    .stage { transition: none; }
    :global(html[data-amp-focus]) .stage { transform: none; filter: brightness(.75); }
  }
</style>
