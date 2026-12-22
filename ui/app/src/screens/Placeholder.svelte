<script lang="ts">
  let { title, message = 'This screen is built once its engine lands.' }: { title: string, message?: string } = $props()
</script>

<main>
  <h1 class="amp-display">{title}</h1>
  <p>{message}</p>
</main>

<style>
  main { flex: 999 1 560px; padding: 24px; }
  h1 { font-size: 24px; margin: 0 0 8px; }
  p { color: var(--amp-text-muted); margin: 0; }
</style>
