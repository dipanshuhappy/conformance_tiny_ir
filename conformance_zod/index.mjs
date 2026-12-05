// A frontend: Zod → Schema. It is not a checker — Eval scores the one Schema.
//
// Two rules hold for every Zod node, and the tests hold them to it.
//
//   Never lose a rule. A rule this file cannot write as data is handed back to
//   Zod as a named refine over the whole value. So the coarsest lowering of any
//   Zod schema is one refine that asks Zod, and it is always available.
//
//   Never tighten a rule. A data arm is only ever something the Zod node
//   already implies. Zod stays in the conjunction unless the data arms are
//   known to say exactly what the node says.
//
// `report` lists where each rule landed. Nothing is dropped without a line.
import { createRequire } from 'node:module'
import { quoted, tinyPattern } from './pattern.mjs'

const { Conformance } = createRequire(import.meta.url)('../conformance_napi/conformance.node')

const ROOT = 'value'
const at = (path, key) => (path ? `${path}.${key}` : key)
const shown = (path) => path || '(root)'
/** A kernel path, without the one slot this frontend seats the value in. */
const below = (path) => shown(path.slice(ROOT.length).replace(/^\./, ''))

// ---- Zod → SchemaData

const strings = (xs) => xs.length > 0 && xs.every((x) => typeof x === 'string')
const finite = (x) => typeof x === 'number' && Number.isFinite(x)
/** A value Tiny holds as one scalar: what JSON can write down. */
const scalar = (x) => typeof x === 'string' || typeof x === 'boolean' || x === null || finite(x)

/** The exact values an enum or literal node accepts, or null when they are not all scalars. */
function allowed(node) {
  const def = node?._zod.def
  if (!def || def.checks?.length || !['enum', 'literal'].includes(def.type)) return null
  const values = [...(node._zod.values ?? [])]
  return values.length > 0 && values.every(scalar) ? values : null
}

/** The strings a discriminator node allows, or null when it is not that simple. */
function tags(node) {
  const values = allowed(node)
  return values && strings(values) ? values : null
}

// ---- a node's checks → data words

/** Zod's number formats, as the kind and bounds they stand for. */
const FORMAT = {
  safeint: [{ is: 'integer' }],
  int32: [{ is: 'integer' }, { range: { ge: -2147483648, le: 2147483647 } }],
  uint32: [{ is: 'integer' }, { range: { ge: 0, le: 4294967295 } }],
  float32: [{ range: { ge: -3.4028234663852886e38, le: 3.4028234663852886e38 } }],
  float64: [],
}

const count = (n) => Number.isSafeInteger(n) && n >= 0

// Formats whose whole rule is their pattern. Zod's other formats (url, ipv6,
// base64, jwt, …) run code as well, and a custom format may carry any name —
// so a format is known by its class, never by what it calls itself.
const PATTERN_ONLY = ['$ZodCheckRegex', '$ZodGUID', '$ZodUUID', '$ZodEmail', '$ZodNanoID', '$ZodCUID', '$ZodCUID2', '$ZodULID', '$ZodXID', '$ZodKSUID', '$ZodISODateTime', '$ZodISODate', '$ZodISOTime', '$ZodISODuration', '$ZodIPv4', '$ZodMAC', '$ZodCIDRv4', '$ZodE164', '$ZodEmoji']
const ANY = '(?s:.*)'

/** A string check as one pattern for the whole string, or null. */
function stringPattern(check) {
  const c = check._zod.def
  const is = (name) => check._zod.traits.has(name)
  const around = (literal, write) => (typeof literal === 'string' && quoted(literal) !== null ? write(quoted(literal)) : null)
  if (is('$ZodCustomStringFormat')) return null
  if (is('$ZodCheckStartsWith')) return around(c.prefix, (p) => p + ANY)
  if (is('$ZodCheckEndsWith')) return around(c.suffix, (p) => ANY + p)
  // `includes(x, position)` counts in UTF-16 units; plain `includes(x)` does not count.
  if (is('$ZodCheckIncludes')) return c.position === undefined ? around(c.includes, (p) => ANY + p + ANY) : null
  // "No capital letter anywhere" is the same sentence about units and about code points.
  if (is('$ZodCheckLowerCase')) return c.pattern?.source === '^[^A-Z]*$' ? '[^A-Z]*' : null
  if (is('$ZodCheckUpperCase')) return c.pattern?.source === '^[^a-z]*$' ? '[^a-z]*' : null
  return PATTERN_ONLY.some(is) && c.pattern instanceof RegExp ? tinyPattern(c.pattern) : null
}

