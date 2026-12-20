<script lang="ts">
  import type { Snippet } from 'svelte'
  type Tone = 'ok' | 'warn' | 'danger' | 'info' | 'muted' | 'accent'
  let { tone = 'muted', children }: { tone?: Tone, children: Snippet } = $props()
</script>

<span class={tone}>{@render children()}</span>

<style>
  span { font-size: 12px; font-weight: 600; padding: 4px 10px; border-radius: var(--amp-radius-pill); white-space: nowrap; }
  .ok { background: #3ddc8422; color: var(--amp-ok-soft); }
  .warn { background: #f59e0b22; color: var(--amp-warn-soft); }
  .danger { background: #ef444422; color: var(--amp-danger-soft); }
  .info { background: #3b82f622; color: #93c5fd; }
  .muted { background: var(--amp-raised); color: var(--amp-text-soft); }
  .accent { background: var(--amp-selected); color: var(--amp-accent); }
</style>
