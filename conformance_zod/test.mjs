// Zod → Tiny. Two promises, and Zod itself is the judge of both:
//   never Fail a value Zod accepts; never pass a rule over in silence.
import assert from 'node:assert/strict'
import { inspect } from 'node:util'
import { z } from 'zod'
import { alters, fromZod } from './index.mjs'

const tests = []
const test = (name, fn) => tests.push([name, fn])
const kinds = (r) => r.findings.map((f) => f.kind)
const landed = (tiny) => Object.fromEntries(tiny.report.map((e) => [`${e.path} ${e.zod}`, e.landed]))

// One message runs through the examples. A `hi` carries a name; a `bye` does not.
const Msg = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('hi'), name: z.string().regex(/^[A-Z][a-z]+$/) }),
  z.object({ kind: z.literal('bye') }),
])

// ---- step 2: the fallback. Any Zod schema is a Tiny schema on day one.

test('a rule Tiny has no data for is still enforced, by asking Zod', () => {
  // A transform changes the value, so it is not a region. Zod is asked
  // whether the value going in is accepted.
  const tiny = fromZod(z.string().transform((s) => s.length))
  // The string part is data; the function is Zod's to run.
  assert.deepEqual(landed(tiny), { '(root) pipe': 'data', '(root) string': 'data', '(root) transform': 'zod' })
  assert.deepEqual(tiny.check('seven').findings, [])
  assert.deepEqual(kinds(tiny.check(7)), ['fail'])
})

test('the schema is data: it can be written down, and it names what it asks of Zod', () => {
  const tiny = fromZod(z.object({ kind: z.enum(['hi', 'bye']), max: z.number().min(1), at: z.date() }), { name: 'Msg' })
  const text = JSON.stringify(tiny.schema)
  assert.deepEqual(JSON.parse(text), tiny.schema)
  assert.match(text, /"oneOf":\["hi","bye"\]/)
  assert.match(text, /\{"is":"number"\},\{"range":\{"ge":1\}\}/)
  assert.match(text, /"refine":"zod:at#0"/)
})

// ---- step 3: sharper. What moves out of the fallback, Tiny reads and explains.

test('an enum, a pattern and an object land as data, with no Zod in the loop', () => {
  const tiny = fromZod(z.object({ kind: z.enum(['hi', 'bye']), eci: z.string().regex(/^[0-9]{2}$/) }))
  assert.deepEqual(landed(tiny), { '(root) object': 'data', 'kind enum': 'data', 'eci string': 'data' })
  assert.doesNotMatch(JSON.stringify(tiny.schema), /refine/)

  const r = tiny.check({ kind: 'nope', eci: '7' })
  assert.deepEqual(r.findings.map((f) => [f.path, f.kind]), [['kind', 'fail'], ['eci', 'fail']])
  assert.match(r.findings[0].message, /"nope" not in \["hi", "bye"\]/, 'the message is Tiny reading the rule')
})

test('a discriminated union is `when` on the tag', () => {
  const tiny = fromZod(Msg)
  assert.equal(landed(tiny)['(root) union'], 'data')
  assert.doesNotMatch(JSON.stringify(tiny.schema), /refine/, 'nothing is asked of Zod')
  assert.deepEqual(tiny.check({ kind: 'hi', name: 'Ada' }).findings, [])
  // A variant with a rule beyond its fields still needs Zod for that rule.
  const strict = z.discriminatedUnion('kind', [z.strictObject({ kind: z.literal('hi') }), z.object({ kind: z.literal('bye') })])
  assert.equal(landed(fromZod(strict))['(root) union'], 'data + zod')
  assert.deepEqual(kinds(fromZod(strict).check({ kind: 'hi', extra: 1 })), ['fail'])
  const fallback = z.discriminatedUnion('kind', [z.object({ kind: z.literal('hi') })], { unionFallback: true })
  assert.equal(landed(fromZod(fallback))['(root) union'], 'data + zod')
  assert.deepEqual(tiny.check({ kind: 'bye' }).findings, [])
  const r = tiny.check({ kind: 'hi' })
  assert.ok(r.findings.some((f) => f.kind === 'fail' && f.path === 'name' && /absent/.test(f.message)), JSON.stringify(r.findings))
})

test('data arms judge a photo that is only partly seen; Zod cannot', () => {
  const tiny = fromZod(Msg)
  // A static walk saw `kind` written, and nothing else.
  const wrong = tiny.checkObserved({ kind: 'nope' })
  assert.deepEqual(wrong.findings.filter((f) => f.kind === 'fail').map((f) => f.path), ['kind'])
  // Seen so far, this is legal. The rest is not known — and is not called a pass.
  const sofar = tiny.checkObserved({ kind: 'hi' })
  assert.equal(sofar.ok, true)
  assert.ok(sofar.findings.length > 0 && kinds(sofar).every((k) => k === 'undecidable'))
  // `null` in an observation: the walk saw that no name is written.
  assert.ok(tiny.checkObserved({ kind: 'hi', name: null }).findings.some((f) => f.kind === 'fail' && f.path === 'name'))
  // The same schema with the tag unread: nothing Known is illegal.
  assert.equal(tiny.checkObserved({ name: 'ada' }, ['kind']).ok, true)
})

test('a pattern is data only where JS and Rust read it alike', () => {
  const where = (re) => landed(fromZod(z.string().regex(re)))['(root) string']
  const written = (re) => JSON.stringify(fromZod(z.string().regex(re)).schema.fields[0].invariants)
  // Read, with each piece rewritten to say in Rust what it says in JS:
  assert.equal(where(/^[0-9]{2}$/), 'data')
  assert.match(written(/^\d{2}$/), /\[0-9\]\{2\}/, '\\d is ASCII digits in JS, every digit in Rust')
  assert.match(written(/^k$/i), /\[kK\]/, '/i is ASCII letters in JS; in Rust it would take the Kelvin sign')
  assert.match(written(/\d{2}/), /^.*\(\?s:\.\*\)\(\?:\[0-9\]\{2\}\)\(\?s:\.\*\)/, 'not anchored: anywhere in the string')
  assert.equal(where(/^a|b$/), 'data')
  assert.equal(where(/^(?<year>\d{4})-(?:0[1-9]|1[0-2])$/), 'data', 'groups, with or without a name')
  assert.equal(where(/^.+$/u), 'data', 'with `u`, `.` is one code point in both')
  // Not read — each of these has no Rust pattern that means the same:
  for (const [re, why] of [
    [/^.+$/, '`.` is half of "😀" without `u`'],
    [/^[^a]+$/, 'so is "anything but a"'],
    [/^\D+$/, 'and "not a digit"'],
    [/^(?=a)\w+$/, 'look-ahead'],
    [/^(a)\1$/, 'a back-reference'],
    [/\bword\b/, 'a word edge'],
    [/^a$/m, 'the m flag'],
    [/^é$/i, 'case folding past ASCII'],
    [/^\p{L}+$/u, 'a Unicode property'],
    [/^[a-z]{20001}$/, 'too large to compile'],
  ]) {
    assert.equal(where(re), 'data + zod', why)
    assert.doesNotMatch(written(re), /"matches"/, why)
  }
  // a check after one that is not read is not read either
  assert.equal(where(/^[0-9]{2}$/), 'data')
  assert.equal(landed(fromZod(z.string().trim().regex(/^[0-9]{2}$/)))['(root) string'], 'data + zod')
})

// A small generator with a fixed seed: the same strings every run.
function strings(alphabet, seeds, count) {
  let state = 12345
  // The high bits: the low ones of this formula repeat in a short cycle.
  const next = (n) => {
    state = (Math.imul(state, 1103515245) + 12345) & 0x7fffffff
    return (state >>> 12) % n
  }
  const out = new Set(seeds)
  for (const seed of seeds) {
    const chars = [...seed]
    for (let k = 0; k < 6; k++) {
      const copy = [...chars]
      const at = next(copy.length + 1)
      const op = next(3)
      if (op === 0) copy.splice(at, 0, alphabet[next(alphabet.length)])
      else if (op === 1) copy.splice(at, 1)
      else copy[Math.min(at, Math.max(copy.length - 1, 0))] = alphabet[next(alphabet.length)]
      out.add(copy.join(''))
    }
  }
  for (let tries = 0; out.size < count && tries < count * 20; tries++) {
    let s = ''
    for (let n = next(9); n > 0; n--) s += alphabet[next(alphabet.length)]
    out.add(s)
  }
  return [...out]
}