/** One check as data words, or null when Tiny cannot read it. */
function readCheck(type, check) {
  const c = check._zod.def
  switch (c.check) {
    case 'min_length':
      return count(c.minimum) ? [{ length: { min: c.minimum } }] : null
    case 'max_length':
      return count(c.maximum) ? [{ length: { max: c.maximum } }] : null
    case 'length_equals':
      return count(c.length) ? [{ length: { min: c.length, max: c.length } }] : null
    case 'greater_than':
      return type === 'number' && finite(c.value) ? [{ range: c.inclusive ? { ge: c.value } : { gt: c.value } }] : null
    case 'less_than':
      return type === 'number' && finite(c.value) ? [{ range: c.inclusive ? { le: c.value } : { lt: c.value } }] : null
    // `multiple_of` is not read. Zod decides it with a tolerance that grows
    // with the number: past about 1e15 every number is "a multiple of 5".
    // Tiny's `multipleOf` is exact, so it would fail values Zod accepts.
    case 'number_format':
      return FORMAT[c.format] ?? null
    case 'string_format': {
      const pattern = stringPattern(check)
      return pattern === null ? null : [{ matches: pattern }]
    }
    default:
      return null
  }
}

/**
 * A node's checks as data words — in the order Zod runs them, up to the first
 * one Tiny cannot read. A check may change the value (`.trim()`), and every
 * check after it sees the changed one; so nothing after an unread check is
 * read. A format schema (`z.int()`, `z.email()`) is its own first check.
 */
function readChecks(node, cx) {
  const def = node._zod.def
  let arms = []
  for (const check of [...(def.check ? [node] : []), ...(def.checks ?? [])]) {
    // On the way out, a check that rewrites the value starts it afresh: what
    // came before was about a value that is gone. Only what follows holds.
    if (cx.io === 'output' && OVERWRITE(check)) {
      arms = []
      continue
    }
    const words = readCheck(def.type, check)
    if (!words) return { arms, unread: check._zod.def.format ?? check._zod.def.check }
    arms.push(...words)
  }
  return { arms, unread: null }
}

const stillRuns = (unread) => unread && `Zod still runs \`${unread}\`, and any check after it`

const OVERWRITE = (check) => check._zod.def.check === 'overwrite'

/**
 * Whether what comes out of Zod can differ from what went in: a transform, a
 * pipe, a default, a catch, a coercion, a check that rewrites (`.trim()`).
 * With `strips`, a plain object counts too: it drops the names it does not list.
 */
export function alters(node, strips = true, seen = new Set()) {
  if (seen.has(node)) return false
  seen.add(node)
  const def = node._zod.def
  if (['pipe', 'transform', 'default', 'prefault', 'catch'].includes(def.type) || def.coerce) return true
  if ((def.checks ?? []).some(OVERWRITE)) return true
  const under = (n) => n && alters(n, strips, seen)
  switch (def.type) {
    case 'object':
      if (strips && !def.catchall) return true
      return Object.values(def.shape).some(under) || under(def.catchall)
    case 'array':
      return under(def.element)
    case 'tuple':
      return def.items.some(under) || under(def.rest)
    case 'record':
      return under(def.keyType) || under(def.valueType)
    case 'union':
      return def.options.some(under)
    case 'intersection':
      return under(def.left) || under(def.right)
    case 'optional':
    case 'nullable':
    case 'readonly':
    case 'nonoptional':
      return under(def.innerType)
    case 'lazy':
      return under(def.getter())
    default:
      return false
  }
}

const open = (def) => !def.catchall || ['unknown', 'any'].includes(def.catchall._zod.def.type)

/**
 * The data arms of one node, written for a slot that holds a value.
 * `exact` says the arms mean precisely what the node means; only then may Zod
 * be left out. Returns null when the node has no data form.
 */
