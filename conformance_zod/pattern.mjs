// A JS pattern → a Rust pattern that matches the same strings. Or null.
//
// The two languages read most patterns alike, and differ in ways that do not
// announce themselves:
//
//   \d \w \s   ASCII (plus a fixed list of spaces) in JS; Unicode in Rust.
//   /i         ASCII letters only, without `u`; Unicode case folding in Rust.
//   a string   UTF-16 code units in JS without `u`; code points in Rust. So
//              `.` and `[^a]` match *half* of "😀" in JS, and all of it in Rust.
//   .test()    finds a match anywhere; Tiny's `matches` is the whole string.
//
// So every piece is rewritten into something that says one thing in Rust, and
// any piece with no such rewrite makes the whole pattern not translatable. A
// pattern that is not translated is asked of Zod. It is never approximated.

const NO = Symbol('not the same in Rust')
const no = () => {
  throw NO
}

const DIGIT = [[0x30, 0x39]]
const WORD = [[0x30, 0x39], [0x41, 0x5a], [0x5f, 0x5f], [0x61, 0x7a]]
// What JS calls white space: WhiteSpace and LineTerminator of the spec.
const SPACE = [[0x9, 0xd], [0x20, 0x20], [0xa0, 0xa0], [0x1680, 0x1680], [0x2000, 0x200a], [0x2028, 0x2029], [0x202f, 0x202f], [0x205f, 0x205f], [0x3000, 0x3000], [0xfeff, 0xfeff]]
const SETS = { d: DIGIT, w: WORD, s: SPACE }
// `.` without the `s` flag: anything but a line end.
const LINE_ENDS = [[0xa, 0xa], [0xd, 0xd], [0x2028, 0x2029]]
const CONTROL = { t: 0x9, n: 0xa, v: 0xb, f: 0xc, r: 0xd }
// One term repeated this many times, all told, is as large as a pattern gets
// before the Rust compiler would refuse it.
const TOO_BIG = 20_000

const plain = (cp) => (cp >= 0x30 && cp <= 0x39) || (cp >= 0x41 && cp <= 0x5a) || (cp >= 0x61 && cp <= 0x7a) || cp === 0x5f
const letter = (cp) => (cp >= 0x41 && cp <= 0x5a) || (cp >= 0x61 && cp <= 0x7a)
/** One code point, written so that Rust can read it only one way. */
const lit = (cp) => (plain(cp) ? String.fromCodePoint(cp) : `\\x{${cp.toString(16)}}`)
const punctuation = (cp) => cp < 0x80 && cp > 0x20 && !plain(cp)
const surrogate = (lo, hi = lo) => lo <= 0xdfff && hi >= 0xd800

function klass(ranges, negated) {
  return `[${negated ? '^' : ''}${ranges.map(([lo, hi]) => (lo === hi ? lit(lo) : `${lit(lo)}-${lit(hi)}`)).join('')}]`
}

/** The other case of every ASCII letter in these ranges. */
function bothCases(ranges) {
  const out = [...ranges]
  for (const [lo, hi] of ranges) {
    if (hi > 0x7f) no() // case folding past ASCII is not the same table in both
    for (const [a, z, shift] of [[0x41, 0x5a, 32], [0x61, 0x7a, -32]]) {
      const from = Math.max(lo, a)
      const to = Math.min(hi, z)
      if (from <= to) out.push([from + shift, to + shift])
    }
  }
  return out
}

class Reader {
  constructor(source, flags) {
    this.cps = [...source].map((c) => c.codePointAt(0))
    this.at = 0
    this.unicode = flags === 'u'
    this.anyCase = flags === 'i'
  }

  peek(offset = 0) {
    const cp = this.cps[this.at + offset]
    return cp === undefined ? undefined : String.fromCodePoint(cp)
  }

  eat(ch) {
    if (this.peek() !== ch) return false
    this.at++
    return true
  }

