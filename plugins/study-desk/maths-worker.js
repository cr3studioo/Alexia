// SPDX-License-Identifier: AGPL-3.0-only
import { parentPort } from 'node:worker_threads'
import { all, create } from 'mathjs'

/**
 * The mathjs work of maths.js, run in its own thread so a runaway expression can be stopped.
 * Two mathjs instances, BigNumber for `calc` and plain numbers for the algebra. In both, the
 * functions that could change the parser are disabled inside expressions
 * (mathjs.org/docs/expressions/security.html).
 */

const MAX_LENGTH = 2000
const LIMIT = 1e6
const MAX_ROOTS = 5

class MathsError extends Error {}

function locked(config) {
  const math = create(all, config)
  // Taken before the override: reading them builds them with the real parser.
  const own = {
    format: math.format,
    parse: math.parse,
    evaluate: math.evaluate,
    simplify: math.simplify,
    derivative: math.derivative,
    rationalize: math.rationalize,
    fraction: math.fraction,
  }
  const names = ['import', 'createUnit', 'reviver', 'evaluate', 'parse', 'simplify', 'derivative', 'resolve', 'rationalize']
  const refuse = (name) => () => {
    throw new Error(`The function ${name} is not allowed in an expression.`)
  }
  math.import(Object.fromEntries(names.map((name) => [name, refuse(name)])), { override: true })
  return { math, ...own }
}

const big = locked({ number: 'BigNumber', precision: 32 })
const plain = locked({})

function text(value, what) {
  if (typeof value !== 'string' || value.trim() === '') throw new MathsError(`Give ${what}.`)
  if (value.length > MAX_LENGTH) throw new MathsError('That expression is too long.')
  return value.trim()
}

function name(variable) {
  const v = text(variable, 'the variable')
  if (!/^[A-Za-z_]\w*$/.test(v)) throw new MathsError(`"${v}" is not a variable name.`)
  return v
}

/** Run `work`, turning whatever mathjs throws into one sentence. */
function guarded(work) {
  try {
    return work()
  } catch (error) {
    if (error instanceof MathsError) throw error
    const why = String(error?.message ?? error).replace(/\.$/, '')
    throw new MathsError(`That could not be worked out: ${why}.`)
  }
}

function tex(value) {
  try {
    return plain.parse(value).toTex()
  } catch {
    return value
  }
}

function calc(expr) {
  const source = text(expr, 'an expression')
  return guarded(() => {
    const result = big.evaluate(source, new Map())
    if (result === undefined || typeof result === 'function') throw new MathsError('That expression has no value.')
    const value = big.format(result, { lowerExp: -9, upperExp: 25 })
    return { value, latex: tex(value) }
  })
}

const written = (node) => ({ expr: node.toString(), latex: node.toTex() })

function simplify(expr) {
  const source = text(expr, 'an expression')
  return guarded(() => written(plain.simplify(source)))
}

function derivative(expr, variable) {
  const source = text(expr, 'an expression')
  const v = name(variable)
  return guarded(() => written(plain.derivative(source, v)))
}

function solve(equation, variable) {
  const source = text(equation, 'an equation')
  const v = name(variable)
  const sides = source.split('=')
  if (sides.length > 2 || /[<>!]=|==/.test(source) || sides.some((s) => s.trim() === '')) {
    throw new MathsError('Give one equation with a single "=" sign.')
  }
  return guarded(() => {
    const node = plain.parse(sides.length === 2 ? `(${sides[0]}) - (${sides[1]})` : source)
    const symbols = new Set(
      node.filter((n, path, parent) => n.isSymbolNode && !(parent?.isFunctionNode && path === 'fn')).map((n) => n.name),
    )
    if (!symbols.has(v)) throw new MathsError(`The equation does not contain ${v}.`)
    const other = [...symbols].find((s) => s !== v && plain.math[s] === undefined)
    if (other) throw new MathsError(`Only one variable can be solved for, and ${other} has no value.`)

    const c = symbols.size === 1 ? polynomial(node) : undefined
    if (c && c.length <= 3) {
      return { solutions: exact(c), method: c.length === 3 ? 'quadratic' : 'linear' }
    }
    return { solutions: numeric(node.compile(), v), method: 'numeric' }
  })
}

/** Coefficients from the constant upwards, or undefined when it is not a polynomial. */
function polynomial(node) {
  let found
  try {
    found = plain.rationalize(node, {}, true)
  } catch {
    return undefined
  }
  if (found.denominator || found.variables.length !== 1 || found.coefficients.length === 0) return undefined
  const c = found.coefficients.map(Number)
  if (!c.every(Number.isFinite)) return undefined
  while (c.length > 0 && c.at(-1) === 0) c.pop()
  if (c.length === 0) throw new MathsError('Both sides are the same, so every value solves it.')
  return c
}

const gcd = (a, b) => (b === 0 ? Math.abs(a) : gcd(b, a % b))

function ratio(top, bottom) {
  const g = gcd(top, bottom) * Math.sign(bottom)
  const [n, d] = [top / g, bottom / g]
  return d === 1 ? String(n) : `${n}/${d}`
}