function data(node, path, cx) {
  const def = node._zod.def
  const bare = !def.checks?.length
  switch (def.type) {
    case 'enum':
    case 'literal': {
      const values = allowed(node)
      if (!values) return null
      const text = JSON.stringify(values)
      return strings(values)
        ? { arms: [{ shape: 'scalar' }, { oneOf: values }], exact: true, as: `one_of ${text}` }
        : { arms: [{ in: values }], exact: true, as: `in ${text}` }
    }
    case 'string':
    case 'number':
    case 'boolean':
    case 'null': {
      // Going in, a coercion accepts what JS can convert ("5" for a number):
      // that is JS's rule, and Zod runs it. Coming out, it is the plain kind.
      if (def.coerce && cx.io === 'input') return null
      const { arms, unread } = readChecks(node, cx)
      const words = [{ is: def.type }, ...arms]
      return { arms: words, exact: !unread, as: words.map(wordName).join(', '), why: stillRuns(unread) }
    }
    case 'nullable':
      return {
        arms: [{ any: [{ all: lower(def.innerType, path, cx) }, { is: 'null' }] }],
        exact: bare,
        as: 'the inner rule, or null',
        why: 'the wrapper has its own check',
      }
    case 'object': {
      const rest = others(def.catchall, path, cx)
      const fields = new Map(Object.entries(def.shape).map(([key, child]) => [key, slot(child, at(path, key), cx)]))
      return {
        arms: [{ shape: 'record' }, { nested: schemaData(path, fields, rest) }],
        exact: bare,
        as: rest ? 'nested, and a rule for every other name' : 'nested',
        why: 'the object has its own check',
      }
    }
    case 'record': {
      // Only "any string" for the names. A rule on the names themselves has
      // no data form — and with enum keys Zod asks for every key, which is a
      // different rule again.
      const key = def.keyType._zod.def
      if (key.type === 'string' && !key.coerce && !key.check && !key.checks?.length) {
        const rest = lower(def.valueType, `${shown(path)} (every name)`, cx)
        return {
          arms: [{ shape: 'record' }, { nested: schemaData(path, new Map(), rest) }],
          exact: bare,
          as: 'a rule for every name',
          why: 'the record has its own check',
        }
      }
      // Names from an enum: a strict object in disguise. One field per name,
      // each there unless Zod says it may be left out, and no other names.
      const names = tags(def.keyType)
      if (!names) return null
      const fields = new Map(
        names.map((name) => {
          const arms = lower(def.valueType, at(path, name), cx)
          return [name, def.partial || mayBeMissing(def.valueType, cx) ? orAbsent(arms) : arms]
        }),
      )
      return {
        arms: [{ shape: 'record' }, { nested: schemaData(path, fields, ['absent']) }],
        exact: bare,
        as: `the names ${JSON.stringify(names)}, and no others`,
        why: 'the record has its own check',
      }
    }
    case 'tuple': {
      // Only places at the end may be left out, and only where Zod itself says
      // the item may be: optional, or filled in by a default. (`z.any()` takes
      // `undefined` and still has to be there.)
      let required = def.items.length
      while (required > 0 && mayBeMissing(def.items[required - 1], cx)) required--
      const places = def.items.map((child, i) => {
        const rule = together(lower(child, `${path}[${i}]`, cx))
        return { item: [i, i < required ? rule : { any: [rule, 'absent'] }] }
      })
      // After the listed places: nothing, or every further item by one rule.
      const after = def.rest
        ? { eachFrom: [def.items.length, together(lower(def.rest, `${path}[…]`, cx))] }
        : { length: { max: def.items.length } }
      return {
        arms: [{ shape: 'array' }, ...places, after],
        exact: bare,
        as: `${def.items.length} places${def.rest ? ', then each item' : ''}`,
        why: 'the tuple has its own check',
      }
    }
    case 'array': {
      const item = lower(def.element, `${path}[]`, cx)
      // A record is walked by `nested`, which names the member that is wrong.
      // Everything else an item must be goes through `each`: one item, one slot.
      const walked = item.filter((arm) => arm.nested)
      const rest = item.filter((arm) => !arm.nested)
      const { arms, unread } = readChecks(node, cx)
      return {
        arms: [{ shape: 'array' }, { each: rest.length === 1 ? rest[0] : { all: rest } }, ...walked, ...arms],
        exact: !unread,
        as: ['each item', ...arms.map(wordName)].join(', '),
        why: stillRuns(unread),
      }
    }
    case 'union':
      return def.discriminator ? variants(def, path, cx) : alternatives(def, path, cx)
    case 'intersection': {
      // Coming out, Zod merges what both sides let out: neither side alone may
      // say "no other names". Inside, nothing does — fewer rules, never a wrong one.
      cx.merging++
      try {
        return intersect(def, path, cx, bare)
      } finally {
        cx.merging--
      }
    }
    case 'lazy':
      // `z.lazy` is a name for a schema that is not written yet.
      return { arms: lower(def.getter(), path, cx), exact: bare, as: 'the schema it names', why: 'the wrapper has its own check' }
    case 'default':
    case 'prefault':
      // Present, it is the inner rule. Missing is the slot's business: going
      // in, it may be; coming out, it never is — the default fills it.
      return { arms: lower(def.innerType, path, cx), exact: bare, as: 'the inner rule; a default fills it in', why: 'the wrapper has its own check' }
    case 'catch':
      // Going in, a catch takes anything: what fails is replaced. Coming out,
      // it is the inner value or what the catch put there — a function's answer.
      return cx.io === 'input'
        ? { arms: [], exact: bare, as: 'anything: a catch takes every input', why: 'the wrapper has its own check' }
        : { arms: [], exact: false, as: 'the inner value, or what the catch put in its place', why: 'what a catch puts in place is a function\'s answer' }
    case 'transform':
      // Code. Going in, Zod is asked; coming out, it is whatever it returns.
      return cx.io === 'input' ? null : { arms: [], exact: false, as: 'whatever the function returns', why: 'the output of a function is not data' }
    case 'pipe': {
      const into = def.in._zod.def.type
      if (cx.io === 'output') {
        if (def.out._zod.def.type === 'transform') {
          return { arms: [], exact: false, as: 'whatever the function returns', why: 'the output of a function is not data' }
        }
        return { arms: lower(def.out, path, cx), exact: bare, as: 'what the second schema lets out', why: 'the pipe has its own check' }
      }
      // Going in. A preprocess runs code first: Zod is asked.
      if (into === 'transform') return null
      const first = lower(def.in, path, cx)
      // The second schema sees what the first lets out. When that is what went
      // in, its rules are rules on this value too.
      if (!alters(def.in)) {
        return { arms: [...first, ...lower(def.out, path, cx)], exact: bare, as: 'both schemas, on one value', why: 'the pipe has its own check' }
      }
      return {
        arms: first,
        exact: false,
        as: 'the first schema',
        why: def.out._zod.def.type === 'transform' ? 'a transform runs code: Zod still asks whether it accepts' : 'the second schema sees a changed value: Zod still asks',
      }
    }
    case 'optional':
    case 'readonly':
      // The slot holds a value here; absence is the slot's business.
      return { arms: lower(def.innerType, path, cx), exact: bare, as: 'the inner rule', why: 'the wrapper has its own check' }
    default:
      return null
  }
}

