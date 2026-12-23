<script lang="ts">
  // An add-on's icon in the app: its letter and the AMP bolt. Colours come from the skin.
  import { addonIconSvg, type MarkColors } from './addon-mark'
  let { letter, size = 40, label }: { letter: string, size?: number, label?: string } = $props()
  const skin: MarkColors = {
    tileTop: 'var(--amp-raised)', tileBottom: 'var(--amp-bg-deep)', rim: 'var(--amp-gold)',
    chromeTop: 'var(--amp-text)', chromeMid: 'var(--amp-text-muted)', chromeBottom: 'var(--amp-text-soft)', bolt: 'var(--amp-gold)',
  }
  const uid = `am${Math.random().toString(36).slice(2, 8)}`
  const svg = $derived(addonIconSvg(letter, skin, { id: uid }))
</script>

<span class="mark" role={label ? 'img' : undefined} aria-label={label} aria-hidden={label ? undefined : 'true'} style:--s="{size}px">{@html svg}</span>

<style>
  .mark { display: inline-flex; flex: none; width: var(--s); height: var(--s); }
  .mark :global(svg) { width: 100%; height: 100%; }
</style>