  /** `a|b|c` */
  alternatives() {
    const options = [this.sequence()]
    while (this.eat('|')) options.push(this.sequence())
    return options
  }

  /** The terms of one alternative, each with what it is. */
  sequence() {
    const terms = []
    while (this.at < this.cps.length && this.peek() !== '|' && this.peek() !== ')') {
      const term = this.term()
      const repeated = this.repeat(term)
      terms.push(repeated)
    }
    return terms
  }

  term() {
    const cp = this.cps[this.at++]
    const ch = String.fromCodePoint(cp)
    switch (ch) {
      case '(':
        return this.group()
      case '[':
        return { text: this.klass(), cost: 1 }
      case '.':
        // Without `u` it is one code *unit*, which no Rust pattern can say.
        if (!this.unicode) no()
        return { text: klass(LINE_ENDS, true), cost: 1 }
      case '^':
        return { text: '\\A', cost: 0, edge: 'start' }
      case '$':
        return { text: '\\z', cost: 0, edge: 'end' }
      case '\\':
        return { text: this.escape(), cost: 1 }
      case '*':
      case '+':
      case '?':
      case '{':
      case '}':
      case ']':
        return no()
      default:
        return { text: this.literal(cp), cost: 1 }
    }
  }

  literal(cp) {
    if (surrogate(cp) || (cp > 0xffff && !this.unicode)) no()
    if (this.anyCase && cp > 0x7f) no()
    return this.anyCase && letter(cp) ? klass(bothCases([[cp, cp]]), false) : lit(cp)
  }

  group() {
    if (this.eat('?')) {
      if (this.eat(':')) {
        // plain grouping
      } else if (this.peek() === '<' && this.peek(1) !== '=' && this.peek(1) !== '!') {
        // A named group. With no back-reference to it, the name does nothing.
        while (this.at < this.cps.length && !this.eat('>')) this.at++
      } else {
        no() // look-ahead and look-behind: Rust has neither
      }
    }
    const options = this.alternatives()
    if (!this.eat(')')) no()
    // An edge inside a group is still the edge of the string.
    return { text: `(?:${options.map(text).join('|')})`, cost: cost(options) }
  }

  repeat(term) {
    const ch = this.peek()
    let low
    let high
    if (ch === '*' || ch === '+' || ch === '?') {
      this.at++
      ;[low, high] = { '*': [0, Infinity], '+': [1, Infinity], '?': [0, 1] }[ch]
    } else if (ch === '{') {
      const rest = String.fromCodePoint(...this.cps.slice(this.at))
      const counted = /^\{(\d{1,4})(?:(,)(\d{1,4})?)?\}/.exec(rest)
      if (!counted) no()
      this.at += counted[0].length
      low = Number(counted[1])
      high = counted[2] ? (counted[3] === undefined ? Infinity : Number(counted[3])) : low
      if (high < low) no()
    } else {
      return term
    }
    if (term.edge) no()
    // `a+?` takes as little as it can. Whether the whole string matches is the same.
    this.eat('?')
    if ('*+?{'.includes(this.peek() ?? ' ')) no()
    const count = Number.isFinite(high) ? high : Math.max(low, 1)
    const suffix = ch === '{' ? `{${low}${high === low ? '' : `,${Number.isFinite(high) ? high : ''}`}}` : ch
    return { text: term.text + suffix, cost: term.cost * Math.max(count, 1) }
  }

  /** `\…` outside a class. */
  escape() {
    const cp = this.cps[this.at++]
    if (cp === undefined) no()
    const ch = String.fromCodePoint(cp)
    if (SETS[ch]) return klass(SETS[ch], false)
    // "not a digit" also takes half of "😀" without `u`.
    if (SETS[ch.toLowerCase()]) return this.unicode ? klass(SETS[ch.toLowerCase()], true) : no()
    return this.literal(this.escaped(cp, ch))
  }

