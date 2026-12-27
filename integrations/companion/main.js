import { InstanceBase, InstanceStatus } from '@companion-module/base'
import { connection, identity, readKey, send } from './client.js'

export const UpgradeScripts = []

const text = (id, label) => ({ type: 'textinput', id, label, default: '' })
const check = (id, label, initial = false) => ({ type: 'checkbox', id, label, default: initial })
const number = (id, label, max, step = 1) => ({ type: 'number', id, label, min: 0, max, step, default: 0 })
const song = text('song', 'Song ID')
const deck = { type: 'dropdown', id: 'deck', label: 'Deck', default: 'a',
  choices: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }] }
const target = text('device', 'Paired device ID (blank for this server)')
const switches = [
  check('request', 'Allow requests', true),
  check('see_playlists', 'Show playlists'),
  check('switch_playlist', 'Allow playlist changes'),
  check('play_next', 'Allow play next'),
  check('play_now', 'Allow play now'),
  check('skip', 'Allow skipping'),
  check('approve_first', 'Require approval'),
]

const actions = {
  play_song: ['Play a song', 'player', 'play', [song]],
  play_playlist: ['Play a playlist', 'playlists', 'play', [text('id', 'Playlist ID'), check('shuffle', 'Shuffle')]],
  seek: ['Seek to player cue', 'player', 'seek', [number('seconds', 'Position in seconds', 86400, 0.001)]],
  pause: ['Pause player', 'player', 'pause', []],
  next: ['Next song', 'player', 'next', []],
  load_deck: ['Load song on deck', 'dj', 'load', [deck, song]],
  cue: ['Launch DJ cue', 'dj', 'cue', [deck, number('index', 'Cue index', 65535)]],
  play_deck: ['Play deck', 'dj', 'play', [deck]],
  session_start: ['Start guest session', 'remote', 'session_start', switches],
  session_stop: ['Stop guest session', 'remote', 'session_stop', []],
}

function parameter(field, options) {
  const value = options[field.id] ?? field.default
  switch (field.type) {
    case 'textinput':
      if (typeof value === 'string' && value.trim() && Buffer.byteLength(value) <= 512 && !/\p{Cc}/u.test(value)) return value
      break
    case 'dropdown':
      if (field.choices.some(choice => value === choice.id)) return value
      break
    case 'checkbox':
      if (typeof value === 'boolean') return value
      break
    case 'number':
      if (Number.isFinite(value) && value >= field.min && value <= field.max) {
        if (field.id === 'seconds') return Math.round(value * 1000) / 1000
        if (Number.isInteger(value)) return value
      }
  }
  throw Error('Invalid action parameter')
}

export function definitions(dispatch) {
  return Object.fromEntries(Object.entries(actions).map(([id, [name, engine, method, fields]]) => [
    id, {
      name,
      options: [...fields, target],
      callback: async ({ options }) => {
        const values = Object.fromEntries(fields.map(f => [f.id, parameter(f, options)]))
        const request = { engine, method, params: fields === switches ? { switches: values } : values }
        const device = options.device ?? ''
        if (device === '') return dispatch(request)
        if (typeof device !== 'string' || !/^[a-f0-9]{64}$/.test(device)) throw Error('Invalid paired device ID')
        return dispatch({ engine: 'server', method: 'command', params: { device, ...request } })
      },
    },
  ]))
}

export default class AmpVerse extends InstanceBase {
  getConfigFields() {
    return [
      text('endpoint', 'Server URL (wss://host:port/api)'),
      text('certificate', 'Pinned server certificate (Base64 DER)'),
      text('keyPath', 'Absolute path to the private Ed25519 PEM file'),
    ].map(field => ({ ...field, width: 12 }))
  }

  async init(config) {
    this.setVariableDefinitions({ amp_pairing_key: { name: 'AMP Verse public pairing key' } })
    this.setActionDefinitions(definitions(request => this.run(request)))
    await this.configUpdated(config)
  }

  async configUpdated(config) {
    await this.destroy()
    try {
      const conn = connection(config)
      const key = await readKey(config.keyPath)
      this.setVariableValues({ amp_pairing_key: identity(key).device_key })
      this.session = { conn, key, controller: new AbortController() }
      this.updateStatus(InstanceStatus.Ok, 'Ready to send on demand')
    } catch {
      this.updateStatus(InstanceStatus.BadConfig, 'Check the URL, certificate and key file')
    }
  }

  async run(request) {
    const session = this.session
    if (!session) throw Error('Configure AMP Verse before sending actions')
    const signal = session.controller.signal
    try {
      await send(session.conn, session.key, request, signal)
      if (!signal.aborted) this.updateStatus(InstanceStatus.Ok)
    } catch {
      if (signal.aborted) return
      this.updateStatus(InstanceStatus.ConnectionFailure, 'Check pairing, permissions and connectivity')
      throw Error('AMP Verse did not confirm this action')
    }
  }

  async destroy() {
    this.session?.controller.abort()
    this.session = undefined
    this.setVariableValues({ amp_pairing_key: '' })
  }
}
