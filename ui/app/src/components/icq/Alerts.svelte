<script lang="ts">
 import { call } from '../../lib/engine'
 import { hostCommand, inApp } from '@amp/api'
 import { roster, profileNotice } from '../../lib/profiles'
 import { unread, refreshCounts, clearCounts } from './unread.svelte'
 let { poll = true }: { poll?: boolean } = $props()
 const requests = $derived(unread.requests)
 const account = $derived($roster.rows?.find(p => p.this_device || p.me)?.id)
 $effect(() => {
   if (!poll || !account) return
   let active = true
   let latest = 0
   unread.requests = 0
   const key = 'amp.icq.pending.' + account
   let seen = new Set<string>()
   try { seen = new Set(JSON.parse(localStorage.getItem(key) ?? '[]')) } catch { /* Private storage is optional. */ }
   const refresh = async () => {
     if (document.hidden) return
     const ticket = ++latest
     void refreshCounts()
     try {
       const rows = await call<{request:string}[]>('icq','requests',{status:'pending'})
       if (!active || ticket !== latest || !Array.isArray(rows)) return
       unread.requests = rows.length
       const fresh = rows.filter(r => !seen.has(r.request))
       seen = new Set(rows.map(r => r.request))
       try { localStorage.setItem(key, JSON.stringify([...seen])) } catch { /* Private storage is optional. */ }
       if (fresh.length && $roster.rows?.find(p => p.id === account)?.notify_requests !== false) {
         const message = `ICQ: ${fresh.length} new access request${fresh.length === 1 ? '' : 's'}`
         profileNotice.set(message)
         if (inApp() && /Android/i.test(navigator.userAgent)) void hostCommand('profile_notice',{message}).catch(() => {})
       }
     } catch { /* Preserve the previous count during a temporary disconnect. */ }
   }
   void refresh()
   const timer = setInterval(refresh, 15000)
   document.addEventListener('visibilitychange',refresh)
   window.addEventListener('online', refresh)
   return () => { active = false; unread.requests = 0; clearInterval(timer); window.removeEventListener('online', refresh); document.removeEventListener('visibilitychange',refresh); clearCounts() }
 })
 const paths = ["M3 5h18v14H3zM3 6l9 7 9-7","M3 4h18v13H11l-5 4v-4H3zM7 9h10M7 13h6","M2 5h8l2 3h10v12H2zM12 10v7m-3-3 3 3 3-3"]
</script>
<span class="alerts">
 {#if requests}<span class="request-alert" role="img" aria-label="{requests} pending playlist or item access requests" title="Access requests">
   <svg width="17" height="17" viewBox="0 0 24 24" stroke="currentColor" stroke-width="1.8" fill="none"><path d="M5 17h14l-2-3V9a5 5 0 0 0-10 0v5zM10 20h4"/></svg><b>{requests > 99 ? '99+' : requests}</b>
 </span>{/if}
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
 .alerts span { position:relative; display:flex; color:inherit }
 b { position:absolute; top:-8px; right:-8px; font:700 10px/15px system-ui; text-align:center; min-width:15px; border-radius:12px; color:var(--amp-on-accent); background:var(--amp-accent) }
 @media(min-width:721px){:global(.rail) .alerts{position:absolute;right:2px;top:4px;padding:0} :global(.rail) .alerts span:not(.request-alert){display:none} :global(nav.folded) .alerts{display:none}}
</style>
