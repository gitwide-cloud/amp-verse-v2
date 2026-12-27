<script lang="ts">
  // Energy 1–10 as five segments in the accent colour (issue 360 song tables).
  let { value }: { value: number | null | undefined } = $props()
  const lit = $derived(value == null || !Number.isFinite(value) ? 0 : Math.round(Math.min(10, Math.max(0, value)) / 2))
</script>

<span class="e5" role="img" aria-label={value == null ? 'Energy unknown' : `Energy ${Math.round(value)} of 10`}>
  {#each { length: 5 } as _, i}<i class:on={i < lit}></i>{/each}
</span>

<style>
  .e5 { display: inline-flex; gap: 2px; }
  i { width: 7px; height: 14px; border-radius: 2px; background: var(--amp-raised); }
  i.on { background: var(--amp-accent); }
</style>
