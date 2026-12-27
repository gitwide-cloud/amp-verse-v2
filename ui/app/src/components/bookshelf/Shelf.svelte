<script lang="ts" generics="B extends { id: string, title: string, author: string | null, cover: string | null, duration: number, position: number, finished: boolean, locked: boolean }">
  // Issue 360 "My shelf": every book is a closed spine; the selected book and its two neighbours
  // show their covers (just the selected one on a phone). Tap a spine to bring it to the centre;
  // the edges fade out and scroll with ‹ ›.
  import { tileColor } from '../../lib/library'
  let { books, onopen, onresume, left }: { books: B[], onopen: (b: B) => void, onresume: (b: B) => void, left: (b: B) => string } = $props()
  // Issue 360 mockup: spines on both sides, so the shelf opens on the middle book.
  let center = $state(-1)
  $effect(() => { if (center < 0 && books.length) center = Math.floor(books.length / 2) })
  $effect(() => { if (center >= books.length) center = Math.max(0, books.length - 1) })
  let phone = $state(typeof matchMedia === 'function' && matchMedia('(max-width: 720px)').matches)
  $effect(() => {
    if (typeof matchMedia !== 'function') return
    const m = matchMedia('(max-width: 720px)'); const on = () => (phone = m.matches)
    m.addEventListener('change', on); return () => m.removeEventListener('change', on)
  })
  const span = $derived(phone ? 0 : 1)
  // How many spines show on each side of the open covers.
  const side = $derived(phone ? 4 : 9)
  const from = $derived(Math.max(0, center - span - side))
  const to = $derived(Math.min(books.length, center + span + side + 1))
  const spineH = (b: B) => 170 + (Math.abs(hash(b.id)) % 60)
  const spineW = (b: B) => 22 + Math.min(18, Math.round(b.duration / 3600) * 2) + (Math.abs(hash(b.id) >> 3) % 6)
  function hash(s: string) { let h = 0; for (const c of s) h = (h * 31 + c.charCodeAt(0)) | 0; return h }
  function key(e: KeyboardEvent) {
    if (e.key === 'ArrowRight') center = Math.min(books.length - 1, center + 1)
    else if (e.key === 'ArrowLeft') center = Math.max(0, center - 1)
    else return
    e.preventDefault()
  }
</script>

<div class="shelfrow" role="listbox" tabindex="0" aria-label="My shelf" aria-activedescendant={books[center] ? `book-${books[center].id}` : undefined} onkeydown={key}>
  <button class="edge l" aria-label="Scroll left" disabled={center === 0} onclick={() => (center = Math.max(0, center - (span * 2 + 1)))}>‹</button>
  <div class="books">
    {#each books.slice(from, to) as b, k (b.id)}
      {@const i = from + k}
      {@const open = Math.abs(i - center) <= span}
      {@const named = phone && Math.abs(i - center) <= 2}
      {#if open}
        <div class="open" class:sel={i === center} id="book-{b.id}" role="option" aria-selected={i === center}>
          <button class="cover" onclick={() => (i === center ? onopen(b) : (center = i))} aria-label="{b.title}{i === center ? ', open' : ''}" disabled={b.locked}
            style:background={b.cover ? `center/cover url("${b.cover}")` : tileColor(b.id)}>
            {#if !b.cover}<span class="ttl">{b.title}</span><span class="au">{b.author ?? ''}</span>{/if}
            {#if b.finished}<span class="done">DONE</span>{/if}
          </button>
          {#if i === center && !b.finished}<button class="resume" onclick={() => onresume(b)}>▶ {b.position > 30 ? 'Resume' : 'Play'} · {left(b)}</button>{/if}
        </div>
      {:else}
        <button class="spine" class:named style:height="{spineH(b)}px" style:width="{spineW(b)}px" style:background={tileColor(b.id)}
          role="option" aria-selected="false" aria-label={b.title} onclick={() => (center = i)}>
          <span>{phone && !named ? '' : b.title}</span>
        </button>
      {/if}
    {/each}
  </div>
  <button class="edge r" aria-label="Scroll right" disabled={center >= books.length - 1} onclick={() => (center = Math.min(books.length - 1, center + (span * 2 + 1)))}>›</button>
</div>

<style>
  .shelfrow { position: relative; display: flex; align-items: flex-end; min-height: 290px; padding: 28px 44px 0; overflow: hidden; outline: none; }
  .shelfrow:focus-visible { box-shadow: inset 0 0 0 2px var(--amp-accent); border-radius: 10px; }
  .books { flex: 1; display: flex; align-items: flex-end; justify-content: center; gap: 4px; min-width: 0;
    mask-image: linear-gradient(90deg, transparent 0, black 110px, black calc(100% - 110px), transparent 100%); -webkit-mask-image: linear-gradient(90deg, transparent 0, black 110px, black calc(100% - 110px), transparent 100%); }
  .spine { flex: none; border: 0; border-radius: 3px 3px 1px 1px; padding: 8px 0; cursor: pointer; box-shadow: inset -3px 0 0 rgb(0 0 0 / .25), inset 2px 0 0 rgb(255 255 255 / .08); display: flex; justify-content: center; }
  .spine span { writing-mode: vertical-rl; transform: rotate(180deg); font: 700 11px/1 'Libre Baskerville', Georgia, serif; color: var(--amp-text); opacity: .85; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-height: 100%; }
  .spine:hover { filter: brightness(1.2); }
  .open { flex: none; display: flex; flex-direction: column; align-items: center; gap: 8px; margin: 0 8px; }
  .cover { position: relative; width: 128px; height: 188px; border-radius: 4px; border: 0; padding: 12px 10px; cursor: pointer; display: flex; flex-direction: column; justify-content: flex-end; gap: 4px; text-align: left; box-shadow: 0 14px 30px rgb(0 0 0 / .5); }
  .sel .cover { width: 172px; height: 236px; outline: 2px solid var(--amp-accent); outline-offset: 3px; }
  .ttl { font: 700 15px/1.2 'Libre Baskerville', Georgia, serif; color: var(--amp-text); }
  .au { font-size: 11px; color: var(--amp-text-soft); }
  .done { position: absolute; top: 8px; right: 8px; padding: 1px 6px; border-radius: 4px; background: var(--amp-ok); color: var(--amp-on-accent); font: 800 10px var(--amp-font); }
  .resume { border: 0; border-radius: var(--amp-radius-pill); padding: 6px 14px; background: var(--amp-accent); color: var(--amp-on-accent); font: 700 13px 'Libre Baskerville', Georgia, serif; cursor: pointer; white-space: nowrap; }
  .edge { position: absolute; bottom: 90px; z-index: 2; width: 34px; height: 34px; border-radius: 50%; border: 1px solid var(--amp-border); background: var(--amp-panel); color: var(--amp-text); font-size: 18px; cursor: pointer; }
  .edge.l { left: 6px; } .edge.r { right: 6px; }
  .edge:disabled { opacity: .3; cursor: default; }
  @media (max-width: 720px) {
    .shelfrow { padding: 14px 36px 0; min-height: 230px; }
    .sel .cover { width: 124px; height: 184px; }
    .books { mask-image: linear-gradient(90deg, transparent 0, black 40px, black calc(100% - 40px), transparent 100%); -webkit-mask-image: linear-gradient(90deg, transparent 0, black 40px, black calc(100% - 40px), transparent 100%); }
    .spine:not(.named) { width: 14px !important; }
  }
</style>