function intersect(def, path, cx, bare) {
  return {
    arms: [...lower(def.left, path, cx), ...lower(def.right, path, cx)],
    exact: bare,
    as: 'both sides',
    why: 'the intersection has its own check',
  }
}

/** Several rules for one slot, as one rule. */
const together = (arms) => (arms.length === 1 ? arms[0] : { all: arms })

/** The rule for the names an object does not list, or nothing when they are free. */
function others(catchall, path, cx) {
  // A plain object drops the names it does not list: none come out.
  if (!catchall) return cx.io === 'output' && !cx.merging ? ['absent'] : undefined
  const { type, checks } = catchall._zod.def
  if (!checks?.length && (type === 'unknown' || type === 'any')) return undefined
  if (!checks?.length && type === 'never') return ['absent']
  return lower(catchall, `${shown(path)} (every other name)`, cx)
}

/** A union with no tag: the value fits at least one option. */
function alternatives(def, path, cx) {
  const options = def.options.map((option, i) => together(lower(option, `${shown(path)} (option ${i + 1})`, cx)))
  // `z.xor` asks for exactly one option; a plain union for at least one.
  const exactlyOne = def.inclusive === false
  return {
    arms: [exactlyOne ? { one: options } : { any: options }],
    exact: !def.checks?.length,
    as: `${exactlyOne ? 'exactly one' : 'any'} of ${options.length} options`,
    why: 'the union has its own check',
  }
}

