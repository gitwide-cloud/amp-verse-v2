<script lang="ts">
  // Energy 1–10 as ten small bars; unknown energy shows ten dim bars.
  let { value }: { value: number | null | undefined } = $props()
  const level = $derived(value == null || !Number.isFinite(value) ? 0 : Math.round(Math.min(10, Math.max(0, value))))
  // Bars 1–4 blue, 5–7 amber, 8–10 red, as in the designs; unlit bars stay dim.
  const color = (i: number) => i >= level ? 'var(--amp-raised)'
    : i < 4 ? 'var(--amp-info)' : i < 7 ? 'var(--amp-warn)' : 'var(--amp-danger)'
</script>

<div class="bars" role="img" aria-label={level ? `Energy ${level} of 10` : 'Energy unknown'}>
  {#each { length: 10 } as _, i}<span style:background={color(i)}></span>{/each}
</div>

<style>
  .bars { display: flex; gap: 2px; }
  span { width: 5px; height: 14px; border-radius: 2px; }
</style>
