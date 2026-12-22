# Build a skin for AMP Verse

This guide is for a person or an AI making a skin. Give it to the AI together with a description of the look you want ("a Tron-style neon grid", "a 1999 brushed-metal player", "my band's colours"). Everything the AI needs to know is in this file.

## What a skin is

A skin changes how AMP Verse looks. It can:

- recolour everything (backgrounds, text, accent, status colours),
- change fonts, corner shapes, shadows and animation speed,
- restyle named parts of the screen (the player bar, the menu, the song table, dialogs…),
- use its own images and fonts,
- replace the player bar, the big player and the mini player with its own layout, made of plain HTML with special `data-amp-*` attributes that AMP Verse wires up.

A skin can't run code. There's no JavaScript, no WebAssembly, and nothing is loaded from the internet. That's why any skin is safe to try, the way Winamp skins were. AMP Verse checks every file when the skin is imported and refuses anything outside the rules below, with a report that names the file and line.

Winamp 2 classic skins (`.wsz`) can be imported as they are. They drive the Classic mini player. You don't need this guide for those.

## What's in a skin package

An `.ampskin` file is a zip:

```
skin.json            required: name, id, version, base skin, modes
theme.css            optional: colours and part styles
assets/              optional: png, jpg, webp, gif, svg, woff2
layouts/<slot>.html  optional: your own player-bar, now-playing or mini-player
preview.png          optional: shown in Settings, at most 1280×800
LICENSE.txt          optional: shown in Settings
```

`skin.json`:

```json
{
  "format": 1,
  "id": "neon-grid",
  "name": "Neon Grid",
  "version": "1.0.0",
  "author": "Your name",
  "description": "Magenta and cyan on a black grid.",
  "base": "modern-black",
  "modes": ["dark"],
  "phone": true,
  "layouts": ["player-bar"]
}
```

- `id`: lowercase letters, digits and hyphens, 2 to 41 characters. It can't be the id of a built-in skin.
- `base`: the built-in skin yours starts from. Anything you don't set comes from it. Pick the one closest to your look so you write less.
- `modes`: `["dark"]`, `["light"]`, or both. With both, put mode-specific rules under `:root[data-amp-mode="light"]` and `:root[data-amp-mode="dark"]`.
- `phone`: say `true` only if you checked the skin at phone width (390 px).
- `layouts`: the slots you replace, if any.

## How to write theme.css

Start with tokens. Most skins only need these:

```css
:root {
  --amp-bg: #05010d;
  --amp-panel: #0d0620;
  --amp-accent: #ff2bd6;
  --amp-on-accent: #05010d;
  --amp-text: #f3e9ff;
}
```

Then style parts if you want more than colours. Every rule starts with `:root`. For a part, write `:root [data-part="<part>"]`; the `:root` makes your rule win over the app's own styles:

```css
:root [data-part="player-bar"] {
  background: linear-gradient(#1a0b33, #05010d);
  border-top: 1px solid var(--amp-accent);
}
:root [data-part="player-bar"] [data-amp-bind="title"] { text-shadow: 0 0 8px var(--amp-accent); }
:root [data-part="nav-link"][aria-current="page"] { color: var(--amp-accent); }
```

You can also set tokens inside a part. They then apply only there. This gives a light skin a dark menu, for example:

```css
:root [data-part="nav"] {
  background: #0b1b33;
  --amp-text: #f2f6fc; --amp-text-soft: #cfdcef; --amp-text-muted: #a9bcd8;
}
```

A logo or badge of your own goes in `assets/` and is drawn with a background image. The menu logo area and the phone top bar both have room after the AMP Verse logo:

```css
:root [data-part="logo"]::after {
  content: ''; display: block; width: 150px; height: 38px;
  background: url(assets/team-logo.png) left center / contain no-repeat;
}
```

After `:root [data-part="…"]` you may use descendant selectors, the kit classes listed below, `[data-amp-bind="…"]`, `[aria-current]`, `[aria-pressed]`, `[aria-selected]`, `:hover`, `:focus-visible`, `:active`, `::before` and `::after`.

Fonts and images come from your `assets/` folder:

```css
@font-face { font-family: 'Grid Mono'; src: url(assets/grid-mono.woff2) format('woff2'); }
:root { --amp-font-display: 'Grid Mono', var(--amp-font); }
:root [data-part="app"] { background: url(assets/grid.png) repeat; }
```

## Rules you must keep

- Text must stay readable: at least 4.5:1 contrast for `--amp-text`, `--amp-text-soft` and `--amp-text-muted` on `--amp-bg` and `--amp-panel`, and for `--amp-on-accent` on `--amp-accent`. AMP Verse warns on import when a pair is below that.
- Don't hide things people need: the seek bar, play/pause, volume, the menu and the focus ring. You may restyle them.
- Respect reduced motion: wrap big animations in `@media (prefers-reduced-motion: no-preference)`.
- Keep `--amp-focus-scale` between 0.95 and 1 and `--amp-focus-blur` between 0 and 6px.
- Don't use other people's art, logos or fonts unless their licence allows it, and say so in `LICENSE.txt`. That includes Winamp's and Nullsoft's art.