  /** The one code point an escape stands for, in or out of a class. */
  escaped(cp, ch) {
    if (CONTROL[ch] !== undefined) return CONTROL[ch]
    if (ch === '0') return /\d/.test(this.peek() ?? '') ? no() : 0
    if (ch === 'x') return this.hex(2)
    if (ch === 'u') {
      if (!this.eat('{')) return this.hex(4)
      if (!this.unicode) no()
      let digits = ''
      while (this.at < this.cps.length && !this.eat('}')) digits += String.fromCodePoint(this.cps[this.at++])
      return /^[0-9a-fA-F]{1,6}$/.test(digits) ? parseInt(digits, 16) : no()
    }
    // `\.` `\-` `\/` `\@`: a mark that stands for itself. A letter or digit
    // after `\` is a class, a back-reference or a word edge — none of them this.
    return punctuation(cp) ? cp : no()
  }

  hex(n) {
    const digits = String.fromCodePoint(...this.cps.slice(this.at, this.at + n))
    if (!new RegExp(`^[0-9a-fA-F]{${n}}$`).test(digits)) no()
    this.at += n
    return parseInt(digits, 16)
  }

  /** `[…]`, as ranges of code points. */
  klass() {
    const negated = this.eat('^')
    // "anything but a" takes half of "😀" without `u`.
    if (negated && !this.unicode) no()
    let ranges = []
    while (!this.eat(']')) {
      if (this.at >= this.cps.length) no()
      const low = this.member()
      if (Array.isArray(low)) {
        ranges.push(...low)
        continue
      }
      if (this.peek() === '-' && this.peek(1) !== ']' && this.peek(1) !== undefined) {
        this.at++
        const high = this.member()
        if (Array.isArray(high) || high < low) no()
        ranges.push([low, high])
      } else {
        ranges.push([low, low])
      }
    }
    if (ranges.length === 0) no()
    for (const [lo, hi] of ranges) {
      if (surrogate(lo, hi) || (hi > 0xffff && !this.unicode)) no()
    }
    if (this.anyCase) ranges = bothCases(ranges)
    return klass(ranges, negated)
  }

  /** One member of a class: a code point, or a set like `\d`. */
  member() {
    const cp = this.cps[this.at++]
    const ch = String.fromCodePoint(cp)
    if (ch !== '\\') return cp
    const next = this.cps[this.at++]
    if (next === undefined) no()
    const name = String.fromCodePoint(next)
    if (SETS[name]) return SETS[name]
    if (name === 'b') return 0x8
    if (/[DWS]/.test(name)) no()
    return this.escaped(next, name)
  }
}

const text = (terms) => terms.map((t) => t.text).join('')
const cost = (options) => options.reduce((sum, terms) => sum + terms.reduce((n, t) => n + t.cost, 0), 0)

/**
 * @param {RegExp} regex
 * @returns {string | null} a pattern for Tiny's `matches` (which is the whole
 *   string), or null when no Rust pattern is known to mean the same.
 */
export function tinyPattern(regex) {
  if (!['', 'i', 'u'].includes(regex.flags)) return null
  try {
    const reader = new Reader(regex.source, regex.flags)
    const options = reader.alternatives()
    if (reader.at < reader.cps.length || cost(options) > TOO_BIG) return null
    // `^…$` with nothing else at the top is the whole string: just the inside.
    const [only] = options
    const anchored = options.length === 1 && only.length >= 2 && only[0].edge === 'start' && only.at(-1).edge === 'end'
    if (anchored) return text(only.slice(1, -1))
    // Otherwise `.test()` looks for it anywhere in the string.
    return `(?s:.*)(?:${options.map(text).join('|')})(?s:.*)`
  } catch (e) {
    if (e === NO) return null
    throw e
  }
}

/** A string, written as a pattern that matches exactly it. */
export function quoted(string) {
  return /\p{Surrogate}/u.test(string) ? null : [...string].map((c) => lit(c.codePointAt(0))).join('')
}