/** A data word, as the report names it. */
function wordName(word) {
  const [name, value] = Object.entries(word)[0]
  if (name === 'is') return `is ${value}`
  if (name === 'matches') return `matches /${value}/`
  return `${name} ${JSON.stringify(value)}`
}

/** Walk into a node, remembering it: a schema that names itself is met again on the way down. */
function inside(node, cx, walk) {
  cx.open.add(node)
  try {
    return walk()
  } finally {
    cx.open.delete(node)
  }
}

/** A discriminated union is `when` on the tag — the slice of the photo Tiny was built to pick. */
function variants(def, path, cx) {
  const tag = def.discriminator
  if (!tag) return null
  const options = def.options.map((o) => ({
    shape: o._zod.def.shape,
    tags: o._zod.def.type === 'object' ? tags(o._zod.def.shape?.[tag]) : null,
    // Nothing about this option but its fields: no check of its own, and no rule for other names.
    plain: !o._zod.def.checks?.length && open(o._zod.def),
  }))
  const all = options.flatMap((o) => o.tags ?? [])
  // Two options under one tag: which one Zod means is not a fact about the tag.
  if (options.some((o) => !o.tags) || new Set(all).size !== all.length) return null

  const fields = new Map([[tag, [{ shape: 'scalar' }, { oneOf: all }]]])
  for (const option of options) {
    const pred = { in: { field: tag, lits: option.tags } }
    for (const [key, child] of Object.entries(option.shape)) {
      if (key === tag) continue
      const arms = slot(child, at(path, `${key} (${tag}=${option.tags.join('|')})`), cx)
      fields.set(key, [...(fields.get(key) ?? []), ...arms.map((then) => ({ when: { pred, then } }))])
    }
  }
  // The tag picks one option, and that option is its fields: then `when` on
  // the tag says all of it. An option with a rule of its own (strict, a
  // refine), or a union that falls back to trying every option, says more.
  const exact = !def.checks?.length && !def.unionFallback && options.every((o) => o.plain)
  return {
    arms: [{ shape: 'record' }, { nested: schemaData(path, fields) }],
    exact,
    as: `when ${tag} is … (${all.join(', ')})`,
    why: 'Zod still checks each variant as a whole: one has a rule beyond its fields',
  }
}

const schemaData = (path, fields, rest) => ({
  name: shown(path),
  fields: [...fields].map(([name, invariants]) => ({ name, locator: { path: name }, invariants })),
  ...(rest ? { rest } : {}),
})

/** Why Zod rejected a value, in Zod's own words, with where inside it. */
function zodSays(error) {
  const issues = error.issues.map((issue) => {
    const where = issue.path.map(String).join('.')
    return where ? `at ${where}: ${issue.message}` : issue.message
  })
  return `Zod: ${issues.join('; ') || 'rejected'}`
}

/** The rule Tiny cannot read, handed back to the one who can. */
function zod(node, path, cx) {
  const name = `zod:${shown(path)}#${cx.names.length}`
  cx.names.push(name)
  cx.impls[name] = (value) => {
    const r = node.safeParse(value)
    return r.success || { fail: zodSays(r.error) }
  }
  return { refine: name }
}

const REASON = {
  pipe: 'a preprocess runs code before the schema; Zod is asked whether the input is accepted',
  transform: 'a function is not data',
  custom: 'a function is not data',
  deep: 'it is nested deeper than Tiny follows a schema into itself',
}

function reasonFor(def) {
  if (def.coerce) return 'a coercion changes the value; Zod is asked whether the input is accepted'
  if (['enum', 'literal'].includes(def.type)) return 'one of its values is not a string, a number, a boolean or null'
  if (def.type === 'union') {
    return 'its tags are not plain strings, or two options share one, so there is no `when` to pick by'
  }
  if (def.type === 'record') return 'the names have a rule that is not "any string" or a list of strings'
  return `Tiny has no data form for z.${def.type} yet`
}

