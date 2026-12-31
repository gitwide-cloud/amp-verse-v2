<script lang="ts">
  import { vote,addHit } from '../lib/radio.svelte'
  import { likes } from '../lib/likes.svelte'
  let {id,song,title,compact=false}:{id:string,song:string,title:string,compact?:boolean}=$props()
  let busy=$state(false), message=$state('')
  async function act(fn:()=>Promise<unknown>,ok:string){
    if(busy)return
    busy=true;message=''
    try{await fn();message=ok}catch(e){message=(e as Error).message}finally{busy=false}
  }
</script>
<div class:compact>
  <button disabled={busy} aria-label="Like for this station" onclick={()=>act(()=>vote(id,song,title,true),'Liked for this station')}>👍</button>
  <button disabled={busy} aria-label="Dislike for this station" onclick={()=>act(()=>vote(id,song,title,false),'Disliked for this station')}>👎</button>
  {#if !compact}
    <button disabled={busy} aria-label="Favorite" aria-pressed={likes.has(song)} onclick={()=>act(()=>likes.toggle(song),'My Shelf updated')}>{likes.has(song)?'❤️':'♡'} Favorite</button>
    <button disabled={busy} onclick={()=>act(()=>addHit(song),'Choose a missing version')}>🔥 Hit List</button>
  {/if}
  {#if busy||message}<button role="status" onclick={()=>message=''}>{busy?'Saving…':message+' ×'}</button>{/if}
</div>
<style>
  div{display:flex;flex-wrap:wrap;gap:6px}button{border:1px solid var(--amp-line);background:var(--amp-panel);border-radius:10px;min-height:40px;color:inherit;cursor:pointer}
  .compact{flex-wrap:nowrap;gap:0}.compact button{border:0;background:none;padding:3px;min-width:32px}
  .compact [role=status]{position:fixed;bottom:var(--amp-phone-bar,90px);left:10px;background:var(--amp-panel);z-index:80;padding:10px}
</style>
