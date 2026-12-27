<script lang="ts">
  import Icon from './Icon.svelte'
  interface Props { value?: string, placeholder?: string, label?: string }
  let { value = $bindable(''), placeholder = 'Search', label = 'Search' }: Props = $props()
</script>

<label data-part="search">
  <span class="icon"><Icon name="search" size={16} stroke={2} /></span>
  <input type="search" bind:value {placeholder} aria-label={label} />
</label>

<style>
  label {
    flex: 1 1 260px; min-height: 40px; max-height: 40px; display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 12px;
    background: var(--amp-field); border-radius: var(--amp-radius);
  }
  label:focus-within { outline: 2px solid var(--amp-accent); outline-offset: 0; }
  .icon { color: var(--amp-text-dim); display: flex; }
  input { flex: 1; min-width: 0; background: none; border: 0; color: var(--amp-text); font: 14px var(--amp-font); outline: none; }
  input::-webkit-search-cancel-button { filter: invert(.7); }
</style>
