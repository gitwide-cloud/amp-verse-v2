<script lang="ts">
  // Library's menu icon while Genius is working (issue 360): half brain, half record, the bolt pulses
  // and the record's grooves blink. Still under reduced motion.
  let { size = 20 }: { size?: number } = $props()
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"
  stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d="M12 3.6c-1.4-1.1-3.6-.6-4.1 1.3-2.2.2-3.7 2.1-3.3 4.2-1.4 1-1.6 3.1-.4 4.3-.4 2 1 3.9 3 4 .6 1.9 2.9 3 4.8 2M7.3 8.8c.6-.9 1.5-1.3 2.4-1.3M7.6 15.2c.5.9 1.4 1.4 2.4 1.4M12 3v5.6M12 15.4V21M12 3a9 9 0 0 1 0 18M12 8.6a3.4 3.4 0 1 1 0 6.8 3.4 3.4 0 0 1 0-6.8z" />
  <path class="g1" d="M15.2 6.3a6.6 6.6 0 0 1 3.3 4" />
  <path class="g2" d="M15.2 17.7a6.6 6.6 0 0 0 3.3-4" />
  <path class="bolt" d="M12.7 10.1l-1.6 2.1h1.8l-1.6 2.1" stroke-width="1.6" />
</svg>

<style>
  .bolt { stroke: var(--amp-accent); animation: bolt 1s ease-in-out infinite; }
  .g1, .g2 { animation: groove 1.2s ease-in-out infinite; }
  .g2 { animation-delay: .6s; }
  @keyframes bolt { 0%, 100% { opacity: 1; filter: none } 50% { opacity: .35; filter: drop-shadow(0 0 3px var(--amp-accent)) } }
  @keyframes groove { 0%, 100% { opacity: .25 } 50% { opacity: 1 } }
  @media (prefers-reduced-motion: reduce) { .bolt, .g1, .g2 { animation: none; opacity: 1; } }
</style>
