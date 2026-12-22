// Screens call engines through here. It unwraps a Reply into a value or throws EngineError.
import { request, subscribe } from '@amp/api'
import type { ApiError, Announcement } from '@amp/api/types'

export class EngineError extends Error {
  constructor(readonly engine: string, readonly code: ApiError['code'], message: string) { super(message) }
  /** The engine isn't in this build or isn't written yet: show a calm empty state, not an error. */
  get missing() { return this.code === 'not_installed' || this.code === 'not_implemented' }
}

export async function call<T>(engine: string, method: string, params: unknown = {}): Promise<T> {
  const reply = await request(engine, method, params)
  if ('error' in reply) throw new EngineError(engine, reply.error.code, reply.error.message)
  return reply.ok as T
}

/** Subscribe to announcements; returns a function that unsubscribes (safe to call any time). */
export function listen(topics: string[], handler: (a: Announcement) => void): () => void {
  const stop = subscribe(topics, handler).catch(() => undefined)
  return () => { stop.then(unsubscribe => unsubscribe?.()) }
}
