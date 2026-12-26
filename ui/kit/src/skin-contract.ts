// The skin contract: everything a skin may change, by name. Issue #28.
// The skins engine validates theme.css and layouts against these lists, and `amp skin docs`
// generates docs/SKIN_BUILDER.md from them, so this file is the single source of truth.
// Rename or remove an entry only with a format bump: published skins depend on these names.

export interface Entry { name: string, about: string }

/** CSS custom properties a skin may set on :root (or on [data-amp-mode]). */
export const TOKENS: Entry[] = [
  // Surfaces, darkest to lightest (on a light skin, "deepest" is the outermost background)
  { name: '--amp-bg-deep', about: 'Outermost background: behind the menu and the player bar.' },
  { name: '--amp-bg', about: 'Page background.' },
  { name: '--amp-panel', about: 'Panels and cards.' },
  { name: '--amp-field', about: 'Text fields and search boxes.' },
  { name: '--amp-selected', about: 'Selected row or item.' },
  { name: '--amp-raised-low', about: 'Hover on rows and ghost buttons.' },
  { name: '--amp-raised', about: 'Raised controls: buttons, chips, progress tracks.' },
  { name: '--amp-line', about: 'Divider lines between rows.' },
  { name: '--amp-border', about: 'Borders on panels, fields and dialogs.' },
  // Text
  { name: '--amp-text', about: 'Main text. Also the fill of selected tabs and the big play button.' },
  { name: '--amp-text-soft', about: 'Secondary text.' },
  { name: '--amp-text-muted', about: 'Hints and metadata.' },
  { name: '--amp-text-dim', about: 'Least important text and icons.' },
  { name: '--amp-on-text', about: 'Text and icons drawn on a fill of --amp-text.' },
  { name: '--amp-gold', about: 'The lightning bolt in the logo.' },
  { name: '--amp-wave', about: 'Waveform and visualiser bars when not played yet.' },
  // Accent
  { name: '--amp-accent', about: 'Main accent: primary buttons, focus rings, progress, playing song.' },
  { name: '--amp-on-accent', about: 'Text and icons drawn on an --amp-accent fill.' },
  { name: '--amp-accent-cyan', about: 'Accent choice: cyan.' },
  { name: '--amp-accent-yellow', about: 'Accent choice: yellow.' },
  { name: '--amp-accent-violet', about: 'Accent choice: violet. Also the second colour of cover gradients.' },
  { name: '--amp-accent-green', about: 'Accent choice: green.' },
  // DJ
  { name: '--amp-deck-a', about: 'Deck A: its ring, waveform, play button and A buttons. Yellow by default.' },
  { name: '--amp-deck-b', about: 'Deck B: same for deck B. Cyan by default.' },
  { name: '--amp-on-deck-a', about: 'Text and icons on a --amp-deck-a fill.' },
  { name: '--amp-on-deck-b', about: 'Text and icons on a --amp-deck-b fill.' },
  // Status
  { name: '--amp-ok', about: 'Success.' }, { name: '--amp-ok-soft', about: 'Success text on a tinted pill.' },
  { name: '--amp-warn', about: 'Warning.' }, { name: '--amp-warn-soft', about: 'Warning text on a tinted pill.' },
  { name: '--amp-danger', about: 'Danger and delete.' }, { name: '--amp-danger-soft', about: 'Danger text on a tinted pill.' },
  { name: '--amp-info', about: 'Information.' }, { name: '--amp-info-soft', about: 'Information text on a tinted pill.' },
  // Shape
  { name: '--amp-radius-xs', about: 'Corner radius, 4px by default.' },
  { name: '--amp-radius-sm', about: 'Corner radius, 7px by default.' },
  { name: '--amp-radius', about: 'Corner radius of buttons and fields, 10px by default.' },
  { name: '--amp-radius-md', about: 'Corner radius, 12px by default.' },
  { name: '--amp-radius-lg', about: 'Corner radius of panels and dialogs, 14px by default.' },
  { name: '--amp-radius-xl', about: 'Corner radius of large cards, 18px by default.' },
  { name: '--amp-radius-pill', about: 'Fully rounded ends. Set to a small value for square chips.' },
  // Type
  { name: '--amp-font', about: 'Body font stack. Use a font from the skin\'s assets via @font-face, or a system font.' },
  { name: '--amp-font-display', about: 'Headings and the logo title.' },
  { name: '--amp-label', about: 'Small caps labels: a full `font` shorthand.' },
  { name: '--amp-label-spacing', about: 'Letter spacing of labels.' },
  // Depth and motion
  { name: '--amp-shadow-menu', about: 'Shadow under menus, dialogs and the phone menu.' },
  { name: '--amp-shadow-art', about: 'Shadow under the big cover art.' },
  { name: '--amp-scrim', about: 'Dim layer behind dialogs and menus.' },
  { name: '--amp-focus-blur', about: 'How much the page blurs behind an open menu. 0px turns it off.' },
  { name: '--amp-focus-scale', about: 'No longer used: the page no longer steps back behind an open menu. Kept so older skins still load.' },
  { name: '--amp-ease-in-out', about: 'Easing for movement.' },
  { name: '--amp-ease-out', about: 'Easing for things appearing.' },
  { name: '--amp-ease-in', about: 'Easing for things leaving.' },
  { name: '--amp-dur-fast', about: 'Short animations.' },
  { name: '--amp-dur', about: 'Normal animations.' },
  { name: '--amp-dur-slow', about: 'Long animations: the menu, screen changes.' },
]

