// The law across the boundary: Fail only Known-illegal. What depends on this
// value is a Score; what is wrong with the caller's wiring throws.
import { createRequire } from 'node:module'
import assert from 'node:assert/strict'

const { Conformance } = createRequire(import.meta.url)('./conformance.node')

const field = (name, invariants) => ({ name, locator: { path: name }, invariants })
const photo = (values, unknown) => JSON.stringify(unknown ? { values, unknown } : { values })

// `eci` is a domain name. The kernel owns no such rule — the host does.
const AUTH = JSON.stringify({ name: 'Auth', fields: [field('eci', [{ refine: 'eci' }])] })
const eci = (s) => /^[0-9]{2}$/.test(s)

const kinds = (r) => r.findings.map((f) => f.kind)
const tests = []
const test = (name, fn) => tests.push([name, fn])

// ---- value-dependent: a Score

test('a host refine fails on a Known-illegal value', () => {
  const c = new Conformance(AUTH, ['eci'])
  const bad = c.eval(photo({ eci: '7' }), { eci })
  assert.equal(bad.ok, false)
  assert.deepEqual(kinds(bad), ['fail'])
  assert.match(bad.findings[0].message, /refine failed/)
  assert.equal(c.eval(photo({ eci: '05' }), { eci }).ok, true)
})

test('a host that throws for this value is Undecidable, not Fail', () => {
  const c = new Conformance(AUTH, ['eci'])
  const r = c.eval(photo({ eci: '7' }), { eci: () => { throw new Error('db is down') } })
  assert.deepEqual(kinds(r), ['undecidable'])
  assert.match(r.findings[0].message, /threw/)
})

test('a host answering undefined is Undecidable, not Fail', () => {
  const c = new Conformance(AUTH, ['eci'])
  const r = c.eval(photo({ eci: '7' }), { eci: () => undefined })
  assert.deepEqual(kinds(r), ['undecidable'], 'undefined must not coerce to false')
})

// ---- the caller's wiring: throws, never a silent green

test('no impls object when the schema cites a name throws', () => {
  const c = new Conformance(AUTH, ['eci'])
  assert.throws(() => c.eval(photo({ eci: '7' })), /got no impls/)
})

test('a promised name missing from impls throws', () => {
  const c = new Conformance(AUTH, ['eci'])
  assert.throws(() => c.eval(photo({ eci: '7' }), {}), /no implementation for refine `eci`/)
})

test('an impl that is not a function throws', () => {
  const c = new Conformance(AUTH, ['eci'])
  assert.throws(() => c.eval(photo({ eci: '7' }), { eci: true }), /not a function/)
})

test('a name the host never promised is a build error', () => {
  assert.throws(() => new Conformance(AUTH, []), /no refine named `eci`/)
})

test('a photo in the old flat shape throws instead of reading as unobserved', () => {
  const c = new Conformance(AUTH, ['eci'])
  assert.throws(() => c.eval(JSON.stringify({ eci: '7' }), { eci }), /expected only `values` and `unknown`/)
})

// ---- reentrancy

test('a refine that calls eval again gets its own table and hands the outer back', () => {
  const TWO = JSON.stringify({
    name: 'Auth',
    fields: [field('a', [{ refine: 'eci' }]), field('b', [{ refine: 'eci' }])],
  })
  const c = new Conformance(TWO, ['eci'])
  let inner
  const reenter = (s) => {
    inner = c.eval(photo({ a: '05', b: 'xx' }), { eci })
    return eci(s)
  }
  const outer = c.eval(photo({ a: '05', b: '7' }), { eci: reenter })
  assert.deepEqual(inner.findings.map((f) => [f.field, f.kind]), [['b', 'fail']], 'nested eval scored with its own table')
  assert.deepEqual(outer.findings.map((f) => [f.field, f.kind]), [['b', 'fail']], 'outer table survived the nested eval')
  // and the binding is still usable afterwards
  assert.equal(c.eval(photo({ a: '05', b: '06' }), { eci }).ok, true)
})

