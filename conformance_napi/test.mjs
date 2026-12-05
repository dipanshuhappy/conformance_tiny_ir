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

test('a host may say why: { fail } is a Fail with its reason, { undecidable } is not a verdict', () => {
  const c = new Conformance(AUTH, ['eci'])
  const no = c.eval(photo({ eci: '7' }), { eci: () => ({ fail: 'the bank has no such eci' }) })
  assert.deepEqual(kinds(no), ['fail'])
  assert.match(no.findings[0].message, /= "7": the bank has no such eci/, 'the value, and the reason')
  const down = c.eval(photo({ eci: '7' }), { eci: () => ({ undecidable: 'the bank is down' }) })
  assert.deepEqual(kinds(down), ['undecidable'])
  assert.match(down.findings[0].message, /the bank is down/)
})

test('an answer that is not a boolean, { fail } or { undecidable } is never a Fail', () => {
  const c = new Conformance(AUTH, ['eci'])
  for (const answer of [{ fail: 5 }, { fail: '' }, { fail: '   ' }, { reason: 'x' }, { fail: 'x', undecidable: 'y' }, [], 'no', 0, null]) {
    const r = c.eval(photo({ eci: '7' }), { eci: () => answer })
    assert.deepEqual(kinds(r), ['undecidable'], `${JSON.stringify(answer)} must not become a Fail`)
  }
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
  assert.throws(() => c.eval(JSON.stringify({ eci: '7' }), { eci }), /expected only `values` or `value`, and `unknown`/)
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
  // the old in-tree marker is no longer a marker: `true` is just a boolean
  assert.deepEqual(c.eval(photo({ r: { unknown: true } })).findings, [])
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

// ---- real values: a scalar has a kind

const whole = (value, unknown) => JSON.stringify(unknown ? { value, unknown } : { value })

test('a number is a value, and is not the string that spells it', () => {
  const s = JSON.stringify({ name: 'Msg', fields: [field('max', [{ oneOf: ['5'] }])] })
  const c = new Conformance(s, [])
  assert.equal(c.eval(photo({ max: '5' })).ok, true)
  const r = c.eval(photo({ max: 5 }))
  assert.deepEqual(kinds(r), ['fail'])
  assert.match(r.findings[0].message, /= 5 not in/)
})

test('a string refine handed a number fails it without calling the host', () => {
  const c = new Conformance(AUTH, ['eci'])
  let called = false
  const r = c.eval(photo({ eci: 5 }), { eci: () => (called = true) })
  assert.deepEqual(kinds(r), ['fail'])
  assert.match(r.findings[0].message, /not a string/)
  assert.equal(called, false)
})

// ---- the whole value: nothing is unobserved

// A message `{ name, max }`: the name must fit in `max`. One rule, two members.
const MSG = JSON.stringify({ name: 'Doc', fields: [field('msg', [{ refine: 'fits' }])] })
const fits = (m) => typeof m.name === 'string' && typeof m.max === 'number' && m.name.length <= m.max

test('a value refine is handed the whole Known value, each kind as itself', () => {
  const c = new Conformance(MSG, [], ['fits'])
  let got
  const spy = (m) => { got = m; return true }
  const msg = { name: 'Ada', max: 2.5, ok: true, note: null, tags: ['a', 1], at: { x: 0 } }
  assert.deepEqual(c.eval(whole({ msg }), { fits: spy }).findings, [])
  assert.deepEqual(got, msg)
})

test('a value refine fails a Known-illegal whole value', () => {
  const c = new Conformance(MSG, [], ['fits'])
  assert.deepEqual(c.eval(whole({ msg: { name: 'Ada', max: 3 } }), { fits }).findings, [])
  const r = c.eval(whole({ msg: { name: 'Ada', max: 2 } }), { fits })
  assert.deepEqual(kinds(r), ['fail'])
  assert.match(r.findings[0].message, /"name": "Ada"/)
})

test('a value refine never fails an observation: part of the record may be unseen', () => {
  const c = new Conformance(MSG, [], ['fits'])
  let called = false
  // the same members that fail as a whole value, handed over as an observation
  const r = c.eval(photo({ msg: { name: 'Ada', max: 2 } }), { fits: () => (called = true) })
  assert.deepEqual(kinds(r), ['undecidable'])
  assert.match(r.findings[0].message, /not observed whole/)
  assert.equal(called, false, 'the host is never shown a partial value')
})

test('a whole value with a part the host could not hand over is Undecidable', () => {
  const c = new Conformance(MSG, [], ['fits'])
  const r = c.eval(whole({ msg: { max: 2 } }, ['msg.name']), { fits })
  assert.deepEqual(kinds(r), ['undecidable'])
})

test('in a whole value a missing key is Absent, and null is the value null', () => {
  const s = JSON.stringify({ name: 'Msg', fields: [field('name', ['defined']), field('note', ['absent'])] })
  const c = new Conformance(s, [])
  // observed: `name` was not looked at; `note: null` says Absent
  assert.deepEqual(kinds(c.eval(photo({ note: null }))), ['undecidable'])
  // whole: `name` is not there; `note` is there, and is null
  const r = c.eval(whole({ note: null }))
  assert.deepEqual(r.findings.map((f) => [f.field, f.kind]), [['name', 'fail'], ['note', 'fail']])
  assert.match(r.findings[0].message, /is absent/)
  assert.match(r.findings[1].message, /is present/)
})

test('a missing member of a nested whole record is Absent too', () => {
  const s = JSON.stringify({
    name: 'Doc',
    fields: [field('msg', [{ nested: { name: 'Msg', fields: [field('name', ['defined'])] } }])],
  })
  const c = new Conformance(s, [])
  assert.deepEqual(kinds(c.eval(photo({ msg: {} }))), ['undecidable'])
  const r = c.eval(whole({ msg: {} }))
  assert.deepEqual(r.findings.map((f) => [f.field, f.kind]), [['msg.name', 'fail']])
})

test('a photo is an observation or a whole value, never both', () => {
  const c = new Conformance(MSG, [], ['fits'])
  assert.throws(() => c.eval(JSON.stringify({ values: {}, value: {} }), { fits }), /not both/)
  assert.throws(() => c.eval(JSON.stringify({ value: 'Ada' }), { fits }), /`value` must be an object/)
})

test('a name promised as both kinds of refine is a build error', () => {
  assert.throws(() => new Conformance(MSG, ['fits'], ['fits']), /promised twice/)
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