/** Named regions of the screen. theme.css selectors are :root [data-part="<name>"] …. */
export const PARTS: Entry[] = [
  { name: 'app', about: 'The whole window.' },
  { name: 'nav', about: 'The menu: left column on desktop, drop-down sheet on a phone.' },
  { name: 'nav-link', about: 'One entry in the menu. The current one has aria-current="page".' },
  { name: 'nav-rail', about: 'The slim strip shown on desktop when the menu is folded, with the Show menu button.' },
  { name: 'topbar', about: 'Phone only: the bar with the logo that opens the menu.' },
  { name: 'logo', about: 'The AMP⚡ logo and the screen title beside it.' },
  { name: 'stage', about: 'Where the current screen is drawn.' },
  { name: 'screen', about: 'The current screen\'s content. Has data-screen="music|library|podcasts|settings|…".' },
  { name: 'tabs', about: 'A row of tabs (Library, Podcasts). The current tab has aria-pressed="true" or aria-current="page".' },
  { name: 'player-bar', about: 'The player along the bottom of every screen except Music.' },
  { name: 'now-playing', about: 'The big player on the Music screen.' },
  { name: 'art', about: 'Cover art in the player bar and the big player.' },
  { name: 'transport', about: 'Previous, play/pause and next buttons.' },
  { name: 'seek', about: 'The position bar.' },
  { name: 'volume', about: 'The volume slider.' },
  { name: 'song-table', about: 'The Library song table.' },
  { name: 'list', about: 'Lists of rows: playlists, episodes, queue.' },
  { name: 'card', about: 'Cards and tiles: shows, playlists, suggestions.' },
  { name: 'detail', about: 'The Library side panel for the selected song.' },
  { name: 'search', about: 'Search boxes.' },
  { name: 'dialog', about: 'Dialogs. They sit above the page, outside [data-part="app"].' },
  { name: 'menu', about: 'Pop-up menus (☰ buttons). Also outside [data-part="app"].' },
  { name: 'toast', about: 'Short messages near the bottom ("Skipped ad · Undo").' },
  { name: 'visualizer', about: 'The visualiser area when one is shown.' },
  // DJ screen (waveform and fits-next wait for engine data; the names are fixed so skins can target them)
  { name: 'deck', about: 'DJ: one deck. Has data-deck="a" or "b" (or 1–6 in Pro).' },
  { name: 'jog', about: 'DJ: the round platter with the time left.' },
  { name: 'waveform', about: 'DJ: the scrolling waveforms of both decks.' },
  { name: 'mixer', about: 'DJ: channel faders, meters, master and headphones.' },
  { name: 'crossfader', about: 'DJ: the A–B crossfader.' },
  { name: 'pads', about: 'DJ: cue, sampler and effect pads. Pad colours mean things (cue types, effects): keep them recognisable.' },
  { name: 'fits-next', about: 'DJ: the song suggestions row under the decks.' },
]
/** Parts listed above whose screen isn't built yet. The contract test doesn't require them in markup. */
export const PENDING_PARTS = new Set(['visualizer', 'waveform', 'fits-next'])

