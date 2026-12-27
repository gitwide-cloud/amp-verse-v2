<script lang="ts">
  // AMP⚡ is always followed by a title: VERSE when nothing else fits, else LIBRARY, DJ, LAB…
  // Issue 360 look: Anton, italic, white with an orange bolt.
  let { title = 'VERSE', size = 26 }: { title?: string, size?: number } = $props()
  const long = $derived(title.length >= 9)
</script>

<span class="logo" role="img" aria-label="AMP {title}" style:font-size="{size}px">
  AMP<svg viewBox="0 0 60 100" aria-hidden="true"><path d="M44 0 L10 56 H30 L16 100 L52 40 H32 Z" /></svg><span class="title" class:long>{title}</span>
</span>

<style>
  .logo {
    display: inline-flex; align-items: center; white-space: nowrap; line-height: 1;
    font-family: var(--amp-font-logo, Anton, Impact, sans-serif); font-style: italic; font-weight: 400;
    letter-spacing: .01em; color: var(--amp-text); text-transform: uppercase;
  }
  svg { width: .55em; height: 1em; flex: none; margin: 0 .04em 0 .06em; fill: var(--amp-gold); }
  .title { color: var(--amp-text); }
  .title.long { font-size: .78em; }
</style>