// Characters where the two languages part ways: digits and letters that are
// not ASCII, the Kelvin sign and long s (which Rust folds to k and s), the
// line ends `.` skips, a no-break space, an astral character, a combining mark.
// U+FEFF is a space to JS and not to Rust; U+0085 is the other way round.
const EDGES = ['٣', 'é', 'É', 'K', 'ſ', '\n', '\r', '\u2028', '\u2029', '\u00a0', '\ufeff', '\u0085', '\v', '\f', '\t', ' ', '😀', 'e\u0301', '_', '-', '.', '@', ':', '/', '+']

test('every pattern read as data answers as the JS pattern does', () => {
  const patterns = [
    /^\d{2}$/, /\d{2}/, /^\w+$/, /^\s*\w+\s*$/, /^[a-c]+$/i, /^k+$/i, /^[A-F0-9]{2}$/i, /^a|b$/, /^(?:ab|cd)+$/, /^(a|b)(c|d)?$/,
    /^[a-z]+@[a-z]+\.[a-z]{2,3}$/, /^\d{4}-\d{2}-\d{2}$/, /^[\w.+-]+$/, /^[\d\s]+$/, /^a.c$/u, /^[^a-c]+$/u, /^\D+$/u, /^\S+$/u, /^\W$/u,
    /^(?<y>\d{4})(?:-(?<m>\d{2}))?$/, /ab/, /^$/, /^a{2,}b{0,2}$/, /^a+?b*?$/, /^\x41\u0042\t$/, /^[\x41-\x43]+$/, /^[-a]+$/, /^[a\-z]+$/,
    /^\/path\/[a-z]+$/, /^a\.b$/, /^[.]+$/, /^[\]]+$/, /^\u{1F600}+$/u, /^😀+$/u, /^é+$/, /^[à-ÿ]+$/, /x|^y|z$/, /^(?:)$/, /(?:)/, /^[0-9a-fA-F]{8}$/,
  ]
  let compared = 0
  for (const re of patterns) {
    const tiny = fromZod(z.string().regex(re))
    assert.equal(landed(tiny)['(root) string'], 'data', `${re} should be readable`)
    assert.doesNotMatch(JSON.stringify(tiny.schema), /refine/, `${re}: nothing is asked of Zod, so this is Tiny's own answer`)
    const alphabet = [...new Set([...re.source.replace(/\\[a-zA-Z]|[\\^$.*+?()[\]{}|<>:=!,-]/g, ''), ...'abcdkKzZAF019 ', ...EDGES])]
    const seeds = [
      '', 'ab', 'abc', '12', '2024-01-31', 'a@b.co', 'kK', 'ab\n', '/path/x', 'a.b', 'AB\t', '😀😀',
      // one of each character the two languages disagree about, where a pattern would meet it
      'a\rc', 'a\nc', 'a\u2028c', 'a\u2029c', 'a😀c', 'a\u0085c', '\ufeffab', 'ab\u0085', '1\ufeff2', '1\u00852', '\ufeff', '\u0085', '\r', '٣٣', 'K', 'ſ',
    ]
    for (const s of strings(alphabet, seeds, 300)) {
      const js = re.test(s)
      const got = tiny.check(s).findings.length === 0
      assert.equal(got, js, `${re} on ${JSON.stringify(s)}: JS says ${js}, Tiny says ${got}`)
      compared++
    }
  }
  console.log(`       ${patterns.length} patterns, ${compared} strings compared`)
})

test('a format is read where its pattern is the whole rule, and only there', () => {
  const read = {
    email: z.email(), uuid: z.uuid(), guid: z.guid(), nanoid: z.nanoid(), cuid: z.cuid(), cuid2: z.cuid2(), ulid: z.ulid(), xid: z.xid(), ksuid: z.ksuid(),
    ipv4: z.ipv4(), cidrv4: z.cidrv4(), e164: z.e164(), mac: z.mac(), datetime: z.iso.datetime(), date: z.iso.date(), time: z.iso.time(),
    startsWith: z.string().startsWith('ab'), endsWith: z.string().endsWith('😀'), includes: z.string().includes('a.b'), lowercase: z.string().lowercase(), uppercase: z.string().uppercase(),
  }
  const seeds = [
    '', 'ab', 'abc', 'xab', 'a.b', 'xa.bx', 'ABC', 'aB', 'ab😀', '😀', 'a@b.co', 'A.b+c@d-e.org', 'a@b', '123e4567-e89b-12d3-a456-426614174000', '00000000-0000-0000-0000-000000000000',
    '192.168.1.1', '256.1.1.1', '10.0.0.0/8', '10.0.0.0/33', '+14155552671', '14155552671', '2024-02-29', '2023-02-29', '2024-13-01', '2024-01-01T00:00:00Z', '2024-01-01T00:00:00+05:30',
    '2024-01-01T25:00:00Z', '12:30:00', '24:00:00', 'P1D', 'PT1H', 'P', '01ARZ3NDEKTSV4RRFFQ69G5FAV', 'cjld2cjxh0000qzrmn831i7rn', 'V1StGXR8_Z5jdHi6B-myT', '00:1A:2B:3C:4D:5E', '00-1A-2B-3C-4D-5E',
  ]
  let compared = 0
  for (const [name, schema] of Object.entries(read)) {
    const tiny = fromZod(schema)
    assert.ok(tiny.report.every((line) => line.landed === 'data'), `${name}: ${JSON.stringify(tiny.report)}`)
    for (const s of strings([...'ab.@-+:/0129AZzTP= ', ...EDGES], seeds, 420)) {
      const zod = schema.safeParse(s).success
      assert.equal(tiny.check(s).findings.length === 0, zod, `${name} on ${JSON.stringify(s)}: Zod says ${zod}`)
      compared++
    }
  }
  console.log(`       ${Object.keys(read).length} formats, ${compared} strings compared`)
  // Formats that run code as well as a pattern, and anything that only borrows a name:
  for (const [name, schema] of Object.entries({
    url: z.url(), ipv6: z.ipv6(), cidrv6: z.cidrv6(), base64: z.base64(), base64url: z.base64url(), jwt: z.jwt(), emoji: z.emoji(),
    'a duration, whose pattern looks ahead': z.iso.duration(),
    'a custom format named email': z.stringFormat('email', (s) => s === 'me'), 'includes from a position': z.string().includes('ab', { position: 2 }),
  })) {
    const tiny = fromZod(schema)
    assert.doesNotMatch(JSON.stringify(tiny.schema), /"matches"/, name)
    assert.equal(tiny.report[0].landed, 'data + zod', name)
  }
  assert.deepEqual(fromZod(z.stringFormat('email', (s) => s === 'me')).check('me').findings, [])
})

test('a string, a number, a boolean and null are read as their kind', () => {
  const tiny = fromZod(z.object({ s: z.string(), n: z.number(), b: z.boolean(), z: z.null() }))
  assert.ok(Object.values(landed(tiny)).every((where) => where === 'data'), JSON.stringify(landed(tiny)))
  assert.doesNotMatch(JSON.stringify(tiny.schema), /refine/)
  assert.deepEqual(tiny.check({ s: 'a', n: 1.5, b: false, z: null }).findings, [])
  const wrong = tiny.check({ s: 5, n: '5', b: 0, z: 'null' })
  assert.deepEqual(wrong.findings.map((f) => [f.path, f.kind]), [['s', 'fail'], ['n', 'fail'], ['b', 'fail'], ['z', 'fail']])
  assert.match(wrong.findings[1].message, /= "5", not Number/, 'the string that spells 5 is not 5')
})

