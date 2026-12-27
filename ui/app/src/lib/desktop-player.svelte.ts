// Desktop app extras for the player (issue 360): taskbar thumbnail buttons and keyboard media
// keys arrive as `amp-thumb`; the taskbar's play/pause button follows the player; and the
// song-change toast (on unless turned off in Settings › Playback).
import { hostCommand, hostEvent, inApp } from '@amp/api'
import { player } from './player.svelte'

export const desktopApp = () => inApp() && !/Android/i.test(navigator.userAgent)
const TOAST = 'amp.player.toast'
export function toastOn(): boolean { try { return localStorage.getItem(TOAST) !== '0' } catch { return true } }
export function setToastOn(on: boolean) { try { localStorage.setItem(TOAST, on ? '1' : '0') } catch { /* private mode */ } }

let started = false
export async function startDesktopPlayer() {
  if (started || !desktopApp()) return
  started = true
  await hostEvent<string>('amp-thumb', action => {
    const run = action === 'next' ? player.next() : action === 'previous' ? player.previous() : player.toggle()
    run.catch(() => {})
  })
  let playing: boolean | null = null
  let song: string | null = null
  $effect.root(() => {
    $effect(() => {
      const now = player.status === 'playing'
      if (now !== playing) { playing = now; hostCommand('set_thumb_playing', { playing: now }).catch(() => {}) }
    })
    $effect(() => {
      const id = player.now?.id ?? null
      if (id && id !== song && song !== null && player.status === 'playing' && toastOn()) hostCommand('show_song_toast', {}).catch(() => {})
      song = id
    })
  })
}
export const openPlayerWindow = (kind: 'mini' | 'micro' | 'main') => hostCommand('open_player_window', { kind })
export const closePlayerWindow = () => hostCommand('close_player_window', {})
