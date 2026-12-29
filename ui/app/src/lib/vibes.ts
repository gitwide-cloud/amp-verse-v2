import catalogue from './vibes.json'

export type Style = typeof catalogue[number]['id']
const defaultVibe = catalogue.find(v => v.default) ?? catalogue[0]
export const vibeGroups = [...new Set(catalogue.map(v => v.group))].map(name => ({
  name, vibes: catalogue.filter(v => v.group === name),
}))

/** Normalize stale preferences and options from earlier releases. */
export function vibeFor(id?: string) {
  return catalogue.find(v => v.id === id) ?? defaultVibe
}
