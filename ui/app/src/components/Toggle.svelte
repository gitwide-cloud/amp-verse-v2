<script lang="ts">
  // An on/off switch. role="switch" so screen readers say "on" or "off".
  interface Props { on: boolean, label: string, disabled?: boolean, onchange: (on: boolean) => void }
  let { on, label, disabled = false, onchange }: Props = $props()
</script>

<button class="toggle" class:on role="switch" aria-checked={on} aria-label={label} {disabled} onclick={() => onchange(!on)}>
  <span class="knob"></span>
</button>

<style>
  .toggle { flex: none; position: relative; width: 42px; height: 24px; border-radius: 12px; border: 1px solid var(--amp-border); background: var(--amp-raised); cursor: pointer; padding: 0; transition: background 140ms; }
  .toggle.on { background: var(--amp-accent); border-color: var(--amp-accent); }
  .toggle:disabled { opacity: .45; cursor: default; }
  .toggle:focus-visible { outline: 2px solid var(--amp-accent); outline-offset: 2px; }
  .knob { position: absolute; top: 2px; left: 2px; width: 18px; height: 18px; border-radius: 50%; background: var(--amp-text); transition: translate 140ms var(--amp-ease-out); }
  .on .knob { translate: 18px 0; background: var(--amp-on-accent); }
</style>