/** The roots of a polynomial of degree 2 or less, as fractions and square roots. */
function exact(c) {
  // Only a constant left: no value makes it zero.
  if (c.length === 1) return []
  const fractions = c.map((x) => plain.fraction(x))
  const scale = fractions.reduce((lcm, f) => (lcm / gcd(lcm, Number(f.d))) * Number(f.d), 1)
  const whole = fractions.map((f) => (Number(f.s) * Number(f.n) * scale) / Number(f.d))
  const [k0, k1, k2 = 0] = whole
  const disc = k1 * k1 - 4 * k2 * k0
  if (![...whole, disc].every(Number.isSafeInteger)) throw new MathsError('Those coefficients are too large to solve exactly.')
  if (k2 === 0) return [ratio(-k0, k1)]
  const sign = Math.sign(k2)
  const [a, b] = [k2 * sign, k1 * sign]
  if (disc === 0) return [ratio(-b, 2 * a)]
  // sqrt(|disc|) = k * sqrt(m), with the squares taken out of m.
  let k = 1
  let m = Math.abs(disc)
  for (let f = 2; f * f <= m && f <= 1e6; f += 1) {
    while (m % (f * f) === 0) {
      m /= f * f
      k *= f
    }
  }
  if (disc > 0 && m === 1) return [ratio(-b + k, 2 * a), ratio(-b - k, 2 * a)]
  const g = gcd(gcd(b, k), 2 * a)
  const [p, q, d] = [-b / g, k / g, (2 * a) / g]
  const root = [q === 1 ? '' : String(q), m === 1 ? '' : `sqrt(${m})`, disc < 0 ? 'i' : ''].filter(Boolean).join(' * ') || '1'
  return ['+', '-'].map((op) => {
    const top = p === 0 ? `${op === '-' ? '-' : ''}${root}` : `${p} ${op} ${root}`
    if (d === 1) return top
    return p === 0 ? `${top} / ${d}` : `(${top}) / ${d}`
  })
}

/** Up to MAX_ROOTS real roots in [-LIMIT, LIMIT], keeping the ones nearest zero. */
function numeric(code, v) {
  const scope = new Map()
  const f = (x) => {
    scope.set(v, x)
    const y = code.evaluate(scope)
    return typeof y === 'number' ? y : NaN
  }

  // Samples spaced evenly in asinh: dense near zero, sparse far out. A refused or unknown
  // function throws on the first one, so it is never reported as "no roots".
  const HALF = 20_000
  const edge = Math.asinh(LIMIT * 100)
  const xs = Array.from({ length: 2 * HALF + 1 }, (_, i) => Math.sinh(((i - HALF) / HALF) * edge) / 100)
  const ys = xs.map(f)
  const roots = []
  const add = (r) => {
    if (Math.abs(r) <= LIMIT * 1.000001 && !roots.some((o) => Math.abs(o - r) <= 1e-6 * Math.max(1, Math.abs(r)))) roots.push(r)
  }

  for (let i = 0; i < xs.length; i += 1) {
    const [before, y, after] = [ys[i - 1], ys[i], ys[i + 1]]
    // A run of zeros is underflow (exp(x) far left), not a row of roots.
    if (y === 0) {
      if (before !== 0 && after !== 0) add(xs[i])
      continue
    }
    if (y * after < 0) {
      let [lo, hi] = [xs[i], xs[i + 1]]
      for (let n = 0; n < 100; n += 1) {
        const mid = (lo + hi) / 2
        if (f(mid) * y > 0) lo = mid
        else hi = mid
      }
      const r = (lo + hi) / 2
      const left = Math.abs(f(r))
      // A pole or a jump also changes sign, but the value there does not shrink.
      if (left <= 1e-9 || left <= 1e-3 * Math.min(Math.abs(y), Math.abs(after))) add(r)
    } else if (Math.abs(y) < Math.abs(before) && Math.abs(y) < Math.abs(after) && y * before > 0 && y * after > 0) {
      // A root that only touches zero: Newton from the dip.
      let x = xs[i]
      for (let n = 0; n < 100; n += 1) {
        const h = 1e-6 * Math.max(1, Math.abs(x))
        const step = f(x) / ((f(x + h) - f(x - h)) / (2 * h))
        if (!Number.isFinite(step)) break
        x -= step
      }
      if (Math.abs(f(x)) <= 1e-10 && x > xs[i - 1] && x < xs[i + 1]) add(x)
    }
  }

  return roots
    .sort((a, b) => Math.abs(a) - Math.abs(b))
    .slice(0, MAX_ROOTS)
    .sort((a, b) => a - b)
    .map((r) => String(Math.abs(r) < 1e-12 ? 0 : Number(r.toPrecision(10))))
}

const work = { calc, simplify, derivative, solve }

parentPort.on('message', ({ op, args }) => {
  try {
    parentPort.postMessage({ result: work[op](...args) })
  } catch (error) {
    parentPort.postMessage({ error: String(error?.message ?? error), maths: error instanceof MathsError })
  }
})
parentPort.postMessage('ready')