/** One node → the invariants of a slot that holds a value. */
function lower(node, path, cx) {
  const type = node._zod.def.type
  const entry = { path: shown(path), zod: type }
  cx.report.push(entry)
  // Met again while still inside it — a tree whose kids are trees — or met
  // before and given a name then. Either way it is that rule, by its name.
  if (cx.open.has(node) || cx.rules.has(node)) {
    if (!cx.rules.has(node)) cx.rules.set(node, `${type}#${cx.rules.size}`)
    Object.assign(entry, { landed: 'data', as: `the rule \`${cx.rules.get(node)}\`, by name` })
    return [{ use: cx.rules.get(node) }]
  }
  // A getter that makes a new schema every time has no node to meet again.
  const tooDeep = cx.open.size >= DEPTH
  const d = tooDeep ? null : inside(node, cx, () => data(node, path, cx))
  const arms = written(node, path, cx, entry, d, tooDeep)
  // Something inside used this node by name: then the name needs its body.
  if (!cx.rules.has(node)) return arms
  cx.defs[cx.rules.get(node)] = arms
  return [{ use: cx.rules.get(node) }]
}

/** How deep a schema is followed into itself before the rest is left to Zod. */
const DEPTH = 32

function written(node, path, cx, entry, d, tooDeep) {
  if (d?.exact) {
    Object.assign(entry, { landed: 'data', as: d.as })
    return d.arms
  }
  // Zod checks what goes in. On the way out it can stand in only where nothing
  // is changed on the way through (dropping unlisted names aside: an output
  // has none to drop).
  if (cx.io === 'output' && alters(node, false)) {
    const why = d?.why ?? (tooDeep ? REASON.deep : reasonFor(node._zod.def))
    Object.assign(entry, { landed: 'part not checked', as: d?.as, why: `${why}; on the way out Zod cannot be asked` })
    return d?.arms ?? []
  }
  const asked = zod(node, path, cx)
  if (d) {
    Object.assign(entry, { landed: 'data + zod', as: d.as, why: d.why })
    return [...d.arms, asked]
  }
  const def = node._zod.def
  const why = tooDeep ? REASON.deep : def.coerce ? reasonFor(def) : (REASON[def.type] ?? reasonFor(def))
  Object.assign(entry, { landed: 'zod', why })
  return [asked]
}

const orAbsent = (arms) => arms.map((arm) => ({ any: [arm, 'absent'] }))

/**
 * Zod's own word on whether a key, or a place at the end of a tuple, may be
 * missing. Going in: optional or defaulted — and Zod must take that `undefined`
 * (a `prefault` whose value fails does not). Coming out: only optional; a
 * default always fills it.
 */
function mayBeMissing(node, cx) {
  if (cx.io === 'output') return node._zod.optout === 'optional'
  const optin = node._zod.optin
  if (optin === 'optional') return true
  if (optin !== 'defaulted') return false
  // A missing key takes the default, and the default must pass.
  try {
    return node.safeParse(undefined).success
  } catch {
    return true // an async rule cannot be run here; Zod's own word stands
  }
}

/**
 * A key of an object. It may be missing exactly where Zod marks the child
 * optional or defaulted — which is not the same as taking `undefined`:
 * `z.any()` takes `undefined`, and its key still has to be there.
 */
function slot(node, path, cx) {
  const arms = lower(node, path, cx)
  return mayBeMissing(node, cx) ? orAbsent(arms) : arms
}

/** The value itself, which has no key to be missing: no value at all is `undefined`. */
function root(node, cx) {
  const arms = lower(node, '', cx)
  let nothingIsLegal
  try {
    nothingIsLegal =
      cx.io === 'output'
        ? node._zod.optout === 'optional' || (!alters(node, false) && node.safeParse(undefined).success)
        : node.safeParse(undefined).success
  } catch (e) {
    throw new Error(`cannot translate \`${shown('')}\`: Zod could not parse it synchronously (${e.message})`)
  }
  return nothingIsLegal ? orAbsent(arms) : arms
}

// ---- JS value → photo

