import { describe, expect, it } from 'vitest'
import { bpmFits, camelotFits } from './camelot'

describe('fits last song', () => {
  it('matches neighbours on the Camelot wheel', () => {
    expect(camelotFits('8A', '8A')).toBe(true)
    expect(camelotFits('8A', '9A')).toBe(true)
    expect(camelotFits('12A', '1A')).toBe(true)
    expect(camelotFits('8A', '8B')).toBe(true)
    expect(camelotFits('8A', '10A')).toBe(false)
    expect(camelotFits('8A', '9B')).toBe(false)
    expect(camelotFits(null, '8A')).toBe(false)
  })
  it('matches tempo within 6 %, also at half and double time', () => {
    expect(bpmFits(124, 128)).toBe(true)
    expect(bpmFits(124, 140)).toBe(false)
    expect(bpmFits(64, 128)).toBe(true)
    expect(bpmFits(null, 128)).toBe(false)
  })
})