test('bounds and lengths are read as Zod counts them', () => {
  const tiny = fromZod(z.object({ age: z.number().int().gte(18).lt(100), name: z.string().min(1).max(3) }))
  assert.ok(Object.values(landed(tiny)).every((where) => where === 'data'), JSON.stringify(landed(tiny)))
  assert.deepEqual(tiny.check({ age: 18, name: 'Ada' }).findings, [])
  const paths = (v) => tiny.check(v).findings.filter((f) => f.kind === 'fail').map((f) => f.path)
  assert.deepEqual(paths({ age: 17, name: 'Ada' }), ['age'])
  assert.deepEqual(paths({ age: 100, name: 'Ada' }), ['age'], 'lt is exclusive')
  assert.deepEqual(paths({ age: 18.5, name: 'Ada' }), ['age'], 'int')
  assert.deepEqual(paths({ age: 18, name: '' }), ['name'])
  assert.deepEqual(paths({ age: 18, name: 'Adam' }), ['name'])
  // Zod counts code points: three of them here, in six UTF-16 units.
  assert.equal('😀😀😀'.length, 6)
  assert.deepEqual(paths({ age: 18, name: '😀😀😀' }), [])
})

test('a check after one Tiny cannot read is not read either', () => {
  // `.trim()` runs first, so `.max(3)` is about the trimmed string.
  const trimmed = z.string().trim().max(3)
  assert.equal(trimmed.safeParse(' abc ').success, true)
  const tiny = fromZod(trimmed)
  assert.doesNotMatch(JSON.stringify(tiny.schema), /"length"/, 'read here, it would fail a legal value')
  assert.deepEqual(tiny.check(' abc ').findings, [])
  assert.deepEqual(kinds(tiny.check(' abcd ')), ['fail'])
  // In the other order, `.max(3)` is about the value as given, and is read.
  assert.match(JSON.stringify(fromZod(z.string().max(3).trim()).schema), /"length":\{"max":3\}/)
  // `multipleOf` is asked of Zod, never read. Zod decides it with a tolerance
  // that grows with the number, so it calls 2^53 a multiple of 5 — and an
  // exact rule would fail a value Zod accepts.
  const fives = z.number().multipleOf(5)
  assert.equal(2 ** 53 % 5, 2)
  assert.equal(fives.safeParse(2 ** 53).success, true)
  const tiny5 = fromZod(fives)
  assert.equal(landed(tiny5)['(root) number'], 'data + zod')
  assert.doesNotMatch(JSON.stringify(tiny5.schema), /multipleOf/)
  assert.deepEqual(tiny5.check(2 ** 53).findings, [])
  assert.deepEqual(kinds(tiny5.check(7)), ['fail'])
  assert.deepEqual(fromZod(z.number().multipleOf(0.1)).check(0.3).findings, [])
})

test('"or null" is data, and null is not the same as nothing', () => {
  const tiny = fromZod(z.object({ a: z.string().nullable(), b: z.string().optional() }))
  assert.ok(Object.values(landed(tiny)).every((where) => where === 'data'), JSON.stringify(landed(tiny)))
  assert.deepEqual(tiny.check({ a: null }).findings, [])
  assert.deepEqual(tiny.check({ a: 'x', b: 'y' }).findings, [])
  assert.deepEqual(tiny.check({ b: 'y' }).findings.map((f) => [f.path, f.kind]), [['a', 'fail']], 'nullable is not optional')
  assert.deepEqual(tiny.check({ a: null, b: null }).findings.map((f) => [f.path, f.kind]), [['b', 'fail']], 'optional is not nullable')
})

test('a list is read item by item, and each item is one value', () => {
  const tiny = fromZod(z.object({ tags: z.array(z.string().min(2)).max(3), ids: z.array(z.number().int()) }))
  assert.ok(Object.values(landed(tiny)).every((where) => where === 'data'), JSON.stringify(landed(tiny)))
  assert.deepEqual(tiny.check({ tags: ['ab', 'cd'], ids: [] }).findings, [])
  const bad = tiny.check({ tags: ['ab', 'c', 5], ids: [1, 2.5] })
  assert.deepEqual(bad.findings.map((f) => f.path), ['tags', 'ids'])
  assert.match(bad.findings[0].message, /`tags\[1\]` has length 1, under 2/, 'the message names the item')
  assert.match(bad.findings[1].message, /`ids\[1\]` = 2.5, not Integer/)
  // a list inside the list is not a string, and too many items is too many
  assert.deepEqual(kinds(tiny.check({ tags: [['ab']], ids: [] })), ['fail'])
  assert.deepEqual(kinds(tiny.check({ tags: ['ab', 'cd', 'ef', 'gh'], ids: [] })), ['fail'])
})

test('data rules decide at build time what Zod can only decide at run time', () => {
  const tiny = fromZod(z.object({ age: z.number().min(18), name: z.string().max(3), tags: z.array(z.string()) }))
  // A static walk saw only `age = 10` written. That is already illegal.
  const young = tiny.checkObserved({ age: 10 })
  assert.deepEqual(young.findings.filter((f) => f.kind === 'fail').map((f) => f.path), ['age'])
  // It saw a tag that is a number, beside one it could not read.
  const tagged = tiny.checkObserved({ tags: [1] }, ['name'])
  assert.deepEqual(tagged.findings.filter((f) => f.kind === 'fail').map((f) => f.path), ['tags'])
  // And nothing it saw is illegal here — which is still not a pass.
  const sofar = tiny.checkObserved({ age: 30 })
  assert.equal(sofar.ok, true)
  assert.ok(sofar.findings.length > 0 && kinds(sofar).every((k) => k === 'undecidable'))
})

