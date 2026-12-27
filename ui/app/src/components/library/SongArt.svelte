<script lang="ts">
  // A song's cover, or a steady colour tile with its first letter when there's no artwork.
  import { tileColor } from '../../lib/library'
  let { id, title, art = null, size = 44 }: { id: string, title: string, art?: string | null, size?: number } = $props()
</script>

{#if art}<img src={art} alt="" width={size} height={size} style:width="{size}px" style:height="{size}px" />
{:else}<span class="tile" aria-hidden="true" style:width="{size}px" style:height="{size}px" style:background={tileColor(id)} style:font-size="{Math.round(size * .42)}px">{title.slice(0, 1).toUpperCase()}</span>{/if}

<style>
  img, .tile { flex: none; border-radius: 6px; object-fit: cover; }
  .tile { display: grid; place-items: center; color: var(--amp-text); opacity: .75; font-weight: 800; }
</style>
