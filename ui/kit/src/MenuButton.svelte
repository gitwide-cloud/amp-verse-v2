<script lang="ts">
  // The ☰ button. Its menu grows out of the middle of the ☰ and stays attached to it.
  import IconButton from './IconButton.svelte'
  import Menu, { type MenuItem } from './Menu.svelte'
  interface Props {
    label: string
    title: string
    subtitle?: string
    swatch?: string
    items: MenuItem[] | (() => MenuItem[])
    size?: 36 | 40 | 44
    tone?: 'raised' | 'ghost'
  }
  let { label, title, subtitle, swatch, items, size = 40, tone = 'raised' }: Props = $props()
  let button: HTMLButtonElement | undefined = $state()
  let open = $state(false)
</script>

<IconButton icon="menu" {label} {size} {tone} bind:element={button} onclick={() => (open = !open)} />
{#if open && button}
  <Menu anchor={button} {title} {subtitle} {swatch}
    items={typeof items === 'function' ? items() : items} onclose={() => (open = false)} />
{/if}