test('a union is "fits at least one", and says why when it fits none', () => {
  const tiny = fromZod(z.object({ contact: z.union([z.string(), z.number()]) }))
  assert.ok(Object.values(landed(tiny)).every((where) => where === 'data'), JSON.stringify(landed(tiny)))
  assert.match(JSON.stringify(tiny.schema), /\{"any":\[\{"is":"string"\},\{"is":"number"\}\]\}/)
  assert.deepEqual(tiny.check({ contact: 'a@b.com' }).findings, [])
  assert.deepEqual(tiny.check({ contact: 9876543210 }).findings, [])
  const no = tiny.check({ contact: true })
  assert.deepEqual(no.findings.map((f) => [f.path, f.kind]), [['contact', 'fail']])
  assert.match(no.findings[0].message, /fits none of 2 options: .*not String.*not Number/)
  // `z.xor` is "exactly one option": another rule, with its own word.
  const one = fromZod(z.xor([z.object({ a: z.string() }), z.object({ b: z.string() })]))
  assert.equal(landed(one)['(root) union'], 'data')
  assert.match(JSON.stringify(one.schema), /\{"one":\[/)
  assert.deepEqual(one.check({ a: 'x' }).findings, [])
  const both = one.check({ a: 'x', b: 'y' })
  assert.deepEqual(kinds(both), ['fail'])
  assert.match(both.findings[0].message, /fits 2 of 2 options, and exactly one must/)
})

test('a union of objects fails as soon as every option is seen to be wrong', () => {
  const Pay = z.union([z.object({ card: z.string() }), z.object({ vpa: z.string() })])
  const tiny = fromZod(z.object({ pay: Pay }))
  assert.deepEqual(tiny.check({ pay: { card: '4111' } }).findings, [])
  assert.deepEqual(tiny.check({ pay: { vpa: 'a@upi' } }).findings, [])
  // Seen in part: both members are wrong, whatever else the object holds.
  const both = tiny.checkObserved({ pay: { card: 5, vpa: 7 } })
  assert.deepEqual(both.findings.filter((f) => f.kind === 'fail').map((f) => f.path), ['pay'])
  assert.match(both.findings.find((f) => f.kind === 'fail').message, /`card` = 5.*`vpa` = 7/)
  // One option is wrong and the other is not seen yet: that one may still fit.
  const one = tiny.checkObserved({ pay: { card: 5 } })
  assert.equal(one.ok, true)
  assert.ok(kinds(one).includes('undecidable'))
})

test('a tuple is read place by place', () => {
  const tiny = fromZod(z.object({ price: z.tuple([z.string(), z.number()]) }))
  assert.ok(Object.values(landed(tiny)).every((where) => where === 'data'), JSON.stringify(landed(tiny)))
  assert.deepEqual(tiny.check({ price: ['INR', 100] }).findings, [])
  const swapped = tiny.check({ price: [100, 'INR'] })
  assert.match(swapped.findings[0].message, /`price\[0\]` = 100, not String/)
  assert.match(swapped.findings[1].message, /`price\[1\]` = "INR", not Number/)
  assert.deepEqual(kinds(tiny.check({ price: ['INR'] })), ['fail'], 'too short')
  assert.deepEqual(kinds(tiny.check({ price: ['INR', 100, 5] })), ['fail'], 'too long')
  // Only an item at the end that Zod calls optional, or gives a default, may be left out.
  const tail = (last) => fromZod(z.tuple([z.string(), last])).check(['INR']).findings.length === 0
  assert.equal(tail(z.number().optional()), true)
  assert.equal(tail(z.number().default(1)), true)
  assert.equal(tail(z.any()), false, 'z.any() takes undefined, and still has to be there')
  // after the listed places, every further item by one rule
  const tailed = fromZod(z.tuple([z.string()], z.number()))
  assert.equal(landed(tailed)['(root) tuple'], 'data')
  assert.deepEqual(tailed.check(['a']).findings, [])
  assert.deepEqual(tailed.check(['a', 1, 2]).findings, [])
  assert.match(tailed.check(['a', 1, 'x']).findings[0].message, /`value\[2\]` = "x", not Number/)
})

test('a strict object, a catchall and a record are a rule for the names not listed', () => {
  const strict = fromZod(z.strictObject({ name: z.string() }))
  assert.ok(Object.values(landed(strict)).every((where) => where === 'data'), JSON.stringify(landed(strict)))
  assert.match(JSON.stringify(strict.schema), /"rest":\["absent"\]/)
  assert.deepEqual(strict.check({ name: 'Ada' }).findings, [])
  assert.deepEqual(strict.check({ name: 'Ada', age: 5 }).findings.map((f) => [f.path, f.kind]), [['age', 'fail']])
  // Seen in part: `age` is not listed and it is there. That is illegal already.
  assert.deepEqual(strict.checkObserved({ age: 5 }).findings.filter((f) => f.kind === 'fail').map((f) => f.path), ['age'])
  // Seen in part, with nothing extra: other names may exist, so it is not a pass.
  const sofar = strict.checkObserved({ name: 'Ada' })
  assert.equal(sofar.ok, true)
  assert.ok(sofar.findings.some((f) => f.kind === 'undecidable' && /names not seen may exist/.test(f.message)))

  const scores = fromZod(z.record(z.string(), z.number().min(0)))
  assert.ok(Object.values(landed(scores)).every((where) => where === 'data'), JSON.stringify(landed(scores)))
  assert.deepEqual(scores.check({ maths: 90, physics: 80 }).findings, [])
  assert.deepEqual(scores.check({}).findings, [])
  const wrong = scores.check({ maths: 90, physics: 'eighty' })
  assert.ok(wrong.findings.length > 0 && wrong.findings.every((f) => f.path === 'physics' && f.kind === 'fail'), JSON.stringify(wrong.findings))

  const extra = fromZod(z.object({ name: z.string() }).catchall(z.number()))
  assert.deepEqual(extra.check({ name: 'Ada', a: 1, b: 2 }).findings, [])
  assert.deepEqual(extra.check({ name: 'Ada', a: 'one' }).findings.map((f) => [f.path, f.kind]), [['a', 'fail']])

  // Names from an enum: every one of them, and no others — a strict object in disguise.
  const ab = fromZod(z.record(z.enum(['a', 'b']), z.number()))
  assert.equal(landed(ab)['(root) record'], 'data')
  assert.deepEqual(ab.check({ a: 1, b: 2 }).findings, [])
  assert.deepEqual(ab.check({ a: 1 }).findings.map((f) => [f.path, f.kind]), [['b', 'fail']])
  assert.deepEqual(ab.check({ a: 1, b: 2, c: 3 }).findings.map((f) => [f.path, f.kind]), [['c', 'fail']])
  // `partialRecord`: the same names, each one optional
  const some = fromZod(z.partialRecord(z.enum(['a', 'b']), z.number()))
  assert.deepEqual(some.check({}).findings, [])
  assert.deepEqual(some.check({ c: 3 }).findings.map((f) => [f.path, f.kind]), [['c', 'fail']])
  // names with a rule of their own are still Zod's
  assert.equal(landed(fromZod(z.record(z.string().min(2), z.number())))['(root) record'], 'zod')
})

test('a name the photo cannot carry makes the object a hole', () => {
  const tiny = fromZod(z.record(z.string(), z.number()))
  const symbol = { a: 1, [Symbol('s')]: 2 }
  assert.equal(z.record(z.string(), z.number()).safeParse(symbol).success, false, 'Zod sees the symbol key')
  const none = tiny.check(symbol)
  assert.ok(none.findings.length > 0 && kinds(none).every((k) => k === 'undecidable'))
  assert.match(none.unseen[0].why, /symbol key/)
  const proto = JSON.parse('{"__proto__": 1, "a": 2}')
  assert.deepEqual(Object.keys(proto), ['__proto__', 'a'])
  assert.ok(kinds(tiny.check(proto)).every((k) => k === 'undecidable'))
})

test('a key may be missing only where Zod says so, which is not "takes undefined"', () => {
  // z.any() takes undefined — and its key still has to be there.
  const any = z.object({ x: z.any() })
  assert.equal(z.any().safeParse(undefined).success, true)
  assert.equal(any.safeParse({}).success, false)
  assert.deepEqual(fromZod(any).check({}).findings.map((f) => [f.path, f.kind]), [['x', 'fail']])
  assert.deepEqual(fromZod(any).check({ x: 1 }).findings, [])
  // optional and default: the key may be missing
  for (const child of [z.string().optional(), z.string().default('d'), z.string().nullish()]) {
    assert.deepEqual(fromZod(z.object({ x: child })).check({}).findings, [])
  }
  // The value itself has no key: nothing at all is `undefined`, and z.any() takes it.
  assert.deepEqual(fromZod(z.any()).check(undefined).findings, [])
  assert.deepEqual(kinds(fromZod(z.string()).check(undefined)), ['fail'])
})

test('a schema that names itself is a rule used by name', () => {
  // A tree: a number, and a list of trees.
  const Tree = z.object({ v: z.number(), get kids() { return z.array(Tree) } })
  const tiny = fromZod(Tree)
  assert.ok(tiny.report.every((line) => line.landed === 'data'), JSON.stringify(tiny.report))
  assert.doesNotMatch(JSON.stringify(tiny.schema), /refine/, 'nothing is asked of Zod')
  assert.deepEqual(Object.keys(tiny.schema.defs), ['object#0'])
  assert.deepEqual(tiny.check({ v: 1, kids: [{ v: 2, kids: [{ v: 3, kids: [] }] }] }).findings, [])
  const deep = tiny.check({ v: 1, kids: [{ v: 2, kids: [{ v: 'x', kids: [] }] }] })
  assert.ok(deep.findings.length > 0 && kinds(deep).every((k) => k === 'fail'), JSON.stringify(deep.findings))
  // seen in part: a number three levels down that is a string is illegal already
  const part = tiny.checkObserved({ kids: [{ kids: [{ v: 'x' }] }] })
  assert.ok(part.findings.some((f) => f.kind === 'fail'), JSON.stringify(part.findings))
})

test('z.lazy is the schema it names, and may name itself', () => {
  // JSON, the usual way: a string, a number, a list of JSON, or a record of JSON.
  const Json = z.lazy(() => z.union([z.string(), z.number(), z.null(), z.array(Json), z.record(z.string(), Json)]))
  const tiny = fromZod(Json)
  assert.ok(tiny.report.every((line) => line.landed === 'data'), JSON.stringify(tiny.report))
  assert.deepEqual(tiny.check({ a: [1, 'two', { b: null }] }).findings, [])
  assert.deepEqual(kinds(tiny.check({ a: [1, true] })), ['fail'])
  // a getter that builds a new schema each time never meets itself: it is cut off, and Zod asked
  const endless = () => z.lazy(() => z.object({ next: endless().optional() }))
  const cut = fromZod(endless())
  assert.ok(cut.report.some((line) => line.landed === 'zod' && /deeper than Tiny follows/.test(line.why)))
  assert.deepEqual(cut.check({ next: { next: {} } }).findings, [])
  assert.ok(kinds(cut.check({ next: { next: 5 } })).includes('fail'))
})

// ---- what Zod changes: default, catch, pipe, transform, coerce

test('going in: a default, a catch and a pipe are read as data', () => {
  const tiny = fromZod(z.object({
    tag: z.string().min(2).default('none'),
    any: z.string().catch('x'),
    both: z.string().pipe(z.string().max(3)),
    len: z.string().transform((s) => s.length),
  }))
  const where = landed(tiny)
  assert.equal(where['tag default'], 'data')
  assert.equal(where['any catch'], 'data')
  assert.equal(where['both pipe'], 'data')
  assert.equal(where['len transform'], 'zod', 'only the function is asked of Zod')
  assert.deepEqual(tiny.check({ any: 5, both: 'ab', len: 'x' }).findings, [], 'tag may be missing; a catch takes anything')
  const bad = tiny.check({ tag: 'a', both: 'abcd', len: 5 })
  assert.deepEqual(bad.findings.filter((f) => f.kind === 'fail').map((f) => f.path), ['tag', 'both', 'len'])
  assert.match(bad.findings.find((f) => f.path === 'both').message, /length 4, over 3/)
})

test('going in: a missing key takes the default, and the default must pass', () => {
  const bad = z.object({ x: z.string().prefault(5) })
  assert.equal(bad.safeParse({}).success, false, 'Zod parses the prefault, and 5 is not a string')
  assert.deepEqual(kinds(fromZod(bad).check({})), ['fail'])
  assert.deepEqual(fromZod(z.object({ x: z.string().prefault('ok') })).check({}).findings, [])
})

test('coming out: a default is always there, a coercion is its kind, and a plain object has no other names', () => {
  const S = z.object({ tag: z.string().default('none'), n: z.coerce.number().min(1), name: z.string() })
  const out = fromZod(S, { io: 'output' })
  assert.equal(out.io, 'output')
  assert.deepEqual(out.check({ tag: 'none', n: 5, name: 'Ada' }).findings, [])
  const paths = (v) => [...new Set(out.check(v).findings.filter((f) => f.kind === 'fail').map((f) => f.path))]
  assert.deepEqual(paths({ n: 5, name: 'Ada' }), ['tag'], 'coming out, the default has filled it')
  assert.deepEqual(paths({ tag: 'none', n: '5', name: 'Ada' }), ['n'], 'coming out, a coerced number is a number')
  assert.deepEqual(paths({ tag: 'none', n: 0, name: 'Ada' }), ['n'])
  assert.deepEqual(paths({ tag: 'none', n: 5, name: 'Ada', extra: 1 }), ['extra'], 'Zod drops names it does not list')
  // and going in, every one of those is fine
  const into = fromZod(S)
  assert.deepEqual(into.check({ n: '5', name: 'Ada', extra: 1 }).findings, [])
})

test('coming out: a transform is whatever it returns, and a pipe after it is data', () => {
  const S = z.object({
    len: z.string().transform((s) => s.length),
    age: z.string().transform(Number).pipe(z.number().min(18)),
    short: z.string().trim().max(3),
  })
  const out = fromZod(S, { io: 'output' })
  assert.equal(landed(out)['len pipe'], 'part not checked', 'nothing to check: a function may return anything')
  assert.deepEqual(out.check({ len: 'anything', age: 20, short: 'abc' }).findings, [])
  const f = out.check({ len: 1, age: 15, short: ' abcd ' }).findings.filter((x) => x.kind === 'fail')
  assert.deepEqual(f.map((x) => x.path), ['age', 'short'])
  assert.match(f[0].message, /= 15, not >= 18/, 'read as data, and said as data')
  // a rewriting check starts the value afresh: `.trim()` comes before `.max(3)`, so only max holds
  assert.deepEqual(out.check({ len: 1, age: 20, short: ' a ' }).findings, [])
})

test('Observe, run by Zod: what comes out, from what is seen going in', () => {
  const S = z.object({
    age: z.string().transform(Number).pipe(z.number().min(18)),
    tag: z.string().default('none'),
    name: z.string().trim(),
    n: z.coerce.number(),
  })
  const out = fromZod(S, { io: 'output' })
  // A static walk saw only `age = "15"`. Zod runs on it; 15 is what comes out, and it is under 18.
  const seen = out.observeOutput({ age: '15' })
  assert.deepEqual(seen.seen, {}, 'Zod rejects "15": there is no output for it')
  const ok = out.observeOutput({ age: '20', name: '  Ada ', n: '7', tag: null })
  assert.deepEqual(ok.seen, { age: 20, name: 'Ada', n: 7, tag: 'none' }, 'each part run, and the default filled in for a tag known to be absent')
  assert.deepEqual(out.checkObserved(ok.seen, ok.unknown).findings.filter((f) => f.kind === 'fail'), [])
  // Not seen at all, a defaulted field still comes out: there, value not known.
  const later = out.observeOutput({ age: '20' })
  assert.ok(later.unknown.includes('tag'))
  assert.ok(!later.unknown.includes('n'), 'a coercion that was not seen may not come out at all')
  // A part that was there and unread stays unread.
  assert.ok(out.observeOutput({ age: '20' }, ['name']).seen.name === undefined)
})

test('coming out: a value Zod hands back is never failed', () => {
  let checked = 0
  for (const [name, schema] of Object.entries(SCHEMAS)) {
    const out = fromZod(schema, { io: 'output' })
    for (const value of VALUES) {
      let r
      try {
        r = schema.safeParse(value)
      } catch {
        continue
      }
      if (!r.success) continue
      const result = out.check(r.data)
      const fails = result.findings.filter((f) => f.kind === 'fail')
      if (fails.length) assert.fail(`${name}: Zod handed back ${inspect(r.data)} and Tiny failed it: ${inspect(fails)}`)
      checked++
    }
  }
  assert.ok(checked > 1000, `only ${checked} outputs checked`)
  console.log(`       ${checked} values Zod handed back, none failed coming out`)
})

test('Observe, run by Zod, gives what Zod gives on a value seen whole', () => {
  let compared = 0
  for (const [name, schema] of Object.entries(SCHEMAS)) {
    const out = fromZod(schema, { io: 'output' })
    for (const value of VALUES) {
      // whole: a scalar or a list of scalars, which an observation can carry in full
      const flat = (v) => v !== null && v !== undefined && (typeof v !== 'object' || (Array.isArray(v) && v.every((x) => x !== null && typeof x !== 'object' && x !== undefined)))
      if (!flat(value) || typeof value === 'bigint' || typeof value === 'function' || (typeof value === 'number' && !Number.isFinite(value))) continue
      let r
      try {
        r = schema.safeParse(value)
      } catch {
        continue
      }
      const { seen, unknown } = out.observeOutput(value)
      if (r.success && flat(r.data)) {
        // What a photo cannot carry (half a surrogate pair) is there and unread.
        if (unknown.length) assert.deepEqual([seen, unknown], [undefined, ['']], `${name} on ${JSON.stringify(value)}`)
        else assert.deepEqual(seen, r.data, `${name} on ${JSON.stringify(value)}`)
        compared++
      }
      // Rejected: a schema that changes the value has no output for it; one that
      // changes nothing passes the value through, for the checks to judge.
      if (!r.success) {
        const expected = alters(schema) ? undefined : value
        assert.deepEqual(seen, expected, `${name} on ${JSON.stringify(value)}: rejected`)
      }
    }
  }
  assert.ok(compared > 300, `only ${compared} compared`)
  console.log(`       ${compared} outputs of Observe, run by Zod, equal to Zod's`)
})

// ---- a rule left with Zod says Zod's reason

test('a rule left with Zod fails with what Zod says', () => {
  const reason = (schema, value) => {
    const fail = fromZod(schema).check(value).findings.find((f) => f.kind === 'fail')
    assert.ok(fail, `${schema._zod.def.type} on ${JSON.stringify(value)} should fail`)
    return fail.message
  }
  assert.match(reason(z.url(), 'not a url'), /Zod: Invalid URL/)
  const fits = z.object({ name: z.string(), max: z.number() }).refine((m) => m.name.length <= m.max, { message: 'name must fit in max' })
  assert.match(reason(fits, { name: 'Ada', max: 2 }), /Zod: name must fit in max/)
  assert.match(reason(z.number().multipleOf(5), 7), /Zod: Invalid number: must be a multiple of 5/)
  // inside the value Zod was handed, it names where
  const keyed = z.record(z.string().min(2), z.number())
  assert.match(reason(keyed, { bb: 'x' }), /Zod: at bb: Invalid input: expected number, received string/)
  // every message is Zod's own, word for word
  for (const [schema, value] of [[z.url(), 'x'], [fits, { name: 'Ada', max: 2 }], [z.ipv6(), '1.2.3.4']]) {
    const zodSays = schema.safeParse(value).error.issues[0].message
    assert.ok(reason(schema, value).includes(zodSays), zodSays)
  }
})

// ---- step 4: never lose a rule.

test('the refines Zod\'s own JSON Schema export drops are kept', () => {
  const schema = z
    .object({ a: z.string().refine((x) => x.startsWith('k')), b: z.number().min(5) })
    .refine((o) => o.a.length < o.b)
  // Zod's exporter: both refines are gone, and it says nothing.
  assert.doesNotMatch(JSON.stringify(z.toJSONSchema(schema)), /refine|startsWith|length/)

  const tiny = fromZod(schema)
  assert.deepEqual(landed(tiny), { '(root) object': 'data + zod', 'a string': 'data + zod', 'b number': 'data' })
  assert.deepEqual(tiny.check({ a: 'kay', b: 5 }).findings, [])
  assert.ok(tiny.check({ a: 'jay', b: 5 }).findings.some((f) => f.path === 'a' && f.kind === 'fail'), 'the field refine')
  const cross = tiny.check({ a: 'kayak', b: 5 })
  assert.deepEqual(cross.findings.map((f) => [f.path, f.kind]), [['(root)', 'fail']], 'the object refine')
})

test('every Zod node has a line in the report, and every line says where it landed', () => {
  const tiny = fromZod(
    z.object({
      msg: Msg,
      tags: z.array(z.enum(['a', 'b'])).min(1),
      at: z.date().optional(),
      meta: z.strictObject({ id: z.string() }).nullable(),
    }),
  )
  for (const line of tiny.report) {
    assert.ok(['data', 'data + zod', 'zod'].includes(line.landed), JSON.stringify(line))
    if (line.landed !== 'data') assert.ok(line.why, `no reason given: ${JSON.stringify(line)}`)
  }
  // and the reason is the true one: a bare string has no check to blame
  const why = (schema) => fromZod(schema).report[0].why
  assert.equal(why(z.string().min(2)), undefined, 'all of it is data: nothing to explain')
  assert.match(why(z.url()), /Zod still runs `url`/)
  assert.match(why(z.string().trim().max(3)), /Zod still runs `overwrite`, and any check after it/)
  assert.match(why(z.coerce.string()), /coercion/)
  assert.match(why(z.literal([1n, 'a'])), /not a string, a number, a boolean or null/)
  const paths = tiny.report.map((e) => e.path)
  for (const path of ['(root)', 'msg', 'tags', 'at', 'meta']) assert.ok(paths.includes(path), path)
})

// ---- the photo: Tiny holds JSON values, and says so when a value is not one.

test('a part Tiny cannot hold is Undecidable there, and decided everywhere else', () => {
  const tiny = fromZod(z.object({ kind: z.enum(['hi', 'bye']), at: z.date() }))
  const r = tiny.check({ kind: 'nope', at: new Date(0) })
  assert.deepEqual(r.findings.map((f) => [f.path, f.kind]), [['kind', 'fail'], ['at', 'undecidable']])
  assert.deepEqual(r.unseen.map((u) => u.path), ['at'])
  assert.match(r.unseen[0].why, /Date/)
  // legal as far as Tiny can see — and Tiny does not call it a pass
  const ok = tiny.check({ kind: 'hi', at: new Date(0) })
  assert.equal(ok.ok, true)
  assert.deepEqual(kinds(ok), ['undecidable'])
})

test('`undefined` under a key is not the same as no key, so it is not guessed', () => {
  // The key is there; what it holds is not something Tiny can carry. So the
  // photo says "there, and not known" — which is all a strict object needs.
  const strict = z.strictObject({ a: z.string() })
  assert.equal(strict.safeParse({ a: 'x', extra: undefined }).success, false, 'Zod sees the key')
  const r = fromZod(strict).check({ a: 'x', extra: undefined })
  assert.deepEqual(r.findings.map((f) => [f.path, f.kind]), [['extra', 'fail']])
  assert.deepEqual(r.unseen.map((u) => u.path), ['extra'])
  // Where "there, and not known" is not enough to decide, nothing is decided.
  const loose = z.object({ a: z.string().optional() })
  assert.equal(loose.safeParse({ a: undefined }).success, true)
  const open = fromZod(loose).check({ a: undefined })
  assert.ok(open.findings.length > 0 && kinds(open).every((k) => k === 'undecidable'), JSON.stringify(open.findings))
})

test('a rule Zod cannot run synchronously is never scored as a pass or a fail', () => {
  // Zod throws as soon as the async rule runs. Asking "is an empty slot legal"
  // already runs it here, so the translation itself is refused…
  assert.throws(() => fromZod(z.any().refine(async () => true)), /cannot translate `\(root\)`/)
  // …and where it only runs for some values, those values are Undecidable.
  const tiny = fromZod(z.object({ a: z.string().refine(async () => true) }))
  assert.ok(kinds(tiny.check({ a: 5 })).every((k) => k === 'fail'), 'not a string: the async rule never ran')
  const r = tiny.check({ a: 'x' })
  assert.deepEqual(kinds(r), ['undecidable'])
  assert.match(r.findings[0].message, /threw/)
})

test('two variants under one tag: Tiny picks neither, and gives no verdict Zod does not give', () => {
  const twice = z.discriminatedUnion('kind', [
    z.object({ kind: z.literal('hi'), name: z.string() }),
    z.object({ kind: z.literal('hi'), name: z.number() }),
  ])
  assert.throws(() => twice.safeParse({ kind: 'hi', name: 'Ada' }), /Duplicate discriminator/, 'Zod itself cannot use it')
  const tiny = fromZod(twice)
  assert.deepEqual(landed(tiny), { '(root) union': 'zod' }, 'no `when` was written for an ambiguous tag')
  assert.deepEqual(kinds(tiny.check({ kind: 'hi', name: 'Ada' })), ['undecidable'])
})

// ---- the oracle. Zod is asked the same question, for every schema and value.

const Tree = z.object({ v: z.number(), get kids() { return z.array(Tree) } })
const SCHEMAS = {
  enum: z.enum(['hi', 'bye']),
  literal: z.literal('hi'),
  'literal mixed': z.literal(['a', 5]),
  pattern: z.string().regex(/^[0-9]{2}$/),
  'pattern \\d': z.string().regex(/\d{2}/),
  'pattern i': z.string().regex(/^[a-b]+$/i),
  'pattern alt': z.string().regex(/^a|b$/),
  string: z.string(),
  'string min': z.string().min(2),
  email: z.email(),
  number: z.number().min(5),
  'key any': z.object({ x: z.any() }),
  'key prefault bad': z.object({ x: z.string().prefault(5) }),
  'key prefault': z.object({ x: z.string().min(2).prefault('ok') }),
  'catch object': z.object({ kind: z.enum(['hi', 'bye']).catch('hi'), n: z.number().catch(0) }),
  'pipe to schema': z.string().pipe(z.string().max(3)),
  'pipe object': z.object({ kind: z.enum(['hi', 'bye']) }).pipe(z.object({ kind: z.literal('hi') })),
  'transform pipe': z.string().transform(Number).pipe(z.number().min(5)),
  'transform object': z.object({ a: z.string().transform((s) => s.length) }),
  preprocess: z.preprocess((x) => (typeof x === 'string' ? x.trim() : x), z.string().min(2)),
  'coerce min': z.coerce.number().min(5),
  'coerce boolean': z.coerce.boolean(),
  'trim then max': z.object({ s: z.string().trim().max(3) }),
  'default in tuple': z.tuple([z.string(), z.number().default(1)]),
  'key unknown': z.object({ x: z.unknown() }),
  'key undefined': z.object({ x: z.undefined() }),
  'key default': z.object({ x: z.string().default('d') }),
  'key catch': z.object({ x: z.string().catch('c') }),
  'key nullish': z.object({ x: z.string().nullish() }),
  'key exact optional': z.object({ x: z.string().exactOptional() }),
  'key lazy optional': z.object({ x: z.lazy(() => z.string().optional()) }),
  'key optional readonly': z.object({ x: z.string().optional().readonly() }),
  'key nonoptional': z.object({ x: z.string().optional().nonoptional() }),
  'key union optional': z.object({ x: z.union([z.string(), z.number().optional()]) }),
  'tagged, key any': z.discriminatedUnion('kind', [z.object({ kind: z.literal('hi'), x: z.any() }), z.object({ kind: z.literal('bye'), x: z.string().optional() })]),
  'union scalars': z.union([z.string(), z.number()]),
  'union of objects': z.union([z.object({ a: z.string() }), z.object({ b: z.string() })]),
  'union object or list': z.union([z.object({ kind: z.enum(['hi', 'bye']) }), z.array(z.number()), z.null()]),
  'union with optional': z.object({ x: z.union([z.string(), z.undefined()]) }),
  'union refine': z.union([z.string(), z.number()]).refine((v) => v !== 'nope'),
  xor: z.xor([z.object({ a: z.string() }), z.object({ b: z.string() })]),
  'tuple pair': z.tuple([z.string(), z.number()]),
  'tuple optional tail': z.tuple([z.string(), z.number().optional()]),
  'tuple default tail': z.tuple([z.string(), z.number().default(1)]),
  'tuple optional head': z.tuple([z.string().optional(), z.number()]),
  'tuple any tail': z.tuple([z.string(), z.any()]),
  'tuple rest': z.tuple([z.string()], z.number()),
  'tuple optional rest': z.tuple([z.string(), z.number().optional()], z.boolean()),
  'tuple rest of objects': z.tuple([z.string()], z.object({ kind: z.enum(['hi', 'bye']) })),
  'tagged strict': z.discriminatedUnion('kind', [z.strictObject({ kind: z.literal('hi') }), z.object({ kind: z.literal('bye'), name: z.string() })]),
  'tagged refine': z.discriminatedUnion('kind', [z.object({ kind: z.literal('hi') }), z.object({ kind: z.literal('bye') })]).refine((m) => m.name !== 'x'),
  'tagged nested': z.object({ msg: z.discriminatedUnion('kind', [z.object({ kind: z.literal('hi'), name: z.string() }), z.object({ kind: z.literal('bye') })]) }),
  'xor scalars': z.xor([z.string(), z.number(), z.literal('hi')]),
  'record enum optional': z.record(z.enum(['a', 'b']), z.string().optional()),
  'record literal key': z.record(z.literal('a'), z.number()),
  'partial string record': z.partialRecord(z.string(), z.number()),
  'lazy json': (() => { const J = z.lazy(() => z.union([z.string(), z.number(), z.null(), z.array(J), z.record(z.string(), J)])); return J })(),
  'lazy plain': z.lazy(() => z.enum(['hi', 'bye'])),
  'recursive optional': (() => { const N = z.object({ kind: z.enum(['hi', 'bye']), get msg() { return N.optional() } }); return N })(),
  'recursive twice': (() => { const N = z.object({ v: z.number(), get kids() { return z.array(N) } }); return z.object({ a: N.optional(), b: N.optional() }) })(),
  'tuple empty': z.tuple([]),
  'tuple of objects': z.tuple([z.object({ kind: z.enum(['hi', 'bye']) }), z.array(z.string())]),
  'strict nested': z.object({ msg: z.strictObject({ kind: z.enum(['hi', 'bye']) }) }),
  'strict a number': z.strictObject({ a: z.number() }),
  'catchall a number': z.object({ a: z.number() }).catchall(z.number()),
  'strict optional': z.strictObject({ kind: z.enum(['hi', 'bye']), name: z.string().optional() }),
  catchall: z.object({ kind: z.enum(['hi', 'bye']) }).catchall(z.number()),
  'catchall optional': z.object({ kind: z.enum(['hi', 'bye']) }).catchall(z.string().nullable()),
  'record numbers': z.record(z.string(), z.number()),
  'record of objects': z.record(z.string(), z.object({ kind: z.enum(['hi', 'bye']) })),
  'record enum keys': z.record(z.enum(['a', 'b']), z.string()),
  'record partial': z.partialRecord(z.enum(['a', 'b']), z.string()),
  'record key rule': z.record(z.string().min(2), z.number()),
  'record refine': z.record(z.string(), z.number()).refine((r) => Object.keys(r).length < 2),
  'string max': z.string().max(3),
  'string length': z.string().length(2),
  'string min + pattern': z.string().min(1).regex(/^[a-b]+$/),
  'string trim max': z.string().trim().max(3),
  'string max trim': z.string().max(3).trim(),
  'string lower': z.string().toLowerCase(),
  'string nullable': z.string().nullable(),
  'string nullish': z.string().nullish(),
  'number plain': z.number(),
  'number window': z.number().gt(0).lte(7),
  int: z.int(),
  'number int': z.number().int().min(0),
  int32: z.int32(),
  uint32: z.uint32(),
  float32: z.float32(),
  'multiple of 5': z.number().multipleOf(5),
  'multiple of 0.1': z.number().multipleOf(0.1),
  'literal scalars': z.literal([5, 'a', true, null]),
  'literal zero': z.literal(0),
  'enum numbers': z.enum({ A: 1, B: 2 }),
  'coerce string': z.coerce.string(),
  'array of string': z.array(z.string()),
  'array of number max': z.array(z.number().min(5)).max(2),
  'array of nullable': z.array(z.enum(['hi', 'bye']).nullable()),
  'array of array': z.array(z.array(z.string())),
  'array of object nullable': z.array(z.object({ code: z.enum(['05', '06']) }).nullable()),
  'array refine': z.array(z.string()).refine((xs) => xs.length !== 1),
  boolean: z.boolean(),
  null: z.null(),
  undefined: z.undefined(),
  any: z.any(),
  never: z.never(),
  date: z.date(),
  object: z.object({ kind: z.enum(['hi', 'bye']), name: z.string().optional() }),
  'object strict': z.strictObject({ kind: z.enum(['hi', 'bye']) }),
  'object loose': z.looseObject({ kind: z.enum(['hi', 'bye']) }),
  'object refine': z.object({ name: z.string(), max: z.number() }).refine((m) => m.name.length <= m.max),
  'object nested': z.object({ msg: z.object({ kind: z.enum(['hi', 'bye']), name: z.string().optional() }) }),
  'object nested optional': z.object({ msg: z.object({ kind: z.enum(['hi', 'bye']) }).optional() }),
  'object nested nullable': z.object({ msg: z.object({ kind: z.enum(['hi', 'bye']) }).nullable() }),
  'array of enum': z.array(z.enum(['hi', 'bye'])),
  'array of pattern': z.array(z.string().regex(/^[0-9]{2}$/)),
  'array of object': z.array(z.object({ code: z.enum(['05', '06']) })),
  'array min': z.array(z.string()).min(1),
  'object of array': z.object({ items: z.array(z.object({ code: z.enum(['05', '06']) })) }),
  tuple: z.tuple([z.string(), z.number()]),
  Msg,
  'union shared key': z.discriminatedUnion('kind', [
    z.object({ kind: z.literal('hi'), name: z.enum(['Ada']) }),
    z.object({ kind: z.enum(['bye', 'nope']), name: z.string().regex(/^[0-9]{2}$/).optional() }),
  ]),
  union: z.union([z.string(), z.object({ kind: z.literal('hi') })]),
  intersection: z.intersection(z.object({ a: z.string() }), z.object({ b: z.string() })),
  'optional enum': z.enum(['hi', 'bye']).optional(),
  'nullable enum': z.enum(['hi', 'bye']).nullable(),
  'optional refine': z.string().optional().refine((x) => x !== 'nope'),
  default: z.object({ kind: z.enum(['hi', 'bye']).default('hi') }),
  transform: z.string().transform((s) => s.length),
  coerce: z.coerce.number(),
  record: z.record(z.string(), z.number()),
  recursive: Tree,
  readonly: z.object({ kind: z.enum(['hi', 'bye']) }).readonly(),
}

const VALUES = [
  undefined, null, 'hi', 'bye', 'nope', '', '05', '005', '٣٣', '05\n', 'a', 'b', 'ab', 'A', 'x@y.co',
  0, 5, 7, 2.5, -1, NaN, Infinity, true, false, 10n, new Date(0), () => 1,
  -0, 1, 2, 0.3, 0.1, 10, 15, 2 ** 53, 2 ** 53 - 1, -(2 ** 31) - 1, 2 ** 31, 2 ** 32, 1e39, -1e39, 1e-7,
  ' abc ', ' abcd ', 'ABC', 'abc', 'aa', '😀', '😀😀', 'e\u0301', '\ud83d', 'a\ud83d',
  [1], [5, 10], [5, 10, 15], [1, 'a'], [[1]], [['a']], [['a', 5]], ['hi', null], [null, null], ['ab'], ['\ud83d'],
  [{ code: '05' }, null], { a: null }, { a: 5 },
  ['INR', 100], [100, 'INR'], ['INR'], ['INR', 100, 5], ['INR', 'x'], ['INR', null], ['INR', undefined], [undefined, 100],
  [{ kind: 'hi' }, ['a']], [{ kind: 'nope' }, ['a']], [{ kind: 'hi' }, [1]],
  { b: 'y' }, { a: 'x', b: 2 }, { a: 1, b: 2 }, { ab: 1 }, { ab: 1, c: 2 }, { a: { kind: 'hi' } }, { a: { kind: 'nope' } },
  { kind: 'hi', n: 1 }, { kind: 'hi', n: 'one' }, { kind: 'hi', n: null }, { x: 'a' }, { x: 5 }, { x: undefined }, { x: null },
  { kind: 'hi', x: 1 }, { kind: 'bye', x: 'a' }, { kind: 'bye', x: 1 },
  { msg: { kind: 'hi', extra: 1 } }, { a: 1, [Symbol('s')]: 2 }, JSON.parse('{"__proto__": 1, "a": 2}'), JSON.parse('{"__proto__": {"kind": "hi"}}'), JSON.parse('{"__proto__": "x", "a": 2}'),
  [], ['hi'], ['hi', 'bye'], ['hi', 5], [['hi']], [null], [undefined], ['05', '7'], ['05', '06'], ['a', 5], ['a', 5, 5],
  [{ kind: 'hi' }], [{ code: '05' }], [{ code: '99' }], [[{ code: '05' }]], [{ code: '05' }, 'x'], new Array(2),
  {}, { kind: 'hi' }, { kind: 'hi', name: 'Ada' }, { kind: 'hi', name: 'ada' }, { kind: 'bye' }, { kind: 'bye', name: 'Ada' },
  { kind: 'bye', name: '05' }, { kind: 'nope', name: 'Ada' }, { kind: 'nope' }, { kind: 5 }, { kind: null }, { kind: ['hi'] },
  { kind: 'hi', name: 5 }, { kind: 'hi', name: null }, { kind: 'hi', name: undefined }, { kind: 'hi', extra: 1 },
  { kind: 'hi', name: 'Ada', extra: undefined }, { kind: undefined }, { name: 'Ada' },
  { a: 'x', b: 'y' }, { a: 'x' }, { a: 1, b: 'y' }, { name: 'Ada', max: 2 }, { name: 'Ada', max: 3 }, { x: 1, y: 2 }, { x: 1, y: 'two' },
  { msg: { kind: 'hi', name: 'Ada' } }, { msg: { kind: 'nope' } }, { msg: null }, { msg: [] }, { msg: 'hi' }, { msg: [{ kind: 'hi' }] },
  { msg: { kind: 'hi', at: new Date(0) } }, { msg: { kind: 'nope', at: new Date(0) } },
  { items: [{ code: '05' }] }, { items: [{ code: '99' }] }, { items: [] }, { items: 'x' }, { items: [[{ code: '05' }]] },
  { 'a.b': new Date(0) }, { kind: 'hi', 'a.b': NaN }, new (class Box { kind = 'hi' })(), Object.assign(Object.create(null), { kind: 'hi' }),
  { v: 1, kids: [] }, { v: 1, kids: [{ v: 2, kids: [] }] }, { v: 1, kids: [{ v: 'x', kids: [] }] },
  { kind: 'hi', msg: { kind: 'bye', msg: { kind: 'nope' } } }, { kind: 'hi', msg: { kind: 'bye' } }, { a: { v: 1, kids: [] }, b: { v: 1, kids: [{ v: 'x', kids: [] }] } },
  { a: [1, 'two', { b: null }] }, { a: [1, true] }, [1, [2, [3, ['x', { y: [null] }]]]], [1, [2, [true]]], ['a', true, false], ['a', 1, true], ['a', { kind: 'hi' }, { kind: 'nope' }],
]

test('for every schema and every value, Tiny never contradicts Zod', () => {
  const show = (v) => { try { return JSON.stringify(v, (_, x) => (x === undefined ? '<undefined>' : x)) ?? String(v) } catch { return String(v) } }
  let decided = 0
  let undecided = 0
  for (const [name, schema] of Object.entries(SCHEMAS)) {
    const tiny = fromZod(schema)
    for (const value of VALUES) {
      const zodSays = schema.safeParse(value).success
      const r = tiny.check(value)
      const fails = r.findings.filter((f) => f.kind === 'fail')
      const open = r.findings.filter((f) => f.kind === 'undecidable')
      const where = `${name} on ${show(value)}: zod=${zodSays} tiny=${JSON.stringify(r.findings)}`
      assert.equal(r.ok, fails.length === 0, where)
      if (fails.length) {
        // Fail only Known-illegal: a Fail on a value Zod accepts is a tightened rule.
        assert.equal(zodSays, false, `FAILED A LEGAL VALUE — ${where}`)
        decided++
      } else if (open.length === 0) {
        // No finding at all is a pass, and it must be Zod's pass. Anything else
        // is a rule that was lost on the way.
        assert.equal(zodSays, true, `LOST A RULE — ${where}`)
        decided++
      } else {
        // Neither: Tiny gives no verdict. That is never a mood — it is a part
        // of the value Tiny could not hold, and it is named.
        assert.ok(r.unseen.length > 0, `UNDECIDED WITH NOTHING UNSEEN — ${where}`)
        undecided++
      }
    }
  }
  const total = Object.keys(SCHEMAS).length * VALUES.length
  assert.equal(decided + undecided, total)
  assert.ok(decided > total * 0.8, `only ${decided} of ${total} decided`)
  console.log(`       ${Object.keys(SCHEMAS).length} schemas × ${VALUES.length} values = ${total} checks; ${decided} decided, ${undecided} undecided (a hole in the value)`)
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
    console.log(`  FAIL ${name}\n       ${e.message.split('\n').slice(0, 6).join('\n       ')}`)
  }
}
console.log(`\n${failed ? 'FAILED' : 'passed'}: ${failed} failing`)
process.exit(failed ? 1 : 0)
