import { describe, expect, it } from 'vitest'
import { deviceShort, tileColor } from './library'

describe('library helpers', () => {
  it('shortens device names like the design', () => {
    expect(deviceShort('This PC')).toBe('PC')
    expect(deviceShort('Home server')).toBe('SRV')
    expect(deviceShort("Pedro's phone")).toBe('PH')
    expect(deviceShort('Living Room TV')).toBe('TV')
    expect(deviceShort('Garage Box')).toBe('GB')
  })
  it('gives a song the same tile color every time', () => {
    expect(tileColor('abc')).toBe(tileColor('abc'))
  })
})