// ---- the photo: three facts, kept apart by shape

test('unobserved is not Absent', () => {
  const c = new Conformance(AUTH, ['eci'])
  const r = c.eval(photo({}), { eci })
  assert.equal(r.ok, true, 'a field nobody wrote is not illegal')
  assert.deepEqual(kinds(r), ['undecidable'])
})

test('explicit null is Absent, and Absent fails a refine', () => {
  const c = new Conformance(AUTH, ['eci'])
  const r = c.eval(photo({ eci: null }), { eci })
  assert.deepEqual(kinds(r), ['fail'])
  assert.match(r.findings[0].message, /absent/)
})

test('Unknown is listed out of the value tree, and is not Fail', () => {
  const c = new Conformance(AUTH, ['eci'])
  const r = c.eval(photo({}, ['eci']), { eci })
  assert.deepEqual(kinds(r), ['undecidable'])
  assert.match(r.findings[0].message, /Unknown/)
})

test('a record with a key literally named "unknown" is still a record', () => {
  const R = JSON.stringify({ name: 'R', fields: [field('r', ['defined'])] })
  const c = new Conformance(R, [])
  const r = c.eval(photo({ r: { unknown: 'yes' } }))
  assert.deepEqual(r.findings, [], 'defined on a Record passes; it was not read as Unknown')
  // the old in-tree marker is no longer a marker — and a boolean is not a photo value
  assert.throws(() => c.eval(photo({ r: { unknown: true } })), /not a photo value/)
})

test('a nested unknown path creates its parent record', () => {
  const NEST = JSON.stringify({
    name: 'RReq',
    fields: [field('report', [{ nested: { name: 'Report', fields: [field('code', [{ oneOf: ['05'] }])] } }])],
  })
  const c = new Conformance(NEST, [])
  const r = c.eval(photo({}, ['report.code']))
  assert.equal(r.ok, true)
  assert.ok(r.findings.some((f) => f.kind === 'undecidable' && /code/.test(f.message)))
  // and the same path, Known and illegal, fails
  assert.equal(c.eval(photo({ report: { code: '99' } })).ok, false)
})

test('a path listed as both a value and unknown throws', () => {
  const c = new Conformance(AUTH, ['eci'])
  assert.throws(() => c.eval(photo({ eci: '05' }, ['eci']), { eci }), /both as a value and as unknown/)
})

// ---- no host needed

test('data-only schemas need no host at all', () => {
  const msg = JSON.stringify({
    name: 'Msg',
    fields: [
      field('kind', [{ oneOf: ['hi', 'bye'] }]),
      field('name', [{ when: { pred: { eq: { field: 'kind', lit: 'hi' } }, then: 'defined' } }]),
    ],
  })
  const c = new Conformance(msg, [])
  assert.equal(c.eval(photo({ kind: 'hi', name: 'Ada' })).ok, true)
  assert.equal(c.eval(photo({ kind: 'hi', name: null })).ok, false)
  assert.equal(c.eval(photo({ kind: 'nope', name: 'Ada' })).ok, false)
})

test('a pattern needs no host and stays full-string', () => {
  const s = JSON.stringify({ name: 'Auth', fields: [field('eci', [{ matches: '\\d{2}' }])] })
  const c = new Conformance(s, [])
  assert.equal(c.eval(photo({ eci: '05' })).ok, true)
  assert.equal(c.eval(photo({ eci: '005' })).ok, false, 'substring match would pass')
})

const only = process.argv[2]
let failed = 0
for (const [name, fn] of tests) {
  if (only && !name.includes(only)) continue
  try {
    fn()
    console.log(`  ok   ${name}`)
  } catch (e) {
    failed++
    console.log(`  FAIL ${name}\n       ${e.message.split('\n')[0]}`)
  }
}
console.log(`\n${failed ? 'FAILED' : 'passed'}: ${failed} failing`)
process.exit(failed ? 1 : 0)
