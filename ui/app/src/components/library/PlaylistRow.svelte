<script lang="ts">
  import { onDestroy } from 'svelte'
  import { Menu, type MenuItem } from '@amp/kit'
  import Share from '../icq/Share.svelte'
  import { icq } from '../icq/api'
  import { tracks, type Manifest } from '../icq/profilePage'
  import { call } from '../../lib/engine'

  let { id, name, source, owner, mine = true, editable = false, badge = 'P', fresh, play, edit, more, prepare, disabled, empty, locked, request, pending }:
    { id: string, name: string, source: string, owner?: string, mine?: boolean, editable?: boolean, badge?: string, fresh?: boolean,
      play: () => void, edit: () => void, more: MenuItem[], prepare?: () => void, disabled?: boolean, empty?: boolean,
      locked?: boolean, request?: () => void, pending?: boolean } = $props()
  let share: Share
  let anchor = $state<HTMLButtonElement>()
  let sharing = $state(false)
  let exporting = $state(false), progress = $state(''), download = $state(''), filename = $state('')
  function clearDownload() {
    if (download) URL.revokeObjectURL(download)
    download = ''
  }
  onDestroy(clearDownload)
  async function exportList() {
    if (exporting) return
    clearDownload()
    exporting = true
    filename = (name.replace(/[\\/:*?"<>|]/g,'_').trim() || 'Playlist') + '.m3u'
    progress = 'Preparing ' + filename + '…'
    try {
      const picker = (window as Window & {showSaveFilePicker?: (options:{suggestedName:string})=>Promise<FileSystemFileHandle>}).showSaveFilePicker
      let file: FileSystemFileHandle | undefined
      if (picker) {
        try { file = await picker.call(window,{suggestedName:filename}) }
        catch (e) { if ((e as Error).name === 'AbortError') { progress = 'Save canceled.'; return } }
      }
      const lines = ['#EXTM3U']
      if (owner) {
        let revision: string | undefined
        let offset = 0
        for (;;) {
          const page = await icq<Manifest>('m3u', { owner, id, offset })
          if ((revision !== undefined && revision !== page.revision) || tracks(page).length !== page.count) throw Error('Playlist changed. Try again.')
          revision = page.revision
          lines.push(...page.m3u.split(/\r?\n/).slice(1).filter(Boolean))
          offset += page.count
          if (offset >= page.total) break
          if (!page.count) throw Error('Incomplete playlist.')
        }
      } else {
        const list = await call<{ song_ids: string[] }>('playlists','get',{id})
        for (const song of list.song_ids) lines.push('amp://song/' + encodeURIComponent(song))
      }
      if (lines.length === 1) throw Error('No tracks available to export.')
      const data = new Blob([lines.join('\n') + '\n'], {type:'audio/x-mpegurl'})
      if (file) {
        const writer = await file.createWritable()
        try { await writer.write(data); await writer.close() }
        catch (e) { await writer.abort().catch(()=>{}); throw e }
        progress = 'Saved ' + file.name
      } else {
        download = URL.createObjectURL(data)
        progress = 'Playlist ready. If the download did not start, use the link below.'
        const link = document.createElement('a')
        link.href = download
        link.download = filename
        document.body.append(link)
        try { link.click() } finally { link.remove() }
      }
    } catch(e) { progress = 'Could not save playlist. ' + (e as Error).message }
    finally { exporting = false }
  }
</script>

<div class="entry" class:mine>
  <span class="badge">{badge}</span>
  {#snippet label()}
    <strong>{name}</strong>{#if fresh}<b>New</b>{/if}{#if source}<small>{source}</small>{/if}
  {/snippet}
  {#if owner && !editable}
    <div class="title">{@render label()}</div>
  {:else}
    <button class="title" {disabled} onclick={edit}>{@render label()}</button>
  {/if}
  {#if locked}
    <button class="request" disabled={pending || disabled} onclick={request}>{pending ? 'Requested' : 'Request access'}</button>
  {:else}
    <button aria-label="Play {name}" disabled={disabled || empty} onclick={play}><svg viewBox="0 0 24 24"><path fill="currentColor" d="M6 3v18l15-9z"/></svg></button>
    <button aria-label="{owner && !editable ? 'Copy' : 'Edit'} {name}" {disabled} onclick={edit}>
      <svg viewBox="0 0 24 24">{#if owner && !editable}<rect x="8" y="8" width="13" height="13" rx="2"/><path d="M15 5V3H3v12h2"/>{:else}<path d="M4 16 17 3l4 4-13 13H4zM14 6l4 4"/>{/if}</svg>
    </button>
    <button aria-label="Share {name}" aria-haspopup="menu" onclick={e => { sharing = true; anchor = e.currentTarget }}>
      <svg viewBox="0 0 24 24"><circle cx="5" cy="12" r="3"/><circle cx="18" cy="5" r="3"/><circle cx="18" cy="19" r="3"/><path d="m8 11 7-5M8 13l7 5"/></svg>
    </button>
    {#if more.length || prepare}
      <button aria-label="More options for {name}" aria-haspopup="menu" onclick={e => { sharing = false; prepare?.(); anchor = e.currentTarget }}>•••</button>
    {/if}
    <Share hidden bind:this={share} kind="list" {id} title={name} {owner}/>
  {/if}
</div>
{#if anchor}
  <Menu {anchor} title={name} onclose={() => anchor = undefined} items={sharing ? [
    {label:'Share via ICQ', onselect:() => share.choose()},
    {label:'Download M3U', onselect:exportList}
  ] : more}/>
{/if}
{#if progress}
  <p role="status">{progress} {#if download}<a href={download} download={filename}>Save {filename}</a>{/if}</p>
{/if}
<style>
  .entry{display:flex;align-items:center;min-height:64px;border-bottom:1px solid var(--amp-line);gap:2px}
  .badge{border:2px solid;border-radius:50%;color:var(--amp-warn);width:25px;height:25px;display:grid;place-items:center;font-weight:700}
  .mine .badge,b{color:var(--amp-ok)}
  button{background:none;color:var(--amp-text);border:0;min-width:40px;min-height:44px;cursor:pointer;border-radius:8px;display:grid;place-items:center}
  button:hover{background:var(--amp-raised)}
  button:disabled{opacity:.5;cursor:default}
  .title{display:block;text-align:left;flex:1;min-width:0;font-size:15px;padding:8px}
  strong,small{display:block;overflow-wrap:anywhere}
  small{color:var(--amp-text-muted);margin-top:3px}
  svg{width:19px;stroke:currentColor;stroke-width:2;stroke-linejoin:round;fill:none}
  .request{border:1px solid var(--amp-line)}
  @media(max-width:380px){button{min-width:35px;padding:3px}.title{padding:5px;font-size:14px}}
</style>