/** Kit classes a skin may use after a [data-part] selector, e.g. [data-part="dialog"] .amp-btn.primary */
export const KIT_CLASSES: Entry[] = [
  { name: 'amp-btn', about: 'Buttons. Variants: .primary, .small, .danger, .ghost.' },
  { name: 'amp-field', about: 'Text inputs and selects.' },
  { name: 'amp-label', about: 'Small uppercase labels.' },
  { name: 'amp-display', about: 'Headings in the display font.' },
  { name: 'amp-help', about: 'Help text under a control.' },
  { name: 'amp-error', about: 'Error text.' },
]

/** Places a skin may replace with its own layout (layouts/<slot>.html). */
export const SLOTS: Entry[] = [
  { name: 'player-bar', about: 'Replaces the inside of the bottom player bar. Keep it 64–120px tall.' },
  { name: 'now-playing', about: 'Replaces the big player on the Music screen.' },
  { name: 'mini-player', about: 'The small always-on-top player window (desktop).' },
]

/** data-amp-bind="<name>": the element's text (or src for img) is kept up to date. */
export const BINDINGS: Entry[] = [
  { name: 'title', about: 'Song or episode title.' },
  { name: 'artist', about: 'Artist, or the show for an episode.' },
  { name: 'album', about: 'Album.' },
  { name: 'art', about: 'Cover art. Use on an <img>; it gets the art URL, or the skin\'s own placeholder if you give it a src.' },
  { name: 'time', about: 'Elapsed time, m:ss.' },
  { name: 'remaining', about: 'Time left, -m:ss.' },
  { name: 'duration', about: 'Length, m:ss.' },
  { name: 'bpm', about: 'Tempo, when analysed.' },
  { name: 'key', about: 'Musical key, when analysed.' },
  { name: 'next', about: 'Title of the next song in the queue.' },
  { name: 'progress', about: 'No text. Sets --amp-progress (0 to 1) on the element for CSS widths and transforms.' },
  { name: 'level', about: 'No text. Sets --amp-volume (0 to 1) on the element.' },
  { name: 'spectrum', about: 'No text. Fills the element with N child <i> bars (N from data-amp-bars, 4–76), each with --amp-level 0 to 1, about 30 times a second.' },
]

/** data-amp-action="<name>": clicking the element does this. */
export const ACTIONS: Entry[] = [
  { name: 'play-pause', about: 'Play or pause.' },
  { name: 'previous', about: 'Previous song (or back to the start if past 3 s).' },
  { name: 'next', about: 'Next song.' },
  { name: 'stop', about: 'Stop.' },
  { name: 'seek', about: 'On a bar: seeks to where it was clicked or dragged.' },
  { name: 'volume', about: 'On a bar: sets volume to where it was clicked or dragged.' },
  { name: 'mute', about: 'Mute or unmute.' },
  { name: 'open-queue', about: 'Shows Up next.' },
  { name: 'open-library', about: 'Goes to Library.' },
  { name: 'open-menu', about: 'Opens the song ☰ menu.' },
  { name: 'toggle-mini', about: 'Desktop: switches between the full window and the mini player.' },
]

