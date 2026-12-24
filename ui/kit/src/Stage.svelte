<script lang="ts">
  // Holds the current module. When `scene` changes, the old one steps back and blurs out
  // while the new one opens through a circular mask from wherever you tapped.
  // While a menu or sheet is open, the page behind it blurs and dims. That is done by the open
  // layer's scrim (backdrop-filter), not by a transform or filter here: those would turn every
  // position:fixed piece inside the screen (phone sheets, toasts) into page-relative boxes, which
  // threw the Library song sheet and its ☰ menu to the bottom of the page on phones.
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
  }
  /* Both scenes share one cell during the handover, so nothing jumps. */
  .scene { grid-area: 1 / 1; min-width: 0; display: flex; flex-wrap: wrap; align-items: stretch; }

</style>
