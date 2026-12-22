## Example: a layout for the player bar

`layouts/player-bar.html` replaces the inside of the bottom player bar. It's plain HTML. AMP Verse fills in the `data-amp-bind` elements and makes the `data-amp-action` elements work. Nothing in it runs by itself.

```html
<div class="deck">
  <img class="cover" data-amp-bind="art" src="assets/no-cover.png" alt="">
  <div class="lcd">
    <span class="title" data-amp-bind="title"></span>
    <span class="time" data-amp-bind="time"></span>
    <div class="bars" data-amp-bind="spectrum" data-amp-bars="16"></div>
  </div>
  <div class="keys">
    <span class="key" data-amp-action="previous" aria-label="Previous">⏮</span>
    <span class="key" data-amp-action="play-pause" aria-label="Play or pause">
      <span data-amp-show="!playing">▶</span><span data-amp-show="playing">❚❚</span>
    </span>
    <span class="key" data-amp-action="next" aria-label="Next">⏭</span>
  </div>
  <div class="track" data-amp-action="seek"><div class="fill" data-amp-bind="progress"></div></div>
  <div class="vol" data-amp-action="volume"><div class="fill" data-amp-bind="level"></div></div>
</div>
```

And in `theme.css`:

```css
:root [data-part="player-bar"] .lcd { background: #000; color: #00e000; font-family: 'Grid Mono', monospace; padding: 4px 8px; }
:root [data-part="player-bar"] .fill { width: calc(var(--amp-progress, 0) * 100%); height: 100%; background: var(--amp-accent); }
:root [data-part="player-bar"] .vol .fill { width: calc(var(--amp-volume, 0) * 100%); }
:root [data-part="player-bar"] .bars { display: flex; gap: 2px; align-items: flex-end; height: 18px; }
:root [data-part="player-bar"] .bars i { flex: 1; height: calc(var(--amp-level, 0) * 100%); background: var(--amp-accent); }
```

Every `data-amp-action` element is made focusable and gets keyboard support (Enter and Space; arrow keys on `seek` and `volume`), so give each one an `aria-label`.

## Example: a full skin, colours only

```
neon-grid/
  skin.json
  theme.css
  preview.png
```

```css
:root {
  --amp-bg-deep: #020008; --amp-bg: #05010d; --amp-panel: #0d0620; --amp-field: #140a2e;
  --amp-selected: #2a0f4f; --amp-raised-low: #1a0d38; --amp-raised: #241248;
  --amp-line: #23123f; --amp-border: #3b1d6b;
  --amp-text: #f3e9ff; --amp-text-soft: #d9c8f5; --amp-text-muted: #b49fd8; --amp-text-dim: #8f7ab5;
  --amp-accent: #ff2bd6; --amp-on-accent: #05010d; --amp-gold: #00f0ff;
  --amp-radius: 4px; --amp-radius-lg: 6px; --amp-radius-pill: 4px;
}
:root [data-part="app"] { background-image: linear-gradient(#ff2bd611 1px, transparent 1px), linear-gradient(90deg, #ff2bd611 1px, transparent 1px); background-size: 32px 32px; }
```

## Check before you share

1. `amp skin validate neon-grid/` shows no problems.
2. Look at every screen in each mode you listed: Music, Library (Songs, Playlists, Analysis, Folders, Tools), Podcasts, Settings, a dialog (Library → ☰ → Add to playlist) and a ☰ menu.
3. If `phone` is true, check at 390 px wide, menu open and closed.
4. Turn on reduced motion in your OS and check nothing big still moves.
5. Tab through the player bar: the focus ring is visible on every control.
6. `amp skin pack neon-grid/` makes `neon-grid.ampskin`. In AMP Verse: Settings → Look → Import skin.
