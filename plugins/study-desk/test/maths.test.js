// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { MathsError, calc, derivative, simplify, solve } from '../maths.js'
import { mathsTools } from '../tools.js'

test('units_convert', () => {
  expect(calc('5 km/h to m/s').value).toMatch(/^1\.3888888888\d* m \/ s$/)
})

test('constants_available', () => {
  expect(calc('speedOfLight').value).toMatch(/299792458/)
  expect(calc('gravitationConstant').value).toMatch(/^6\.674\d*e-11/)
  expect(calc('planckConstant').value).toMatch(/^6\.626\d*e-34/)
})

test('bignumber_precision', () => {
  expect(calc('0.1 + 0.2').value).toBe('0.3')
  expect(mathsTools.calc({ expr: '0.1 + 0.2' })).toMatchObject({ content: [{ text: '= 0.3' }], structuredContent: { latex: '0.3' } })
})

test('derivative_of_polynomial', () => {
  const { expr } = derivative('x^3 + 2x', 'x')
  expect(calc(`x = 2; ${expr}`).value).toContain('14')
  expect(simplify('2x + 3x').expr).toBe('5 * x')
})

test('solve_linear_exact', () => {
  expect(solve('3x + 1 = 2', 'x')).toEqual({ solutions: ['1/3'], method: 'linear' })
  expect(solve('0.5 x = 2', 'x').solutions).toEqual(['4'])
})

test('solve_quadratic_exact_two_roots', () => {
  expect(solve('x^2 - 5x + 6 = 0', 'x')).toEqual({ solutions: ['3', '2'], method: 'quadratic' })
  expect(solve('x^2 = 2', 'x').solutions).toEqual(['sqrt(2)', '-sqrt(2)'])
  expect(solve('x^2 - 2x - 1 = 0', 'x').solutions).toEqual(['1 + sqrt(2)', '1 - sqrt(2)'])
  expect(solve('x^2 + 1 = 0', 'x').solutions).toEqual(['i', '-i'])
})

test('solve_transcendental_numeric', () => {
  const { solutions, method } = solve('cos(x) = x', 'x')
  expect(method).toBe('numeric')
  expect(solutions).toHaveLength(1)
  expect(Number(solutions[0])).toBeCloseTo(0.739085133, 8)
  expect(solve('sin(x) = 0', 'x').solutions).toHaveLength(5)
  expect(solve('1/x = 0', 'x').solutions).toEqual([])
  expect(solve('exp(x) = 0', 'x').solutions).toEqual([])
  expect(Number(solve('(x - 1)^4 = 0', 'x').solutions[0])).toBeCloseTo(1, 2)
  expect(solve('x = pi', 'x').solutions).toEqual(['3.141592654'])
})

test('import_in_expression_refused', () => {
  expect(() => calc('import({a: 1})')).toThrow(/not allowed/)
  expect(() => calc('createUnit("foo")')).toThrow(/not allowed/)
})

test('parse_in_expression_refused', () => {
  for (const expr of ['parse("1+1")', 'evaluate("1+1")', 'simplify("x+x")']) expect(() => calc(expr), expr).toThrow(/not allowed/)
  expect(() => solve('x = evaluate("1")', 'x')).toThrow(MathsError)
  // The tools still work after an expression was refused.
  expect(calc('1 + 1').value).toBe('2')
  expect(simplify('x + x').expr).toBe('2 * x')
})

test('bad_input_is_sentence', () => {
  const bad = [() => calc('2 +'), () => calc(''), () => derivative('x', '2'), () => solve('x = 1 = 2', 'x'), () => solve('x + y = 1', 'x')]
  for (const run of bad) {
    expect(run).toThrow(MathsError)
    expect(run).toThrow(/\.$/)
  }
  expect(mathsTools.calc({ expr: '2 +' })).toMatchObject({ isError: true })
})