/** data-amp-show="<name>" (or "!<name>" for the opposite): the element is shown only when true. */
export const CONDITIONS: Entry[] = [
  { name: 'playing', about: 'Something is playing.' },
  { name: 'paused', about: 'Paused with something loaded.' },
  { name: 'idle', about: 'Nothing loaded.' },
  { name: 'has-art', about: 'The current song has cover art.' },
  { name: 'phone', about: 'Narrow screen (≤ 720px).' },
  { name: 'episode', about: 'The current item is a podcast episode.' },
]

export interface BuiltInSkin { id: string, name: string, mode: 'dark' | 'light', about: string }
/** Built-in skins. A third-party skin names one of these as its `base`. */
export const BUILT_IN: BuiltInSkin[] = [
  { id: 'modern-black', name: 'Modern black', mode: 'dark', about: 'The default. Near-black surfaces, cyan accent.' },
  { id: 'light', name: 'Light', mode: 'light', about: 'Bright surfaces, deeper accent colours for contrast.' },
  { id: 'material-dark', name: 'Material dark', mode: 'dark', about: 'Material 3 baseline dark: violet tones, rounder shapes.' },
  { id: 'material-light', name: 'Material light', mode: 'light', about: 'Material 3 baseline light.' },
  { id: 'classic', name: 'Classic', mode: 'dark', about: 'A late-90s desktop player look: bevels, green LCD text, square corners.' },
]
export const DEFAULT_SKIN = 'modern-black'

export const partNames = new Set(PARTS.map(p => p.name))
export const tokenNames = new Set(TOKENS.map(t => t.name))

/** Package limits. The skins engine enforces the same numbers (issue #28); keep them equal. */
export const LIMITS: Entry[] = [
  { name: 'Package size', about: '25 MB zipped, 60 MB unzipped, 400 files at most.' },
  { name: 'One asset', about: '10 MB at most; images up to 4096×4096.' },
  { name: 'Asset types', about: 'png, jpg, webp, gif, svg and woff2 only. Each image is decoded on import to prove it is what its extension says.' },
  { name: 'theme.css', about: '200 KB at most.' },
  { name: 'At-rules', about: '@media (prefers-color-scheme, prefers-reduced-motion, min-width, max-width only), @font-face, @keyframes. No @import, @layer, @supports, @container or others.' },
  { name: 'url()', about: 'Only relative paths into assets/. No http(s), data:, blob:, file: or // links.' },
  { name: 'Selectors', about: 'Start with :root. Part rules are :root [data-part="<part>"] …, mode rules :root[data-amp-mode="light"] …. The :root makes your rule beat the app\'s own styles. No html, body, #ids, bare *, or .svelte-… classes.' },
  { name: '--amp- variables', about: 'Only the tokens listed below. Other custom properties are fine if they do not start with --amp-.' },
  { name: 'Banned properties', about: 'behavior, -moz-binding, expression(), and content: url(). cursor: url() only for a png in assets/ up to 128×128.' },
  { name: 'Layouts', about: '64 KB each. Tags: div, span, img, and SVG shapes (svg, g, path, rect, circle, ellipse, line, polyline, polygon, text, defs, linearGradient, radialGradient, stop, clipPath, mask). Attributes: class, aria-label, alt, src (assets only), style, data-amp-bind, data-amp-action, data-amp-show, data-amp-bars, and SVG geometry and paint attributes. Everything else is removed and listed in the import report.' },
  { name: 'SVG assets', about: 'Cleaned on import: scripts, event attributes, external links and foreignObject are removed.' },
  { name: 'Visualizer presets', about: 'Not allowed in third-party skins (presets contain code). Name one from the official pack instead.' },
  { name: 'Layout', about: 'Allowed in part rules: display, grid and flex properties, order, sizes, margin, padding, gap, position (relative, absolute, sticky; not fixed), inset, transform, z-index up to 50.' },
  { name: 'addons/<id>.css', about: 'One file per add-on, same rules as theme.css, 100 KB each. Selectors use that add-on\'s own parts: :root [data-part="<id>:<part>"]. Sent only to that add-on\'s screens.' },
  { name: 'Code', about: 'None. No JavaScript, WebAssembly or anything that runs.' },
]
