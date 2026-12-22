<script lang="ts">
  import type { Snippet } from 'svelte'
  type Tone = 'ok' | 'warn' | 'danger' | 'info' | 'muted' | 'accent'
  let { tone = 'muted', children }: { tone?: Tone, children: Snippet } = $props()
</script>

<span class={tone}>{@render children()}</span>

<style>
  span { font-size: 12px; font-weight: 600; padding: 4px 10px; border-radius: var(--amp-radius-pill); white-space: nowrap; }
  .ok { background: color-mix(in srgb, var(--amp-ok) 14%, transparent); color: var(--amp-ok-soft); }
  .warn { background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); }
  .danger { background: color-mix(in srgb, var(--amp-danger) 14%, transparent); color: var(--amp-danger-soft); }
  .info { background: color-mix(in srgb, var(--amp-info) 14%, transparent); color: var(--amp-info-soft); }
  .muted { background: var(--amp-raised); color: var(--amp-text-soft); }
  .accent { background: var(--amp-selected); color: var(--amp-accent); }
</style>
