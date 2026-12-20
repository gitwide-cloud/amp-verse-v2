<script lang="ts">
  import Icon, { type IconName } from './Icon.svelte'
  interface Props {
    icon: IconName
    label: string                       // read by screen readers; required
    size?: 36 | 40 | 44
    tone?: 'raised' | 'ghost' | 'accent'
    onclick?: (e: MouseEvent) => void
    element?: HTMLButtonElement
  }
  let { icon, label, size = 40, tone = 'raised', onclick, element = $bindable() }: Props = $props()
</script>

<button bind:this={element} class={tone} aria-label={label} title={label} {onclick}
  style:width="{size}px" style:height="{size}px">
  <Icon name={icon} size={size >= 44 ? 20 : 18} />
</button>

<style>
  button {
    flex: none; border: 0; border-radius: var(--amp-radius); cursor: pointer;
    display: flex; align-items: center; justify-content: center; color: var(--amp-text);
  }
  .raised { background: var(--amp-raised); }
  .ghost { background: transparent; }
  .ghost:hover { background: var(--amp-raised-low); }
  .accent { background: var(--amp-accent); color: var(--amp-bg); }
</style>
