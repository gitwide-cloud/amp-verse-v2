<script lang="ts">
  // Content rating as a coloured chip (issue 303): All ages green, Teen yellow, Explicit and Adult red.
  let { rating }: { rating: string | null | undefined } = $props()
  const r = $derived((rating ?? 'unrated').toLowerCase())
  const label = $derived(r === 'all' || r === 'all_ages' ? 'All ages' : r === 'teen' ? 'Teen' : r === 'explicit' ? 'Explicit' : r === 'adult' ? 'Adult' : 'Unrated')
  const tone = $derived(label === 'All ages' ? 'ok' : label === 'Teen' ? 'warn' : label === 'Unrated' ? 'dim' : 'danger')
</script>

<span class="chip {tone}">{label}</span>

<style>
  .chip { display: inline-block; padding: 2px 8px; border-radius: var(--amp-radius-pill); font: 700 11px/1.5 var(--amp-font); white-space: nowrap; }
  .ok { color: var(--amp-ok); background: color-mix(in srgb, var(--amp-ok) 16%, transparent); }
  .warn { color: var(--amp-warn); background: color-mix(in srgb, var(--amp-warn) 16%, transparent); }
  .danger { color: var(--amp-danger-soft); background: color-mix(in srgb, var(--amp-danger) 18%, transparent); }
  .dim { color: var(--amp-text-dim); background: var(--amp-raised-low); }
</style>
