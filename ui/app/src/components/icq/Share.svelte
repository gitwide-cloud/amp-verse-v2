<script lang="ts">
  import { Dialog } from '@amp/kit'
  import type { Profile as LinkedProfile } from '../../lib/profiles'
  import { call } from '../../lib/engine'
  import { contacts, errorText, icq, type Directory, type Profile } from './api'
  import { encodeShare, type Share } from './share'
  let { kind, title, id = '', text, owner, radio, hidden = false }: Omit<Share, 'id'> & { id?: string, hidden?: boolean } = $props()
  let open = $state(false), busy = $state(false), status = $state(''), peer = $state('')
  let people = $state<Profile[]>([])
  let sender = '', message = $state('')
  let attempt = 0
  let waiting = $state(false)
  $effect(() => {
    if (!open || !waiting || busy) return
    const timer = setTimeout(() => void prepare(), 30000)
    return () => clearTimeout(timer)
  })
  async function prepare(ticket = ++attempt) {
    waiting = false
    busy = true
    status = message = ''
    try {
      let key = id
      if (kind === 'list') {
        const items = await call<{id:string,kind:string}[]>('remote','share_items',{from_profile:owner ?? sender,refresh:true,wait:true})
        if (ticket !== attempt) return
        const lists = items.filter(i => ['playlist','crate'].includes(i.kind))
        let match = lists.find(i => i.id === id)
        if (!match && !owner) {
          const copies = lists.filter(i => i.id.endsWith(':' + id))
          if (copies.length === 1) match = copies[0]
          if (copies.length > 1) {
            const result = await call<LinkedProfile[] | {profiles:LinkedProfile[]}>('remote','profiles',{})
            const device = (Array.isArray(result) ? result : result.profiles).find(p => p.id === sender)?.devices?.find(d => d.this)?.id
            match = copies.find(i => device && i.id === device + ':' + id)
            if (!match) throw Error('Copies exist on several devices. Choose the device under My profile, then share its copy.')
          }
        }
        if (!match) {
          waiting = true
          throw Error('Waiting for this list to sync. Checking again in 30 seconds.')
        }
        key = match.id
      }
      if (ticket === attempt) message = encodeShare({kind,title,id:key,text,owner,...(radio?{radio:{...radio,feedback:[]}}:{})})
    } catch(e) { if (ticket === attempt) status = errorText(e) }
    finally { if (ticket === attempt) busy = false }
  }
  export async function choose() {
    const ticket = ++attempt
    waiting = false
    message = ''
    open = busy = true
    peer = status = ''
    people = []
    try {
      const d = await icq<Directory>('directory')
      if (ticket !== attempt) return
      if (!d.enabled) throw Error('Enable ICQ on your server first.')
      sender = d.me.id
      const links = await contacts()
      if (ticket !== attempt) return
      people = d.profiles.filter(p => links.some(c => c.accepted &&
        ((c.sender === sender && c.recipient === p.id && (!d.me.child || c.sender_approved) && (!p.child || c.recipient_approved)) ||
         (c.recipient === sender && c.sender === p.id && (!d.me.child || c.recipient_approved) && (!p.child || c.sender_approved)))))
      if (!people.length) throw Error('Add an approved contact in ICQ first.')
      await prepare(ticket)
    } catch(e) { if (ticket === attempt) { status = errorText(e); busy = false } }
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
    if (!message || !peer || busy) return
    const ticket = attempt
    const recipient = peer
    busy = true
    try {
      const directory = await icq<Directory>('directory')
      if (ticket !== attempt || !open) return
      if (directory.me.id !== sender) throw Error('Account changed. Reopen Share.')
      await icq('send', {text:message,board:false}, recipient)
      if (ticket !== attempt) return
      people = []
      status = 'Sent in ICQ.'
    } catch(e) { if (ticket === attempt) status = errorText(e) }
    finally { if (ticket === attempt) busy = false }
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
    <select class="amp-field" aria-label="ICQ contact" disabled={busy && !!message} bind:value={peer}>
      <option value="">Choose a contact</option>
      {#each people as p}<option value={p.id}>{p.name}{p.uin ? ' #' + p.uin : ''}</option>{/each}
    </select>
  {/if}
  <p role="status">{busy ? (people.length && !message ? 'Checking playlist link…' : 'Please wait…') : status}</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => open = false}>Close</button>
    {#if !busy && people.length && !message}<button class="amp-btn" onclick={() => prepare()}>Retry link</button>{/if}
    {#if people.length}<button class="amp-btn primary" disabled={busy || !peer || !message} onclick={send}>Send</button>{/if}
  {/snippet}
</Dialog>