<script lang="ts">
 import { roster } from '../../lib/profiles'
 import { unread, refreshCounts, clearCounts } from './unread.svelte'
 const account = $derived($roster.rows?.find(p => p.this_device || p.me)?.id)
 $effect(() => {
   if (!account) return
   void refreshCounts()
   const timer = setInterval(refreshCounts, 15000)
   document.addEventListener('visibilitychange',refreshCounts)
   return () => { clearInterval(timer); document.removeEventListener('visibilitychange',refreshCounts); clearCounts() }
 })
 const paths = ["M3 5h18v14H3zM3 6l9 7 9-7","M3 4h18v13H11l-5 4v-4H3zM7 9h10M7 13h6","M2 5h8l2 3h10v12H2zM12 10v7m-3-3 3 3 3-3"]
</script>
<span class="alerts">
 {#each ['Mail','Forum posts','Files'] as label,i}
   {@const count = unread.rows.reduce((n,r) => n + ((r.board ? 1 : r.file ? 2 : 0) === i ? r.count : 0),0)}
   {#if count}<span role="img" aria-label="{label} · {count} unread" title={label}>
     <svg width="17" height="17" viewBox="0 0 24 24" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linejoin="round"><path d={paths[i]}/></svg>
     <b>{count > 99 ? '99+' : count}</b>
   </span>{/if}
 {/each}
</span>
<style>
 .alerts { display:flex; gap:12px; margin-left:auto; padding-right:6px }
 .alerts span { position:relative; display:flex }
 b { position:absolute; top:-8px; right:-8px; font:700 10px/15px system-ui; text-align:center; min-width:15px; border-radius:12px; color:var(--amp-on-accent); background:var(--amp-accent) }
 @media(min-width:721px){:global(nav.folded) .alerts{display:none}}
</style>