// What `JSON.parse` makes. An object with no prototype looks the same and is
// not: handed back to Zod it would have one, and a coercion can tell.
const plain = (v) => Object.getPrototypeOf(v) === Object.prototype
const seat = (key) => key !== '' && !key.includes('.')

/**
 * Tiny holds JSON values. A part that is not one — `undefined`, a Date, NaN, a
 * class instance — is a hole: it is listed as Unknown, never guessed at.
 * A hole Tiny has no path for takes its whole parent with it.
 */
function snap(v, path) {
  if (v === null || typeof v === 'boolean') return { value: v, holes: [] }
  // Half of a surrogate pair is a JS string, and is not text JSON can carry.
  if (typeof v === 'string') return /\p{Surrogate}/u.test(v) ? { hole: 'a string with half a surrogate pair is not JSON text' } : { value: v, holes: [] }
  if (typeof v === 'number') return Number.isFinite(v) ? { value: v, holes: [] } : { hole: `${v} is not a JSON number` }
  if (Array.isArray(v)) {
    const out = []
    for (let i = 0; i < v.length; i++) {
      const item = i in v ? snap(v[i], '') : { hole: 'an empty array slot' }
      if (item.hole || item.holes.length) return { hole: `item ${i} of the list: ${item.hole ?? item.holes[0].why}` }
      out.push(item.value)
    }
    return { value: out, holes: [] }
  }
  if (typeof v !== 'object') return { hole: `${typeof v} is not a JSON value` }
  if (!plain(v)) return { hole: `${v.constructor ? `a ${v.constructor.name}` : 'an object with no prototype'} is not a plain JSON object` }
  // Names the photo cannot carry: a symbol has no path, and `__proto__` set as
  // a key would not be a key on the way back.
  if (Object.getOwnPropertySymbols(v).length) return { hole: 'an object with a symbol key is not a plain JSON object' }
  if (Object.hasOwn(v, '__proto__')) return { hole: 'a key named __proto__ cannot be carried' }
  const value = {}
  const holes = []
  for (const key of Object.keys(v)) {
    const member = snap(v[key], at(path, key))
    if (!member.hole) {
      value[key] = member.value
      holes.push(...member.holes)
    } else if (seat(key)) {
      holes.push({ path: at(path, key), why: member.hole })
    } else {
      return { hole: `key ${JSON.stringify(key)}: ${member.hole}` }
    }
  }
  return { value, holes }
}

function photo(v) {
  if (v === undefined) return { json: JSON.stringify({ value: {} }), unseen: [] }
  const top = snap(v, ROOT)
  const holes = top.hole ? [{ path: ROOT, why: top.hole }] : top.holes
  const value = top.hole ? {} : { [ROOT]: top.value }
  return {
    json: JSON.stringify({ value, unknown: holes.map((h) => h.path) }),
    unseen: holes.map((h) => ({ path: below(h.path), why: h.why })),
  }
}

// ---- Observe, run by Zod: from what goes in, what comes out

const under = (u, path) => !path || u === path || u.startsWith(`${path}.`)

/** A value Zod can be handed whole: no part unseen, unread, or absent. */
function whole(v, path, unknown) {
  if ([...unknown].some((u) => under(u, path))) return false
  if (v === undefined || v === null) return false
  if (Array.isArray(v)) return v.every((item) => whole(item, '\u0000', unknown))
  // An observed record may have names that were not seen; it is never whole.
  return typeof v !== 'object'
}

/** A JSON value Zod handed back, as an observation: holes and `null` are not labels it has. */
function observed(v, path, out) {
  const { value, hole, holes } = snap(v, path)
  if (hole || holes.length || containsNull(value)) {
    out.push(path)
    return undefined
  }
  return value
}

const containsNull = (v) => v === null || (typeof v === 'object' && Object.values(v).some(containsNull))

