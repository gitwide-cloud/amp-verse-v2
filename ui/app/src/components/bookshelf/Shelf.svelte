<script lang="ts" generics="B extends { id: string, title: string, author: string | null, cover: string | null, duration: number, position: number, finished: boolean, locked: boolean, series?: string | null, series_index?: number | null, volumes?: number, hasNew?: boolean }">
  // Issue 360 "My shelf": every book is a closed spine; the selected book and its two neighbours
  // show their covers (just the selected one on a phone). Tap a spine to bring it to the centre;
  // the edges fade out and scroll with ‹ ›.
  import { coverBackground } from '../../lib/shelfCovers'
  let { books, onmore, onopen, onresume, left }: { books: B[], onmore: () => void, onopen: (b: B) => void, onresume: (b: B) => void, left: (b: B) => string } = $props()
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
  const spineH = (b: B) => 148 + (Math.abs(hash(b.id)) % 46)
  const spineW = (b: B) => 22 + Math.min(18, Math.round(b.duration / 3600) * 2) + (Math.abs(hash(b.id) >> 3) % 6)
  function hash(s: string) { let h = 0; for (const c of s) h = (h * 31 + c.charCodeAt(0)) | 0; return h }
  let start: Touch | undefined
  function select(index: number) {
    center = Math.max(0, Math.min(books.length - 1, index))
    if (center + side >= books.length) onmore()
  }
  function swipe(e: TouchEvent) {
    const origin = start
    start = undefined
    if (!origin || e.touches.length) return
    const end = e.changedTouches[0]
    const dx = origin.clientX - end.clientX
    if (Math.abs(dx) < 32 || Math.abs(dx) <= Math.abs(origin.clientY - end.clientY)) return
    e.preventDefault()
    select(center + Math.sign(dx))
  }
  function key(e: KeyboardEvent) {
    if (e.key === 'ArrowRight') select(center + 1)
    else if (e.key === 'ArrowLeft') select(center - 1)
    else return
    e.preventDefault()
  }
</script>

