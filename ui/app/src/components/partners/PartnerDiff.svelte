<script lang="ts">
  // "Office has different cues" (spec #57 §7): when a partner server has the same recording with
  // different cues, energy, BPM, key or beat grid, suggest comparing and offer to import, with undo.
  import { Dialog } from '@amp/kit'
  import { call } from '../../lib/engine'
  type Field = 'cues' | 'energy' | 'bpm' | 'key' | 'grid'
  interface Diff { partner: string, partner_name?: string, fields: Partial<Record<Field, { mine: unknown, theirs: unknown }>> }
  interface Props { song: string, onimported: () => void, say: (t: string) => void }
  let { song, onimported, say }: Props = $props()
  const NAMES: Record<Field, string> = { cues: 'Cues', energy: 'Energy', bpm: 'BPM', key: 'Key', grid: 'Beat grid' }
  let diffs: Diff[] = $state([])
  let open: Diff | null = $state(null)
  let pick: Set<Field> = $state(new Set())
  let undoable = $state(false)
  $effect(() => {
    const id = song; diffs = []; undoable = false
    call<Diff[]>('library', 'partner_diff', { song: id }).then(d => { if (id === song) diffs = d }).catch(() => {})
  })
  const name = (d: Diff) => d.partner_name ?? 'A partner server'
  const fields = (d: Diff) => Object.keys(d.fields) as Field[]
  const list = (d: Diff) => fields(d).map(f => NAMES[f].toLowerCase()).join(', ').replace(/, ([^,]*)$/, ' and $1')
  function show(v: unknown): string {
    if (v == null) return '—'
    if (Array.isArray(v)) return `${v.length} ${v.length === 1 ? 'cue' : 'cues'}`
    if (typeof v === 'number') return Number.isInteger(v) ? String(v) : v.toFixed(1)
    return String(v)
  }
  function compare(d: Diff) { open = d; pick = new Set(fields(d)) }
  async function importNow() {
    const d = open; if (!d || !pick.size) return
    open = null
    try {
      await call('library', 'import_from_partner', { song, partner: d.partner, fields: [...pick] })
      undoable = true; diffs = diffs.filter(x => x !== d); onimported()
      say(`Imported ${[...pick].map(f => NAMES[f].toLowerCase()).join(', ')} from ${name(d)}.`)
    } catch { say('Couldn\'t import from that server. Is it online?') }
  }
  async function undo() {
    try { await call('library', 'undo_import', { song }); undoable = false; onimported(); say('Put back what you had before.') } catch { say('Couldn\'t undo.') }
  }
</script>

{#each diffs as d (d.partner)}
  <div class="hint" role="note">
    <span><b>{name(d)}</b> has different {list(d)} for this song.</span>
    <button class="amp-btn small" onclick={() => compare(d)}>Compare</button>
  </div>
{/each}
{#if undoable}<div class="hint"><span>Imported.</span><button class="amp-btn small" onclick={undo}>Undo</button></div>{/if}

<Dialog open={!!open} title={open ? `Compare with ${name(open)}` : ''} onclose={() => (open = null)}>
  {#if open}
    <table>
      <thead><tr><th></th><th>Here</th><th>{name(open)}</th><th><span class="sr">Import</span></th></tr></thead>
      <tbody>
        {#each fields(open) as f}
          <tr>
            <th scope="row">{NAMES[f]}</th><td>{show(open.fields[f]?.mine)}</td><td>{show(open.fields[f]?.theirs)}</td>
            <td><label><input type="checkbox" checked={pick.has(f)} onchange={e => { const n = new Set(pick); e.currentTarget.checked ? n.add(f) : n.delete(f); pick = n }} /> Use theirs</label></td>
          </tr>
        {/each}
      </tbody>
    </table>
    <p class="fine">Your current values are kept, so you can undo. Cues you set yourself are only replaced if you tick them here.</p>
  {/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (open = null)}>Keep mine</button>
    <button class="amp-btn primary" disabled={!pick.size} onclick={importNow}>Import {pick.size} {pick.size === 1 ? 'field' : 'fields'}</button>
  {/snippet}
</Dialog>

<style>
  .hint { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: color-mix(in srgb, var(--amp-info) 12%, transparent); font-size: 12px; }
  .hint span { flex: 1; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { text-align: left; padding: 6px 8px; border-bottom: 1px solid var(--amp-line); }
  thead th { font-size: 11px; color: var(--amp-text-dim); text-transform: uppercase; letter-spacing: .05em; }
  label { display: flex; align-items: center; gap: 6px; white-space: nowrap; }
  .fine { font-size: 12px; color: var(--amp-text-dim); }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
</style>
