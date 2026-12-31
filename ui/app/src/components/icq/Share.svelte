<script lang="ts">
  import { Dialog } from '@amp/kit'
  import { call } from '../../lib/engine'
  import { contacts, errorText, icq, type Directory, type Profile } from './api'
  import { encodeShare, type Share } from './share'
  let { kind, title, id = '', text, owner, radio, hidden = false }: Omit<Share, 'id'> & { id?: string, hidden?: boolean } = $props()
  let open = $state(false), busy = $state(false), status = $state(''), peer = $state('')
  let people = $state<Profile[]>([])
  let sender = '', message = ''
  export async function choose() {
    open = busy = true
    peer = status = ''
    people = []
    try {
      const d = await icq<Directory>('directory')
      if (!d.enabled) throw Error('Enable ICQ on your server first.')
      sender = d.me.id
      const links = await contacts()
      people = d.profiles.filter(p => links.some(c => c.accepted &&
        ((c.sender === sender && c.recipient === p.id && (!d.me.child || c.sender_approved) && (!p.child || c.recipient_approved)) ||
         (c.recipient === sender && c.sender === p.id && (!d.me.child || c.recipient_approved) && (!p.child || c.sender_approved)))))
      if (!people.length) throw Error('Add an approved contact in ICQ first.')
      let key = id
      if (kind === 'list') {
        const items = await call<{id:string,kind:string}[]>('remote','share_items',{from_profile:owner ?? sender,refresh:true,wait:true})
        const matches = items.filter(i => ['playlist','crate'].includes(i.kind) && (i.id === id || i.id.endsWith(':' + id)))
        if (matches.length !== 1) throw Error('Sync this list first, then share it from My profile.')
        key = matches[0].id
      }
      message = encodeShare({kind,title,id:key,text,owner,...(radio?{radio:{...radio,feedback:[]}}:{})})
    } catch(e) { people = []; status = errorText(e) }
    finally { busy = false }
  }
  async function recommend() {
    busy = true
    try {
      await icq('recommend',{id,on:true})
      status = 'Added to your profile recommendations.'
    } catch(e) { status = errorText(e) }
    finally { busy = false }
  }
  async function send() {
    busy = true
    try {
      if ((await icq<Directory>('directory')).me.id !== sender) throw Error('Account changed. Reopen Share.')
      await icq('send', {text:message,board:false}, peer)
      people = []
      status = 'Sent in ICQ.'
    } catch(e) { status = errorText(e) }
    finally { busy = false }
  }
</script>
{#if !hidden}<button class="amp-btn small" disabled={busy} onclick={choose}>Share via ICQ</button>{/if}
<Dialog {open} title="Share via ICQ" onclose={() => open = false}>
  <strong>{title}</strong>
  {#if kind === 'book'}
    <p>Anyone who can see your public profile and access this book can see your recommendation.</p>
    <button class="amp-btn small" disabled={busy} onclick={recommend}>Recommend on my profile</button>
  {/if}
  {#if radio}<p>Includes seeds and tuning. Your feedback, history and private sources stay here.</p>{:else if kind === 'note'}<p>{text}</p>{:else}<p>Only a link is sent. Server access rules still apply.</p>{/if}
  {#if people.length}
    <select class="amp-field" aria-label="ICQ contact" bind:value={peer}>
      <option value="">Choose a contact</option>
      {#each people as p}<option value={p.id}>{p.name}{p.uin ? ' #' + p.uin : ''}</option>{/each}
    </select>
  {/if}
  <p role="status">{busy ? 'Please wait…' : status}</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => open = false}>Close</button>
    {#if people.length}<button class="amp-btn primary" disabled={busy || !peer} onclick={send}>Send</button>{/if}
  {/snippet}
</Dialog>