{#snippet bookFace(b: B, i: number)}
  {#if Math.abs(i - center) <= span}
    <div class="open" class:sel={i === center} id="book-{b.id}" role="option" aria-selected={i === center}>
      <button class="cover" onclick={() => (i === center ? onopen(b) : select(i))} aria-label="{b.title}{i === center ? ', open' : ''}" disabled={b.locked && i === center}
        style:background={coverBackground(b)}>
        {#if !b.cover}
          <span class="ttl">{b.title}</span>
          <span class="au" class:raised={i === center && !b.finished && !b.locked}>{b.author ?? ''}</span>
        {/if}
        {#if b.hasNew}<span class="done">NEW</span>{:else if b.finished}<span class="done">DONE</span>{/if}
      </button>
      {#if i === center && b.volumes}
        <button class="resume" onclick={() => onopen(b)}>{b.volumes} volumes</button>
      {:else if i === center && !b.finished && !b.locked}
        <button class="resume" onclick={() => onresume(b)} aria-label="{b.position > 30 ? 'Resume' : 'Play'} {b.title}, {left(b)}">
          <span aria-hidden="true">▶</span>{!b.duration ? 'Play' : phone ? left(b) : `${b.position > 30 ? 'Resume' : 'Play'} · ${left(b)}`}
        </button>
      {/if}
    </div>
  {:else}
    <button class="spine" class:named={!phone || Math.abs(i - center) <= 2} style:height="{spineH(b)}px" style:width="{spineW(b)}px" style:background={coverBackground({ id: b.id, series: b.series })}
      role="option" aria-selected="false" aria-label={b.title} onclick={() => select(i)}>
      <span>{b.title}</span>
      {#if b.series_index != null}<small>{b.series_index}</small>{/if}
    </button>
  {/if}
{/snippet}

<div class="shelfrow" role="listbox" tabindex="0" aria-label="My shelf" aria-activedescendant={books[center] ? `book-${books[center].id}` : undefined} onkeydown={key}
  ontouchstart={e => { start = e.touches.length === 1 ? e.touches[0] : undefined }}
  ontouchend={swipe}>
  <button class="edge l" aria-label="Scroll left" disabled={center === 0} onclick={() => select(center - 1)}>‹</button>
  {#if books[center]}
    <div class="flank before">
      {#each books.slice(from, center) as b, k (b.id)}{@render bookFace(b, from + k)}{/each}
    </div>
    {@render bookFace(books[center], center)}
    <div class="flank after">
      {#each books.slice(center + 1, to) as b, k (b.id)}{@render bookFace(b, center + 1 + k)}{/each}
    </div>
  {/if}
  <button class="edge r" aria-label="Scroll right" disabled={center >= books.length - 1} onclick={() => select(center + 1)}>›</button>
</div>

<style>
  .shelfrow { touch-action: pan-y pinch-zoom; position: relative; display: flex; align-items: flex-end; padding: 12px 0 0; outline: none; isolation: isolate; }
  .shelfrow:focus-visible { box-shadow: inset 0 0 0 2px var(--amp-accent); border-radius: 10px; }
  .flank { flex: 1; display: flex; align-items: flex-end; gap: 3px; min-width: 0; overflow: clip; padding-top: 4px; }
  .before { justify-content: flex-end; mask-image: linear-gradient(to right, transparent, black 16%); }
  .after { mask-image: linear-gradient(to left, transparent, black 16%); }
  .spine { flex: none; border: 0; border-radius: 3px 3px 1px 1px; padding: 9px 0; cursor: pointer; box-shadow: inset -3px 0 0 rgb(0 0 0 / .25), inset 2px 0 0 rgb(255 255 255 / .08); display: flex; flex-direction: column; align-items: center; gap: 4px; color: var(--shelf-ink); }
  .spine span { writing-mode: vertical-rl; font: 800 11px/1 var(--amp-font); letter-spacing: .09em; text-transform: uppercase; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .spine small { margin-top: auto; font-weight: 700; }
  .spine:hover { filter: brightness(1.2); }
  .open { flex: none; position: relative; margin: 0 6px; }
  .cover { width: clamp(88px, 10vw, 128px); aspect-ratio: 2 / 3; border-radius: 5px; border: 0; padding: 12px 10px; cursor: pointer; display: flex; flex-direction: column; justify-content: space-between; gap: 4px; text-align: left; box-shadow: inset 4px 0 rgb(0 0 0 / .18); color: var(--shelf-ink); }
  .sel .cover { width: clamp(150px, 13vw, 172px); aspect-ratio: 172 / 236; box-shadow: inset 0 0 0 1.5px var(--amp-accent), inset 6px 0 rgb(0 0 0 / .15); }
  .ttl { font: 700 16px/1.13 'Libre Baskerville', Georgia, serif; overflow-wrap: anywhere; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 4; overflow: hidden; }
  .sel .ttl { font-size: clamp(22px, 2vw, 28px); }
  .au { font: 800 10px var(--amp-font); letter-spacing: .08em; text-transform: uppercase; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .raised { margin-bottom: 54px; }
  .done { position: absolute; top: 4px; right: 4px; padding: 1px 5px; border-radius: 3px; background: var(--amp-ok); color: var(--amp-on-accent); font: 800 10px var(--amp-font); }
  .resume { position: absolute; inset: auto 9px 9px; min-height: 44px; display: flex; align-items: center; gap: 7px; text-align: left; border: 0; border-radius: 7px; padding: 5px 8px; background: color-mix(in srgb, var(--amp-bg-deep) 82%, transparent); color: var(--amp-text); font: 700 12px/1.2 var(--amp-font); cursor: pointer; }
  .resume span { flex: none; width: 22px; height: 22px; display: grid; place-items: center; border-radius: 50%; background: var(--amp-text); color: var(--amp-on-text); font-size: 10px; }
  .edge { position: absolute; bottom: 33%; z-index: 2; width: 48px; height: 48px; border: 0; background: transparent; color: var(--amp-text); font-size: 28px; cursor: pointer; text-shadow: 0 1px 5px var(--amp-bg-deep); }
  .edge.l { left: -8px; } .edge.r { right: -8px; }
  .edge:disabled { opacity: .3; cursor: default; }
  @media (max-width: 720px) {
    .sel .cover { width: clamp(108px, 31vw, 140px); height: 184px; }
    .sel .ttl { font-size: 17px; }
    .au { display: none; }
    .spine { max-height: 166px; max-width: 28px; }
    .spine:not(.named) { max-width: 16px; }
    .spine:not(.named) > * { visibility: hidden; }
    .resume { inset: auto 5px 6px; gap: 4px; padding: 4px; font-size: 11px; }
    .resume { min-height: 48px; }
  }
</style>
