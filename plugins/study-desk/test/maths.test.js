// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { MathsError, calc, derivative, simplify, solve } from '../maths.js'
import { mathsTools } from '../tools.js'

test('units_convert', async () => {
  expect((await calc('5 km/h to m/s')).value).toMatch(/^1\.3888888888\d* m \/ s$/)
})

test('constants_available', async () => {
  expect((await calc('speedOfLight')).value).toMatch(/299792458/)
  expect((await calc('gravitationConstant')).value).toMatch(/^6\.674\d*e-11/)
  expect((await calc('planckConstant')).value).toMatch(/^6\.626\d*e-34/)
})

test('bignumber_precision', async () => {
  expect((await calc('0.1 + 0.2')).value).toBe('0.3')
  expect(await mathsTools.calc({ expr: '0.1 + 0.2' })).toMatchObject({ content: [{ text: '= 0.3' }], structuredContent: { latex: '0.3' } })
})

test('derivative_of_polynomial', async () => {
  const { expr } = await derivative('x^3 + 2x', 'x')
  expect((await calc(`x = 2; ${expr}`)).value).toContain('14')
  expect((await simplify('2x + 3x')).expr).toBe('5 * x')
})

test('solve_linear_exact', async () => {
  expect(await solve('3x + 1 = 2', 'x')).toEqual({ solutions: ['1/3'], method: 'linear' })
  expect((await solve('0.5 x = 2', 'x')).solutions).toEqual(['4'])
})

test('solve_quadratic_exact_two_roots', async () => {
  expect(await solve('x^2 - 5x + 6 = 0', 'x')).toEqual({ solutions: ['3', '2'], method: 'quadratic' })
  expect((await solve('x^2 = 2', 'x')).solutions).toEqual(['sqrt(2)', '-sqrt(2)'])
  expect((await solve('x^2 - 2x - 1 = 0', 'x')).solutions).toEqual(['1 + sqrt(2)', '1 - sqrt(2)'])
  expect((await solve('x^2 + 1 = 0', 'x')).solutions).toEqual(['i', '-i'])
})

test('solve_transcendental_numeric', async () => {
  const { solutions, method } = await solve('cos(x) = x', 'x')
  expect(method).toBe('numeric')
  expect(solutions).toHaveLength(1)
  expect(Number(solutions[0])).toBeCloseTo(0.739085133, 8)
  expect((await solve('sin(x) = 0', 'x')).solutions).toHaveLength(5)
  expect((await solve('1/x = 0', 'x')).solutions).toEqual([])
  expect((await solve('exp(x) = 0', 'x')).solutions).toEqual([])
  expect(Number((await solve('(x - 1)^4 = 0', 'x')).solutions[0])).toBeCloseTo(1, 2)
  expect((await solve('x = pi', 'x')).solutions).toEqual(['3.141592654'])
})

test('import_in_expression_refused', async () => {
  await expect(calc('import({a: 1})')).rejects.toThrow(/not allowed/)
  await expect(calc('createUnit("foo")')).rejects.toThrow(/not allowed/)
})

test('parse_in_expression_refused', async () => {
  for (const expr of ['parse("1+1")', 'evaluate("1+1")', 'simplify("x+x")']) await expect(calc(expr), expr).rejects.toThrow(/not allowed/)
  await expect(solve('x = evaluate("1")', 'x')).rejects.toThrow(MathsError)
  // The tools still work after an expression was refused.
  expect((await calc('1 + 1')).value).toBe('2')
  expect((await simplify('x + x')).expr).toBe('2 * x')
})

test('bad_input_is_sentence', async () => {
  const bad = [() => calc('2 +'), () => calc(''), () => derivative('x', '2'), () => solve('x = 1 = 2', 'x'), () => solve('x + y = 1', 'x')]
  for (const run of bad) {
    await expect(run()).rejects.toThrow(MathsError)
    await expect(run()).rejects.toThrow(/\.$/)
  }
  expect(await mathsTools.calc({ expr: '2 +' })).toMatchObject({ isError: true })
})

test('hang_is_stopped', async () => {
  await calc('1+1')
  // 40,001 samples of a 100,000-term sum: far past the limit, with little memory.
  const slow = solve('sum(range(1, 100000)) = x^3', 'x')
  await expect(slow).rejects.toThrow('That took too long to work out, so I stopped.')
  expect((await calc('1+1')).value).toBe('2')
}, 60_000)

test('huge_matrix_refused', async () => {
  await expect(calc('ones(20000,20000)')).rejects.toThrow(MathsError)
  expect((await calc('1+1')).value).toBe('2')
}, 60_000)
