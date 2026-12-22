<script lang="ts">
  // AMP⚡ is always followed by a title: VERSE when nothing else fits, else LIBRARY, DJ, LAB…
  let { title = 'VERSE', size = 26 }: { title?: string, size?: number } = $props()
  const long = $derived(title.length >= 9)
</script>

<span class="logo" role="img" aria-label="AMP {title}" style:font-size="{size}px">
  AMP<svg viewBox="0 0 60 100" aria-hidden="true"><path d="M44 0 L10 56 H30 L16 100 L52 40 H32 Z" /></svg>
  <span class="title" class:long>{title}</span>
</span>

<style>
  .logo {
    display: inline-flex; align-items: center; white-space: nowrap; line-height: 1;
    font-family: Saira, var(--amp-font-display), sans-serif; font-style: italic; font-weight: 900;
    letter-spacing: .04em; color: var(--amp-text);
  }
  svg { width: .62em; height: 1.04em; flex: none; margin-left: .08em; fill: var(--amp-gold, #ffd229); }
  .title { font-weight: 800; font-size: .6em; letter-spacing: .13em; color: var(--amp-text-soft); margin-left: .3em; }
  .title.long { font-size: .5em; letter-spacing: .06em; }
</style>