function outputOf(node, v, path, unknown, out, depth) {
  const def = node._zod.def
  if (depth > DEPTH) return undefined
  const isUnread = unknown.has(path)
  // Nothing changes on the way through: what was seen is what comes out.
  if (!alters(node)) {
    for (const u of unknown) if (under(u, path)) out.push(u)
    return isUnread ? undefined : v
  }
  if (def.type === 'default' || def.type === 'prefault') {
    // Not there going in: the default is what comes out.
    if (v === null && !isUnread) {
      const r = node.safeParse(undefined)
      return r.success ? observed(r.data, path, out) : undefined
    }
    // There, or not seen: something comes out, at least the default.
    if (v === undefined || isUnread) {
      out.push(path)
      return undefined
    }
    return outputOf(def.innerType, v, path, unknown, out, depth + 1)
  }
  if (isUnread || v === undefined) return undefined
  if (v === null) return null
  // Fully known: Zod runs on it, and what it hands back is the output.
  if (whole(v, path, unknown)) {
    let r
    try {
      r = node.safeParse(v)
    } catch {
      return undefined // an async transform cannot run here
    }
    return r.success ? observed(r.data, path, out) : undefined
  }
  // Seen in part: a record, or a wrapper, is followed into.
  switch (def.type) {
    case 'object': {
      if (typeof v !== 'object' || Array.isArray(v)) return undefined
      const result = {}
      for (const [key, member] of Object.entries(v)) {
        const child = def.shape[key] ?? def.catchall
        // A plain object drops what it does not list.
        const o = child ? outputOf(child, member, at(path, key), unknown, out, depth + 1) : undefined
        if (o !== undefined) result[key] = o
      }
      // A name not seen going in may still come out: a default fills it.
      for (const key of Object.keys(def.shape)) {
        if (!(key in v)) outputOf(def.shape[key], undefined, at(path, key), unknown, out, depth + 1)
      }
      return result
    }
    case 'optional':
    case 'nullable':
    case 'readonly':
      return outputOf(def.innerType, v, path, unknown, out, depth + 1)
    case 'lazy':
      return outputOf(def.getter(), v, path, unknown, out, depth + 1)
    default:
      return undefined
  }
}

// ---- the frontend

/**
 * @param zodSchema any Zod schema
 * @returns `schema` (SchemaData — the Tiny schema, as data), `report` (where
 *   each Zod rule landed) and `check(value)`.
 */
export function fromZod(zodSchema, { name = 'Zod', io = 'input' } = {}) {
  if (io !== 'input' && io !== 'output') throw new Error(`io is 'input' or 'output', not ${JSON.stringify(io)}`)
  const cx = { io, merging: 0, names: [], impls: {}, report: [], open: new Set(), rules: new Map(), defs: {} }
  const invariants = root(zodSchema, cx)
  const schema = { name, fields: [{ name: ROOT, locator: { path: ROOT }, invariants }], ...(cx.rules.size ? { defs: cx.defs } : {}) }
  const conformance = new Conformance(JSON.stringify(schema), [], cx.names)
  const score = (json) => {
    const { ok, findings } = conformance.eval(json, cx.impls)
    return { ok, findings: findings.map(({ kind, field, message }) => ({ kind, path: below(field), message })) }
  }

  return {
    io,
    schema,
    report: cx.report,
    /**
     * Observe, run by Zod. What comes out of Zod, from what was *seen* going in:
     * each part Zod would change and that is fully known is run through Zod —
     * a transform, a coercion, a default — and what is not known stays not
     * known. The result is an observation, for `checkObserved` on the output
     * side. A part Zod changes and rejects has no output: it is left
     * unobserved, and the input side is where it fails. A part Zod does not
     * change passes through as it was seen; whether it is legal is for the
     * checks to say, not for this step.
     */
    observeOutput(seen, unknown = []) {
      const out = []
      const value = outputOf(zodSchema, seen, '', new Set(unknown), out, 0)
      return { seen: value, unknown: out }
    },
    /** Pass is no findings. `fail` is Known-illegal. `undecidable` is never a verdict. */
    check(value) {
      const { json, unseen } = photo(value)
      return { ...score(json), unseen }
    },
    /**
     * Score what was *seen* of a value — the photo a static walk gives. A key
     * that is missing was not looked at; `null` says it is known to be absent;
     * `unknown` lists paths that are there but could not be read.
     * Zod cannot be asked about part of a value, so only the data arms decide.
     */
    checkObserved(seen, unknown = []) {
      return score(JSON.stringify({ values: { [ROOT]: seen }, unknown: unknown.map((path) => at(ROOT, path)) }))
    },
  }
}
