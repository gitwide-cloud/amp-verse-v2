<script lang="ts">
  let { title }: { title: string } = $props()
</script>

<main>
  <h1 class="amp-display">{title}</h1>
  <p>This screen is built once its engine lands.</p>
</main>

<style>
  main { flex: 999 1 560px; padding: 24px; }
  h1 { font-size: 24px; margin: 0 0 8px; }
  p { color: var(--amp-text-muted); margin: 0; }
</style>
