// SPDX-License-Identifier: Apache-2.0
// `Intl`: numbers, dates, lists and names as each language writes them. It is read the first
// time a page asks for any of it. `words` gives what the Unicode locale data says of a
// language, `zones` the clocks of the world, and `order` tells which of two texts is first.
(function (words, zones, now, ahead, order) {
'use strict';
const keep = new WeakMap(), all = JSON.parse(words('*')), made = new Map();
const LOCAL = 'Europe/Oslo', USUAL = 'nb-NO';
const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
const own = (o, k) => has(o, k) ? o[k] : undefined;
const bad = (v, name) => { throw new RangeError(`Value ${v} out of range for Intl options property ${name}`); };

// ----- what languages are called -----
const OLDER = { iw: 'he', in: 'id', ji: 'yi', mo: 'ro', tl: 'fil', sh: 'sr-Latn', jw: 'jv' };
const TAG = /^([a-z]{2,3}|[a-z]{5,8})(-[a-z]{4})?(-([a-z]{2}|\d{3}))?((-([a-z\d]{5,8}|\d[a-z\d]{3}))*)((-[a-wyz\d](-[a-z\d]{2,8})+)*)(-x(-[a-z\d]{1,8})+)?$/i;
function tidy(tag) {
  tag = String(tag);
  const parts_ = tag.toLowerCase().replace(/-x-.*$/, '').split('-'), from = parts_.findIndex((x, n) => n && x.length === 1), head = parts_.slice(1, from < 0 ? undefined : from).filter(x => x.length > 4 || /^\d...$/.test(x)), single = parts_.filter((x, n) => n && x.length === 1);
  if (!TAG.test(tag) || new Set(head).size < head.length || new Set(single).size < single.length) throw new RangeError('Incorrect locale information provided');
  const [, main, rest = ''] = /^(.*?)((?:-[a-z\d]-.*)?)$/is.exec(tag);
  let parts = main.toLowerCase().split('-');
  if (has(OLDER, parts[0])) parts = [...OLDER[parts[0]].toLowerCase().split('-'), ...parts.slice(1)];
  parts = parts.map((p, n) => !n ? p : p.length === 4 && /^[a-z]/.test(p) ? p[0].toUpperCase() + p.slice(1) : p.length === 2 ? p.toUpperCase() : p);
  let more = rest.toLowerCase();
  const u = /-u((?:-[a-z\d]{2,8})+)/.exec(more);
  if (u) {
    const keys = {}, notes = []; let at = null;
    for (const p of u[1].slice(1).split('-')) { if (p.length === 2) { at = has(keys, p) ? null : p; if (at) keys[p] = []; } else if (at) { if (p !== 'true') keys[at].push(p); } else if (!Object.keys(keys).length) notes.push(p); }
    more = more.replace(u[0], '-u' + notes.sort().map(n => '-' + n).join('') + Object.keys(keys).sort().map(k => '-' + [k, ...keys[k]].join('-')).join(''));
  }
  return parts.join('-') + more;
}
function listOf(v) {
  if (v === undefined) return [];
  if (v === null) throw new TypeError('Cannot convert undefined or null to object');
  if (typeof v === 'string' || keep.get(v)?.tag) v = [v];
  const out = [], of = Object(v), long = Math.max(0, Math.trunc(Number(of.length)) || 0);
  for (let n = 0; n < long; n++) {
    if (!(n in of)) continue;
    const one = of[n];
    if (typeof one !== 'string' && (typeof one !== 'object' || one === null)) throw new TypeError('Incorrect locale information provided');
    const tag = tidy(keep.get(one)?.tag ?? one); if (!out.includes(tag)) out.push(tag);
  }
  return out;
}
const bare = tag => tag.replace(/-[a-z\d]-.*$/i, '');
const kept = new Set(all.all);
const inEnglish = new Set(['US', 'PH', 'PR', 'GU', 'AS', 'MH', 'UM', 'VI', 'MP']);
/** Which of the languages that are here a tag comes to, if any. */
function near(tag) {
  const [lang, ...rest] = bare(tag).split('-'); const script = rest.find(r => r.length === 4), land = rest.find(r => r.length < 4);
  const main = lang === 'nb' ? 'no' : lang;
  if (main === 'zh') return script === 'Hant' || (!script && /^(TW|HK|MO)$/.test(land)) ? land === 'HK' || land === 'MO' ? 'zh-HK' : 'zh-TW' : 'zh';
  if (main === 'sr') return script === 'Latn' || (!script && land === 'ME') ? 'sr-Latn' : 'sr';
  if (!kept.has(main)) return null;
  if (land && kept.has(main + '-' + land)) return main + '-' + land;
  if (main === 'en') return land && !inEnglish.has(land) ? 'en-GB' : 'en';
  if (main === 'es') return land && !/^(ES|GQ|PH|EA|IC|419)$/.test(land) || land === '419' ? 'es-419' : 'es';
  if (main === 'pt') return land && land !== 'BR' ? 'pt-PT' : 'pt';
  if (main === 'ar' && /^(SY|IQ|JO|LB|KW|BH|OM|QA|YE|SD|PS)$/.test(land)) return 'ar-EG';
  return main;
}
function over(a, b) {
  const o = { ...a };
  for (const k in b) o[k] = b[k] && typeof b[k] === 'object' && !Array.isArray(b[k]) && a[k] && typeof a[k] === 'object' && !Array.isArray(a[k]) ? over(a[k], b[k]) : b[k];
  return o;
}
/** What is known of a language; `more` is `/n` for what things are called in it. */
function known(name, more = '') {
  let it = made.get(name + more);
  if (!it) { it = JSON.parse(words(name + more) ?? '{}'); const up = own(all.up, name); if (up) it = over(known(up, more), it); made.set(name + more, it); }
  return it;
}
/** The language to be used for what is asked for, and what its tag says more: `-u-hc-h12`. */
function pick(asked) {
  for (const tag of listOf(asked)) {
    const name = near(tag); if (!name) continue;
    const u = /-u((?:-[a-z\d]{2,8})+)/.exec(tag), more = {}; let at = null;
    for (const p of u ? u[1].slice(1).split('-') : []) if (p.length === 2) more[at = p] = ''; else if (at) more[at] += (more[at] && '-') + p;
    return { tag: bare(tag), name, more };
  }
  return { tag: USUAL, name: near(USUAL), more: {} };
}
const where = (p, keys) => { const u = Object.keys(keys).filter(k => keys[k]).sort().map(k => `-${k}-${keys[k]}`).join(''); return p.tag + (u && '-u' + u); };

// ----- what is asked for -----
function choice(of, name, among, or) {
  let v = of[name]; if (v === undefined) return or;
  v = `${v}`; if (among && !among.includes(v)) bad(v, name); return v;
}
function number(of, name, least, most, or) {
  let v = of[name]; if (v === undefined) return or;
  v = Number(v); if (!(v >= least && v <= most)) throw new RangeError(`${name} value is out of range.`); return Math.floor(v);
}
const truth = (of, name, or) => of[name] === undefined ? or : Boolean(of[name]);
const open = o => { if (o === undefined) return Object.create(null); if (o === null || typeof o !== 'object' && typeof o !== 'function') throw new TypeError('Incorrect options information provided'); return o; };
const loose = o => { if (o === undefined) return Object.create(null); if (o === null) throw new TypeError('Cannot convert undefined or null to object'); return Object(o); };
const clean = o => { for (const k in o) if (o[k] === undefined) delete o[k]; return o; };
const digitsOf = (nu, it) => nu === 'latn' ? null : it.n.nu === nu ? [...it.n.dig] : has(all.nus, nu) ? [...all.nus[nu]] : null;
function numbering(p, o) {
  const it = known(p.name), said = choice(o, 'numberingSystem');
  if (said !== undefined && !/^[a-z\d]{3,8}(-[a-z\d]{3,8})*$/i.test(said)) throw new RangeError(`Invalid numberingSystem : ${said}`);
  const fine = n => n && (n === 'latn' || has(all.nus, n) || it.n.nu === n);
  return fine(said) ? said : fine(p.more.nu) ? p.more.nu : it.n.nu ?? 'latn';
}
const inDigits = (text, digits) => digits ? text.replace(/\d/g, d => digits[d]) : text;

// ----- numbers, digit by digit -----
/** `d` are the digits without noughts before or after, and the point stands after `e` of them. */
function digitsIn(text) {
  const m = /^([-+]?)(\d*)\.?(\d*)(?:e([-+]?\d+))?$/i.exec(text); let d = m[2] + m[3], e = m[2].length + Number(m[4] ?? 0);
  const lead = /^0*/.exec(d)[0].length; d = d.slice(lead).replace(/0+$/, ''); e = d ? e - lead : 1;
  return { neg: m[1] === '-', d, e };
}
function numberIn(v) {
  if (typeof v === 'object' && v !== null || typeof v === 'function') v = typeof v.valueOf?.() !== 'object' ? v.valueOf() : String(v);
  if (typeof v === 'bigint') return digitsIn(String(v));
  if (typeof v === 'string') {
    const t = v.trim(); if (t === '') return digitsIn('0');
    if (/^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(t)) return digitsIn(t);
    v = Number(t);
  }
  v = Number(v);
  if (v !== v) return { neg: false, nan: true }; if (v === Infinity || v === -Infinity) return { neg: v < 0, inf: true };
  const out = digitsIn(String(v)); if (Object.is(v, -0)) out.neg = true; return out;
}
/** Keeps the first `n` digits. */
function cutTo(x, n, mode) {
  if (n >= x.d.length) return x;
  const gone = n < 0 ? '0' : x.d[n], rest = n < 0 || x.d.length > n + 1; let d = n > 0 ? x.d.slice(0, n) : '';
  const half = gone < '5' ? -1 : gone > '5' || rest ? 1 : 0, odd = d && Number(d.at(-1)) % 2;
  const up = { ceil: !x.neg, floor: x.neg, expand: true, trunc: false, halfCeil: half > 0 || !half && !x.neg, halfFloor: half > 0 || !half && x.neg, halfExpand: half >= 0, halfTrunc: half > 0, halfEven: half > 0 || !half && odd }[mode];
  let e = x.e;
  if (up) { let at = d.length - 1; while (at >= 0 && d[at] === '9') at--; if (at < 0) { d = '1'; e = n <= 0 ? e - n + 1 : e + 1; } else d = d.slice(0, at) + (Number(d[at]) + 1); }
  d = d.replace(/0+$/, ''); return { neg: x.neg, d, e: d ? e : 1 };
}
/** To whole steps of `step` in the last of `most` places after the point. */
function inSteps(x, most, step, mode) {
  const fine = Math.max(0, x.d.length - x.e - most), whole = BigInt(x.d.padEnd(x.e + most + fine, '0') || '0'), s = BigInt(step) * 10n ** BigInt(fine), left = whole % s;
  if (!left) return x;
  const far = left * 2n > s ? 1 : left * 2n === s ? 0 : -1, lower = whole - left;
  const up = { ceil: !x.neg, floor: x.neg, expand: true, trunc: false, halfCeil: far > 0 || !far && !x.neg, halfFloor: far > 0 || !far && x.neg, halfExpand: far >= 0, halfTrunc: far > 0, halfEven: far > 0 || !far && (lower / s) % 2n === 1n }[mode];
  return { ...digitsIn(`${up ? lower + s : lower}e-${most + fine}`), neg: x.neg };
}
/** How a number comes out by what is said of its digits: whole part and the part after the point. */
function rounded(x, r) {
  const byPlace = () => r.step > 1 ? inSteps(x, r.most, r.step, r.mode) : cutTo(x, x.e + r.most, r.mode), bySig = () => cutTo(x, x.d ? r.sigMost : 1, r.mode);
  let y, least;
  const sigLeast = z => Math.max(0, r.sigLeast - (z.d ? z.e : 1));
  if (r.kind === 'sig') { y = bySig(); least = sigLeast(y); }
  else if (r.kind === 'place') { y = byPlace(); least = r.least; }
  else {
    const finer = x.e + r.most >= r.sigMost === (r.kind === 'more');
    if (finer) { y = byPlace(); least = r.least; } else { y = bySig(); least = r.compact ? 0 : sigLeast(y); }
  }
  let whole = y.e > 0 ? y.d.slice(0, y.e).padEnd(y.e, '0') || '0' : '0', part = y.d ? y.e > 0 ? y.d.slice(y.e) : '0'.repeat(-y.e) + y.d : '';
  if (!y.d) whole = '0'; if (part.length < least) part = part.padEnd(least, '0');
  if (r.strip && /^0*$/.test(part)) part = '';
  return { y, whole: whole.padStart(r.whole, '0'), part };
}
const LETTER = { z: 'zero', o: 'one', t: 'two', f: 'few', m: 'many', x: 'other' };
/** The kind of plural a number as it is written takes, by its letter. */
function plural(it, whole, part, kind = 'c') {
  const t = it.pl[kind], [s, odd = {}] = Array.isArray(t) ? t : [t];
  if (part) { const d = it.pl.d; if (kind === 'o') return 'x'; const w = Number(whole.slice(-2)); return d.length === 1 ? d : d[(whole.length > 2 || w > 29 ? 20 + w % 10 : w) * 10 + Number(/^0+[1-9]/.test(part) ? 5 : part[0])]; }
  if (s.length === 1 && !odd.M) return s;
  if (odd.M && whole.length > 6 && /0{6}$/.test(whole)) return odd.M;
  const n = Number(whole.slice(-3)); if (whole.length < 4 && has(odd, n)) return odd[n];
  return s.length === 1 ? s : Number(whole) < 200 ? s[Number(whole)] : s[100 + n % 100];
}
const of = (v, kind) => typeof v === 'string' ? v : v[kind] ?? v.x ?? Object.values(v)[0];

/** Splits what is written by a pattern: `{x}` by `put`, the rest as it stands. */
function fill(pattern, put, kind = 'literal') {
  const out = [];
  for (const p of pattern.split(/(\{[^}]+\})/)) {
    if (!p) continue;
    if (p[0] === '{' && p.length > 2) { const got = put(p.slice(1, -1)); if (Array.isArray(got)) out.push(...got); else if (got) out.push(got); continue; }
    if (kind === 'literal') { out.push({ type: 'literal', value: p }); continue; }
    const [, a, b, c] = /^(\s*)(.*?)(\s*)$/s.exec(p);
    if (a) out.push({ type: 'literal', value: a }); if (b) out.push({ type: kind, value: b }); if (c) out.push({ type: 'literal', value: c });
  }
  return out;
}
const joined = parts => { let t = ''; for (const p of parts) t += p.value; return t; };

function placesOf(o, least, most, compact) {
  const r = { whole: number(o, 'minimumIntegerDigits', 1, 21, 1) };
  const a = o.minimumFractionDigits, b = o.maximumFractionDigits, c = o.minimumSignificantDigits, d = o.maximumSignificantDigits;
  r.step = number(o, 'roundingIncrement', 1, 5000, 1); if (![1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000].includes(r.step)) throw new RangeError('roundingIncrement value is out of range.');
  r.mode = choice(o, 'roundingMode', ['ceil', 'floor', 'expand', 'trunc', 'halfCeil', 'halfFloor', 'halfExpand', 'halfTrunc', 'halfEven'], 'halfExpand');
  r.by = choice(o, 'roundingPriority', ['auto', 'morePrecision', 'lessPrecision'], 'auto');
  r.strip = choice(o, 'trailingZeroDisplay', ['auto', 'stripIfInteger'], 'auto') === 'stripIfInteger';
  const sig = c !== undefined || d !== undefined, place = a !== undefined || b !== undefined; if (r.step > 1) most = least;
  const wantSig = r.by !== 'auto' || sig, wantPlace = r.by !== 'auto' || !sig && (place || !compact);
  if (wantSig) { r.sigLeast = sig ? number({ v: c }, 'v', 1, 21, 1) : 1; r.sigMost = sig ? number({ v: d }, 'v', r.sigLeast, 21, 21) : 21; }
  if (wantPlace) {
    let low = number({ v: a }, 'v', 0, 100), high = number({ v: b }, 'v', 0, 100);
    if (low === undefined && high === undefined) { low = least; high = most; }
    else if (low === undefined) low = Math.min(least, high); else if (high === undefined) high = Math.max(most, low);
    else if (low > high) throw new RangeError('maximumFractionDigits value is out of range.');
    r.least = low; r.most = high;
  }
  if (!wantSig && !wantPlace) Object.assign(r, { least: 0, most: 0, sigLeast: 1, sigMost: 2, kind: 'more', compact: true });
  else r.kind = r.by === 'morePrecision' ? 'more' : r.by === 'lessPrecision' ? 'less' : wantSig ? 'sig' : 'place';
  return r;
}
function numberMaker(asked, options) {
  const p = pick(asked), o = loose(options), s = { p, it: known(p.name) };
  choice(o, 'localeMatcher', ['lookup', 'best fit']);
  s.nu = numbering(p, o); s.digits = digitsOf(s.nu, s.it);
  s.style = choice(o, 'style', ['decimal', 'percent', 'currency', 'unit'], 'decimal');
  s.currency = choice(o, 'currency'); if (s.currency !== undefined && !/^[a-z]{3}$/i.test(s.currency)) throw new RangeError(`Invalid currency code : ${s.currency}`);
  if (s.style === 'currency' && s.currency === undefined) throw new TypeError('Currency code is required with currency style.');
  s.currency = s.currency?.toUpperCase();
  s.show = choice(o, 'currencyDisplay', ['code', 'symbol', 'narrowSymbol', 'name'], 'symbol'); s.sign = choice(o, 'currencySign', ['standard', 'accounting'], 'standard');
  s.unit = choice(o, 'unit'); if (s.unit !== undefined && !fineUnit(s.unit)) throw new RangeError(`Invalid unit argument for Intl.NumberFormat() '${s.unit}'`);
  if (s.style === 'unit' && s.unit === undefined) throw new TypeError('Unit is required with unit style.');
  s.unitDisplay = choice(o, 'unitDisplay', ['short', 'narrow', 'long'], 'short');
  s.notation = choice(o, 'notation', ['standard', 'scientific', 'engineering', 'compact'], 'standard');
  const cents = s.style === 'currency' ? all.cd[s.currency] ?? 2 : 0, usual = s.style === 'currency' && s.notation === 'standard' ? [cents, cents] : [0, s.style === 'percent' ? 0 : 3];
  s.r = placesOf(o, usual[0], usual[1], s.notation === 'compact');
  s.compact = choice(o, 'compactDisplay', ['short', 'long'], 'short');
  const g = o.useGrouping; s.group = g === undefined ? s.notation === 'compact' ? 'min2' : 'auto' : g === true || g === 'always' ? 'always' : g === 'true' || g === 'false' ? s.notation === 'compact' ? 'min2' : 'auto' : !g ? false : choice(o, 'useGrouping', ['min2', 'auto', 'always']);
  s.signs = choice(o, 'signDisplay', ['auto', 'never', 'always', 'exceptZero', 'negative'], 'auto');
  return s;
}
const fineUnit = u => { const names = all.sup.unit.split(' '), [a, b, ...c] = u.split('-per-'); return names.includes(u) || !c.length && b !== undefined && names.includes(a) && names.includes(b); };
/** What stands before and after a number of this kind, as a pattern. */
function around(s, kind, neg, odd = false) {
  const n = s.it.n;
  if (s.style === 'percent') return n.p[neg];
  if (s.style === 'currency') {
    if (s.show === 'name') return of(n.cn, kind).replace('{n}', neg ? n.m ?? '{-}{n}' : '{n}');
    const sym = symbolOf(s), code = n.c[2], before = /\{c\}.*\{n\}/.test(n.c[0]), edge = before ? [...sym].at(-1) : [...sym][0];
    const apart = !odd && s.show === 'code' || !/[\p{S}\p{Z}]/u.test(edge); return n.c[s.sign === 'accounting' ? (neg ? 4 : 7) + apart : apart * 2 + neg];
  }
  if (s.style === 'unit') return (neg ? '{-}' : '') + unitOf(s, kind);
  return neg ? n.m ?? '{-}{n}' : '{n}';
}
function symbolOf(s) {
  if (s.show === 'code') return s.currency;
  const names = known(s.p.name, '/n'); return s.show === 'narrowSymbol' && own(names.w, s.currency) || own(names.y, s.currency) || s.currency;
}
function unitOf(s, kind) {
  const u = s.it.u, by = s.unitDisplay[0], get = x => own(u[by], x) ?? own(u.s, x), whole = get(s.unit); if (whole) return of(whole, kind);
  const [a, b] = s.unit.split('-per-'); return of(get(a), kind) + '/' + of(get(b), 'o').replace('{n}', '').trim();
}
function numberParts(s, x) {
  const n = s.it.n, sy = s.digits && n.sl && s.nu !== 'latn' && s.nu === n.nu ? n.s : n.sl ?? n.s, type = (t, v) => ({ type: t, value: v });
  let body = [], kind = 'x', neg = x.neg, zero = false;
  if (s.style === 'percent' && x.d) x = { ...x, e: x.e + 2 };
  const money = s.style === 'currency' && n.sc ? [...n.sc, ...sy.slice(2)] : sy, split = (whole, part) => {
    const out = [], [first, rest, least] = n.g, long = s.group === 'always' ? first + 1 : s.group === 'min2' ? first + 2 : first + least;
    if (s.group && money[1] && whole.length >= long) {
      const cut = [whole.slice(-first)]; let left = whole.slice(0, -first); while (left) { cut.unshift(left.slice(-rest)); left = left.slice(0, -rest); }
      cut.forEach((c, k) => { if (k) out.push(type('group', money[1])); out.push(type('integer', inDigits(c, s.digits))); });
    } else out.push(type('integer', inDigits(whole, s.digits)));
    if (part) out.push(type('decimal', money[0]), type('fraction', inDigits(part, s.digits)));
    return out;
  };
  if (x.nan) { body = [type('nan', sy[5])]; neg = false; } else if (x.inf) body = [type('infinity', sy[6])];
  else if (s.notation === 'compact') {
    let cut = 0, way = null, got = null;
    for (let e = Math.max(0, x.d ? x.e - 1 : 0); ; ) {
      const row = e >= 3 ? n.k[s.compact][Math.min(e, 14) - 3] : null; cut = row ? row[0] : 0; way = cut ? row[1] : null;
      got = rounded({ ...x, e: x.d ? x.e - cut : 1 }, s.r); const then = cut + (got.y.d ? got.y.e : 1) - 1; if (then <= e) break; e = then;
    }
    zero = !got.y.d; kind = plural(s.it, got.whole, got.part); body = split(got.whole, got.part);
    if (way) { const num = body; body = fill(got.whole === '1' && !got.part && way._1 || of(way, kind), k => k === 'n' ? num : null, 'compact'); if (cut >= 6) kind = plural(s.it, '1000000', ''); }
  } else if (s.notation !== 'standard') {
    let e = x.d ? x.e - 1 : 0; const by = s.notation === 'engineering' ? 3 : 1; e = Math.floor(e / by) * by;
    let got = rounded({ ...x, e: x.d ? x.e - e : 1 }, s.r); if (got.y.d && got.y.e > by) { e += by; got = rounded({ ...x, e: x.e - e }, s.r); }
    zero = !got.y.d; body = [...split(got.whole, got.part), type('exponentSeparator', n.x ?? 'E')]; if (e < 0) body.push(type('exponentMinusSign', (n.m ?? '{-}').replace('{n}', '').replace('{-}', sy[2]))); body.push(type('exponentInteger', inDigits(String(Math.abs(e)), s.digits)));
  } else { const got = rounded(x, s.r); zero = !got.y.d; kind = plural(s.it, got.whole, got.part); body = split(got.whole, got.part); }
  const sign = { auto: neg ? '-' : '', never: '', always: neg ? '-' : '+', exceptZero: zero || x.nan ? '' : neg ? '-' : '+', negative: neg && !zero ? '-' : '' }[s.signs];
  const odd = x.nan || x.inf; let pattern = around(s, kind, sign ? 1 : 0, odd); if (sign === '+' && !pattern.includes('{-}')) pattern = '{-}' + around(s, kind, 0, odd);
  if (s.style === 'unit' && sign) pattern = pattern.replace('{-}', '').replace('{n}', n.m ?? '{-}{n}');
  return fill(pattern, k => k === 'n' ? body : k === '-' ? type(sign === '+' ? 'plusSign' : 'minusSign', sy[sign === '+' ? 3 : 2]) : k === '%' ? type('percentSign', sy[4]) : type('currency', s.show === 'name' ? of2(s, kind) : symbolOf(s)), s.style === 'unit' ? 'unit' : 'literal');
}
function of2(s, kind) { const v = own(known(s.p.name, '/n').c, s.currency); return v === undefined ? s.currency : typeof v === 'string' ? v : of(v[1], kind); }

// ----- clocks -----
let clocks = null; const clock = new Map();
const in36 = t => parseInt(t, 36);
function zoneNamed(name) {
  const at = /^([-+])(\d\d)(?::?(\d\d))?$/.exec(name);
  if (at) { const m = Number(at[2]) * 60 + Number(at[3] ?? 0); if (at[2] > '23' || (at[3] ?? '0') > '59') return null; return { name: m ? `${at[1]}${at[2]}:${at[3] ?? '00'}` : '+00:00', fixed: (at[1] === '-' ? -m : m) * 6e4 }; }
  if (/^(etc\/)?(utc|gmt|zulu|universal|uct|greenwich|gmt[+-]?0)$/i.test(name)) return { name: 'UTC', fixed: 0 };
  clocks ??= zones(); const low = name.toLowerCase(); if (!/^[a-z][\w/+-]*$/i.test(name)) return null;
  const from = clocks.toLowerCase().search(new RegExp('\\n' + low.replace(/[+]/g, '\\+') + '[|=]')); if (from < 0) return null;
  const line = clocks.slice(from + 1, clocks.indexOf('\n', from + 1)), real = /^[^|=]+/.exec(line)[0];
  return { name: real, line };
}
function zone(name) {
  let z = clock.get(name.toLowerCase()); if (z) return z;
  z = zoneNamed(name); if (!z) throw new RangeError(`Invalid time zone specified: ${name}`);
  if (z.line) {
    let line = z.line; if (line[z.name.length] === '=') { const same = '\n' + line.slice(z.name.length + 1) + '|', at = clocks.indexOf(same); line = clocks.slice(at + 1, clocks.indexOf('\n', at + 1)); }
    const [, first, steps, rule] = line.split('|'); z.first = in36(first) * 1e3; z.at = []; z.by = []; let t = 0;
    for (const s of steps ? steps.split(' ') : []) { const [d, off] = s.split(':'); t += in36(d); z.at.push(t * 1e3); z.by.push(in36(off) * 1e3); }
    z.rule = ruleOf(rule); delete z.line;
  }
  clock.set(name.toLowerCase(), z); return z;
}
/** `CET-1CEST,M3.5.0,M10.5.0/3`: what a clock does for ever after. */
function ruleOf(text) {
  const m = /^(?:<[^>]+>|[A-Za-z]+)([-+]?[\d:]+)(?:(?:<[^>]+>|[A-Za-z]+)([-+]?[\d:]+)?,([^,]+),([^,]+))?$/.exec(text ?? ''); if (!m && !sec) return null;
  const secs = t => { const neg = t[0] === '-', [h, i = 0, s = 0] = t.replace(/^[-+]/, '').split(':').map(Number); return (neg ? -1 : 1) * (h * 3600 + i * 60 + s) * 1e3; };
  const usual = -secs(m[1]); if (!m[3]) return { usual };
  const turn = t => { const [day, time = '2'] = t.split('/'); return { day, time: secs(time) }; };
  return { usual, summer: m[2] ? -secs(m[2]) : usual + 36e5, from: turn(m[3]), to: turn(m[4]) };
}
function turnIn(year, { day, time }) {
  const m = /^M(\d+)\.(\d)\.(\d)$/.exec(day);
  if (!m) { const n = Number(day.replace('J', '')); return Date.UTC(year, 0, 1) + (n - (day[0] === 'J' ? 1 : 0) + (day[0] === 'J' && n > 59 && !(year % 4) ? 1 : 0)) * 864e5 + time; }
  const [mo, week, wd] = [m[1] - 1, +m[2], +m[3]], first = new Date(Date.UTC(year, mo, 1)).getUTCDay(); let d = 1 + (wd - first + 7) % 7 + (week - 1) * 7; const last = new Date(Date.UTC(year, mo + 1, 0)).getUTCDate(); while (d > last) d -= 7;
  return Date.UTC(year, mo, d) + time;
}
function aheadIn(z, t) {
  if (z.fixed !== undefined) return z.fixed;
  if (!z.at.length || t < z.at[0]) { if (!z.at.length && z.rule?.summer === undefined) return z.rule?.usual ?? z.first; if (z.at.length) return z.first; }
  if (z.at.length && t < z.at.at(-1)) { let a = 0, b = z.at.length; while (b - a > 1) { const m = a + b >> 1; if (z.at[m] <= t) a = m; else b = m; } return z.by[a]; }
  const r = z.rule; if (!r) return z.by.at(-1) ?? z.first; if (r.summer === undefined) return r.usual;
  const year = new Date(t + r.usual).getUTCFullYear(), a = turnIn(year, r.from) - r.usual, b = turnIn(year, r.to) - r.summer;
  return (a < b ? t >= a && t < b : t >= a || t < b) ? r.summer : r.usual;
}
const offsetOf = (name, t) => name === LOCAL ? t >= 0 ? ahead(t) : aheadIn(zone(name), t) : aheadIn(zone(name), t);
function wayOff(ms, long, head) {
  const m = Math.floor(Math.abs(ms) / 6e4), h = Math.floor(m / 60), i = m % 60, sec = Math.abs(ms) / 1e3 % 60, two = v => String(v).padStart(2, '0');
  if (!m) return head.zero ?? head.text; const sign = ms < 0 ? '-' : '+';
  return head.text + sign + (long ? two(h) : h) + (long || i || sec ? ':' + two(i) : '') + (sec ? ':' + two(sec) : '');
}
function zoneWords(s, t, off) {
  const g = s.it.z.g, head = { text: g[1].replace(/[-+\u2212]\d.*$/, '') }, cut = /01([^\d])00(.*)$/.exec(g[3]) ?? [0, ':', ''], how = s.o.timeZoneName ?? (s.ts === 'full' ? 'long' : 'short'), long = /^long/.test(how), sign = v => { const t = v.slice(head.text.length); return !t ? v : head.text + inDigits((g[1].includes('\u2212') ? t.replace('-', '\u2212') : t).replaceAll(':', cut[1]), s.digits) + cut[2]; };
  if (/Offset$/.test(how)) return sign(wayOff(off, long, head));
  if (s.zone === 'UTC') return long ? g[5] : g[0];
  const as = own(all.zones, s.zone) ?? (zone(s.zone).fixed === undefined ? sameClock(s.zone) : 0), names = as && s.it.z[as === 1 ? s.zone : as];
  if (names && t >= 0) {
    const year = new Date(t).getUTCFullYear(), jan = offsetOf(s.zone, Date.UTC(year, 0, 1)), jul = offsetOf(s.zone, Date.UTC(year, 6, 1));
    const at = long ? 0 : 2, v = off > Math.min(jan, jul) && !/Generic/.test(how) ? names[at + 1] || names[at] : names[at]; if (!off && long) return v;
    if (!/^(GMT|UTC)([-+\u2212]|$)/.test(v) && !(head.text && v.startsWith(head.text))) return v;
  }
  return sign(wayOff(off, long, head));
}
/** The zone by its common name that an older name is for. */
function sameClock(name) { clocks ??= zones(); const root = z => { const m = /^[^|=]+=(.*)/.exec(zoneNamed(z)?.line ?? ''); return m ? m[1] : z; }, mine = root(name); for (const z in all.zones) if (all.zones[z] && root(z) === mine) return all.zones[z] === 1 ? z : all.zones[z]; return 0; }

// ----- dates -----
const FIELDS = ['weekday', 'era', 'year', 'month', 'day', 'dayPeriod', 'hour', 'minute', 'second', 'fractionalSecondDigits', 'timeZoneName'];
function dateMaker(asked, options, need = 'any', or = 'date') {
  const p = pick(asked), given = options === undefined ? Object.create(null) : loose(options), it = known(p.name), s = { p, it, o: Object.create(null) };
  choice(given, 'localeMatcher', ['lookup', 'best fit']);
  const ca = choice(given, 'calendar'); if (ca !== undefined && !/^[a-z\d]{3,8}(-[a-z\d]{3,8})*$/i.test(ca)) throw new RangeError(`Invalid calendar : ${ca}`);
  const cal = ca ?? p.more.ca; s.thai = cal === 'buddhist' || p.name === 'th' && cal !== 'gregory'; s.ca = s.thai ? 'buddhist' : p.name === 'fa' ? 'persian' : 'gregory';
  s.nu = numbering(p, given); s.digits = digitsOf(s.nu, it);
  const h12 = given.hour12 === undefined ? undefined : Boolean(given.hour12), hc = choice(given, 'hourCycle', ['h11', 'h12', 'h23', 'h24']) ?? (/^h(11|12|23|24)$/.test(p.more.hc) ? p.more.hc : undefined);
  let tz = given.timeZone; if (tz === undefined) tz = LOCAL; else { tz = String(tz); tz = tz === LOCAL ? tz : zone(tz).name; } s.zone = tz;
  const W = ['narrow', 'short', 'long'], N = ['2-digit', 'numeric'];
  const o = s.o; o.weekday = choice(given, 'weekday', W); o.era = choice(given, 'era', W); o.year = choice(given, 'year', N); o.month = choice(given, 'month', [...N, ...W]); o.day = choice(given, 'day', N);
  o.dayPeriod = choice(given, 'dayPeriod', W); o.hour = choice(given, 'hour', N); o.minute = choice(given, 'minute', N); o.second = choice(given, 'second', N); o.fractionalSecondDigits = number(given, 'fractionalSecondDigits', 1, 3);
  o.timeZoneName = choice(given, 'timeZoneName', ['short', 'long', 'shortOffset', 'longOffset', 'shortGeneric', 'longGeneric']); choice(given, 'formatMatcher', ['basic', 'best fit']);
  const ST = ['full', 'long', 'medium', 'short']; s.ds = choice(given, 'dateStyle', ST); s.ts = choice(given, 'timeStyle', ST);
  if (s.ds || s.ts) {
    const said = FIELDS.find(f => o[f] !== undefined); if (said) throw new TypeError(`Can't set option ${said} when ${s.ds ? 'dateStyle' : 'timeStyle'} is used`);
    if (need === 'date' && s.ts) throw new TypeError('Invalid option : timeStyle'); if (need === 'time' && s.ds) throw new TypeError('Invalid option : dateStyle');
  } else {
    const some = f => f.some(k => o[k] !== undefined), date = some(['weekday', 'year', 'month', 'day']), time = some(['dayPeriod', 'hour', 'minute', 'second', 'fractionalSecondDigits']);
    if (!(need !== 'time' && date || need !== 'date' && time)) { if (or !== 'time') o.year = o.month = o.day = 'numeric'; if (or !== 'date') o.hour = o.minute = o.second = 'numeric'; }
  }
  if (o.hour || s.ts) { s.hc = h12 === undefined ? hc ?? it.d.hc : h12 ? it.d.h12 : it.d.h24; }
  s.pattern = patternOf(s); return s;
}
const SHORT = { narrow: 's', short: 's', long: 'l', numeric: 'n', '2-digit': '2' };
const dateKey = o => ['weekday', 'year', 'month', 'day'].map(k => SHORT[o[k]] ?? '-').join('');
function patternOf(s) {
  const o = s.o, d = s.it.d, twelve = s.hc === 'h11' || s.hc === 'h12' ? 1 : 0, usual = d.hc === 'h11' || d.hc === 'h12' ? 1 : 0, ST = ['full', 'long', 'medium', 'short'];
  if (s.ds || s.ts) {
    let t = s.ts && d.ts[ST.indexOf(s.ts)]; if (t && twelve !== usual) { t = d.t[`${twelve}nm${s.ts === 'short' ? '' : 's'}`]; if (/full|long/.test(s.ts)) t = d.tz.replace(/^.*?(?=[^{}:\w]*\{z\})|(?<=\{z\}[^{}]*)[^ ].*$/, '{T}').replace('{T}', t); }
    const date = s.ds && d.ds[ST.indexOf(s.ds)]; if (!t || !date) return t || date; return d.gs[ST.indexOf(s.ds)].replace('{D}', date).replace('{T}', t);
  }
  let date = '', time = ''; const key = dateKey(o);
  if (key !== '----') { date = d.k[key]; if (o.weekday === 'narrow') date = date.replace(/\{[egEFOPQR]\}/, '{f}'); if (o.month === 'narrow') date = date.replace(/\{[AaBbGIJKL]\}/, '{c}'); }
  if (o.era) { const alone = d.k['-n--']; date = date.includes(alone) ? date.replace(alone, () => d.er) : date.replace(/\{[yY]\}/, y => d.er.replace('{y}', y)) || '{r}'; } if (o.era && !date.includes('{r}')) date += ' {r}';
  if (o.hour) { const key = twelve + SHORT[o.hour]; time = o.minute === '2-digit' && d.t[key + (o.second ? 'Ms' : 'M')] || d.t[key + (o.second ? 'ms' : o.minute ? 'm' : '')]; }
  else if (o.minute && o.second) time = d.t.ms; else if (o.minute) time = d.t.m; else if (o.second) time = d.t.s;
  if (o.fractionalSecondDigits) time = /\{[st]\}/.test(time) ? time.replace(/(\{[st]\})/, '$1' + (s.digits ? s.it.n.s[0] : /\}(.*)\{S\}/.exec(d.fs)?.[1] ?? '.') + '{S}') : time ? time + ' {S}' : '{S}';
  if (o.dayPeriod && !/\{p\}/.test(time)) time = time ? time + ' {p}' : '{p}';
  let out = date && time && key.endsWith('---') && key[0] !== '-' ? (o.hour && !o.minute ? d.gh : d.gw).replace(/\{[EeF]\}/, t => o.weekday === 'long' ? t : date).replace('{T}', () => time) : date && time ? (d.gk[o.month === 'long' ? o.weekday ? 0 : 1 : o.month === 'short' ? 2 : 3]).replace('{D}', () => date).replace('{T}', () => time) : date || time;
  if (o.timeZoneName) out = time ? out.replace(time, () => o.hour && !o.minute && twelve === usual && o.hour === 'numeric' ? d.hz : d.tz.includes('{T}') ? d.tz.replace('{T}', () => time) : time + ' {z}') : d.dz.includes('{T}') ? d.dz.replace('{T}', () => date) : date ? date + ', {z}' : '{z}';
  return out;
}
const names = (d, k) => { let v = d.w[k]; while (v === 0) v = d.w[k = { b: 'a', B: 'A', a: 'A' }[k]]; return v; };
/** The Persian calendar: eight leap years in each thirty-three. `day` is counted from 1970. */
function persian(day) {
  const since = day + 492268; let y = 1 + Math.floor((33 * since + 3) / 12053); const from = 365 * (y - 1) + Math.floor((8 * y + 21) / 33), at = since - from;
  const m = at < 216 ? Math.floor(at / 31) : Math.floor((at - 6) / 30); return { y, m, d: at - (m < 7 ? 31 * m : 30 * m + 6) + 1 };
}
function fieldsAt(s, t) {
  const off = offsetOf(s.zone, t), d = new Date(t + off); let y = d.getUTCFullYear(), m = d.getUTCMonth(), day = d.getUTCDate();
  if (s.ca === 'persian') ({ y, m, d: day } = persian(Math.floor((t + off) / 864e5)));
  return { off, t, y, m, d: day, w: d.getUTCDay(), h: d.getUTCHours(), i: d.getUTCMinutes(), s: d.getUTCSeconds(), ms: d.getUTCMilliseconds() };
}
function timeIn(v) {
  const t = v === undefined ? now() : typeof v === 'object' && v !== null && !(v instanceof Date) ? Number(v) : Number(v);
  if (!(Math.abs(t) <= 864e13)) throw new RangeError('Invalid time value'); return Math.trunc(t) + 0;
}
function dateField(s, f, k) {
  const d = s.it.d, two = v => inDigits(String(v).padStart(2, '0'), s.digits), one = v => inDigits(String(v), s.digits), is = (type, value) => ({ type, value });
  const hour = () => s.hc === 'h12' ? f.h % 12 || 12 : s.hc === 'h11' ? f.h % 12 : s.hc === 'h24' ? f.h || 24 : f.h, year = s.thai ? f.y + 543 : f.y < 1 ? 1 - f.y : f.y;
  switch (k) {
    case 'd': return is('day', one(f.d)); case 'D': return is('day', two(f.d)); case 'm': return is('month', one(f.m + 1)); case 'M': return is('month', two(f.m + 1));
    case 'A': case 'a': case 'B': case 'b': case 'c': return is('month', names(d, k)[f.m]); case 'E': case 'e': case 'f': case 'F': case 'g': case 'O': case 'P': case 'Q': case 'R': return is('weekday', names(d, k)[f.w]);
    case 'y': return is('year', one(year)); case 'Y': return is('year', two(year % 100)); case 'r': return is('era', s.thai ? d.en[1] : d.en[f.y < 1 ? 0 : 1]);
    case 'h': return is('hour', s.o.hour === '2-digit' ? two(hour()) : one(hour())); case 'H': return is('hour', two(hour())); case 'i': return is('minute', two(f.i)); case 'j': return is('minute', one(f.i)); case 's': return is('second', two(f.s)); case 't': return is('second', one(f.s));
    case 'S': return is('fractionalSecond', inDigits(String(f.ms).padStart(3, '0').slice(0, s.o.fractionalSecondDigits ?? 3), s.digits)); case 'p': return is('dayPeriod', d.af && s.ts ? d.af[f.h] : d.ap[f.h < 12 ? 0 : 1]); case 'z': return is('timeZoneName', zoneWords(s, f.t, f.off));
    default: return d.w[k] ? is('month', d.w[k][f.m]) : null;
  }
}
const dateParts = (s, t) => { const f = fieldsAt(s, t); return fill(s.pattern, k => dateField(s, f, k)); };
function rangeParts(s, a, b) {
  const x = fieldsAt(s, a), y = fieldsAt(s, b), o = s.o, d = s.it.d, tag = (parts, source) => parts.map(p => ({ ...p, source }));
  const one = tag(dateParts(s, a), 'shared'), two = dateParts(s, b);
  const first = x.y !== y.y ? 'y' : x.m !== y.m ? 'M' : x.d !== y.d ? 'd' : '', date = s.ds ? { full: 'lnln', long: '-nln', medium: /\{[mM]\}/.test(d.ds[2]) ? '-nnn' : '-nsn', short: '-nnn' }[s.ds] : dateKey(o).replace(/2/g, 'n'); let pattern = null, before = '';
  const time = !!(s.ts || o.hour || o.minute || o.second);
  if (first && time && date === '----') { const more = { ...s, ts: undefined, o: { ...o, year: 'numeric', month: 'numeric', day: 'numeric', ...(s.ts ? { hour: 'numeric', minute: 'numeric', second: s.ts === 'short' ? undefined : 'numeric' } : {}) } }; more.pattern = patternOf(more); return rangeParts(more, a, b); }
  if (joined(one) === joined(two)) return one;
  if (first && !time && !o.era && !o.timeZoneName) { pattern = own(d.r, date + first); if (s.ds === 'short' || o.month === '2-digit' || o.day === '2-digit' || o.year === '2-digit') pattern = null; }
  else if (!first && (o.hour && o.minute && !o.second || s.ts === 'short') && !o.timeZoneName) {
    const twelve = /h1/.test(s.hc) ? 1 : 0; pattern = d.r['t' + twelve + (twelve && (x.h < 12) !== (y.h < 12) ? 'p' : '')];
    if (date !== '----') { const t = /\{[hH]\}.*\{i\}(\s*\{p\})?|\{p\}.*\{i\}/.exec(s.pattern); if (t) pattern = s.pattern.slice(0, t.index) + pattern + s.pattern.slice(t.index + t[0].length); }
  }
  if (!pattern) return [...tag(one, 'startRange'), { type: 'literal', value: d.rs, source: 'shared' }, ...tag(two, 'endRange')];
  const month = /\{([AaBbcGIJKL])\}/.exec(pattern)?.[1], week = /\{([EFegfOPQR])\}/.exec(pattern)?.[1], hour = /\{([hH])\}/.exec(pattern)?.[1]; let other = false; const shared = new Set(pattern.includes('{>') ? [] : ['x']);
  const ends = [...pattern.matchAll(/\{>(.)\}/g)].map(m => m[1].toLowerCase()), starts = [...pattern.matchAll(/\{([^>])\}/g)].map(m => m[1].toLowerCase());
  const split = pattern.indexOf('{>');
  return fill(pattern, k => {
    if (k[0] === '>') { k = k[1]; if (/[AaBbcGIJKL]/.test(k)) k = month ?? k; if (/[EFegfOPQR]/.test(k)) k = week ?? k; if (k === 'h') k = hour ?? k; other = true; return { ...dateField(s, y, k), source: 'endRange' }; }
    const both = { ...dateField(s, x, k) }; both.source = ends.includes(k.toLowerCase()) || starts.filter(q => q === k.toLowerCase()).length > 1 || (k === 'd' || k === 'D') ? 'startRange' : 'shared'; return both;
  }).map(p => p.source ? p : { ...p, source: 'shared' });
}

// ----- the makers themselves -----
const of_ = (me, kind, what) => { const s = keep.get(me); if (!s || s.kind !== kind) throw new TypeError(`Method Intl.${kind}.prototype.${what} called on incompatible receiver ${typeof me === 'object' ? '#<Object>' : String(me)}`); return s; };
const Intl = {}; Object.defineProperty(Intl, Symbol.toStringTag, { value: 'Intl', configurable: true });
function maker(name, length, make, methods, getters = {}, free = false) {
  const F = { [name]: function (...a) {
    if (!new.target && !free) throw new TypeError(`Constructor Intl.${name} requires 'new'`);
    const s = make(a[0], a[1]); s.kind = name; const me = Object.create(new.target?.prototype ?? F.prototype); keep.set(me, s); return me;
  } }[name];
  Object.defineProperty(F, 'length', { value: length, configurable: true });
  Object.defineProperty(F, 'prototype', { writable: false });
  const P = F.prototype;
  for (const k in methods) { const f = methods[k]; const m = { [k](...a) { return f(of_(this, name, k), ...a); } }[k]; Object.defineProperty(m, 'length', { value: f.length - 1, configurable: true }); Object.defineProperty(P, k, { value: m, writable: true, configurable: true }); }
  for (const k in getters) { const f = getters[k]; Object.defineProperty(P, k, { get: Object.getOwnPropertyDescriptor({ get [k]() { return f(of_(this, name, k), this); } }, k).get, configurable: true }); }
  Object.defineProperty(P, Symbol.toStringTag, { value: 'Intl.' + name, configurable: true });
  if (name !== 'Locale') Object.defineProperty(F, 'supportedLocalesOf', { value: { supportedLocalesOf(locales) { const o = arguments[1]; if (o !== undefined) choice(loose(o), 'localeMatcher', ['lookup', 'best fit']); return listOf(locales).filter(near); } }.supportedLocalesOf, writable: true, configurable: true });
  Object.defineProperty(Intl, name, { value: F, writable: true, configurable: true }); return F;
}
const bound = (s, f) => s.bound ??= Object.defineProperty(f, 'name', { value: '', configurable: true });
const numbersSaid = s => { const r = s.r, place = r.kind !== 'sig', sig = r.kind !== 'place'; return clean({ minimumIntegerDigits: r.whole, minimumFractionDigits: place ? r.least : undefined, maximumFractionDigits: place ? r.most : undefined, minimumSignificantDigits: sig ? r.sigLeast : undefined, maximumSignificantDigits: sig ? r.sigMost : undefined }); };
const roundsSaid = s => ({ roundingIncrement: s.r.step, roundingMode: s.r.mode, roundingPriority: s.r.compact ? 'morePrecision' : s.r.by, trailingZeroDisplay: s.r.strip ? 'stripIfInteger' : 'auto' });
function numberRange(s, a, b) {
  if (a === undefined || b === undefined) throw new TypeError('start or end is undefined'); const x = numberIn(a), y = numberIn(b); if (x.nan || y.nan) throw new RangeError('Invalid number value'); const p = numberParts(s, x), q = numberParts(s, y);
  if (joined(p) === joined(q)) return [{ type: 'approximatelySign', value: '~', source: 'shared' }, ...p.map(v => ({ ...v, source: 'shared' }))];
  let head = [], tail = []; const edge = v => v.type === 'currency' || v.type === 'literal' || v.type === 'unit' || v.type === 'percentSign'; const same = (v, w) => v && w && v.type === w.type && v.value === w.value;
  let i = 0; while (edge(p[i] ?? {}) && same(p[i], q[i])) head.push(p[i++]); let j = 0; while (edge(p.at(-1 - j) ?? {}) && same(p.at(-1 - j), q.at(-1 - j))) tail.unshift(p.at(-1 - j++));
  if (s.style === 'currency' && head.length && !head.some(v => v.type === 'literal')) { head = []; i = 0; }
  const gap = head.length || tail.length || s.style === 'decimal' ? s.it.n.r : ` ${s.it.n.r.trim()} `, put = (l, source) => l.map(v => ({ ...v, source }));
  return [...put(head, 'shared'), ...put(p.slice(i, p.length - j), 'startRange'), { type: 'literal', value: gap, source: 'shared' }, ...put(q.slice(i, q.length - j), 'endRange'), ...put(tail, 'shared')];
}
const NumberFormat = maker('NumberFormat', 0, numberMaker, {
  formatToParts: (s, v) => numberParts(s, numberIn(v)), formatRange: (s, a, b) => joined(numberRange(s, a, b)), formatRangeToParts: (s, a, b) => numberRange(s, a, b),
  resolvedOptions: s => clean({ locale: where(s.p, { nu: s.p.more.nu === s.nu ? s.nu : '' }), numberingSystem: s.nu, style: s.style, currency: s.style === 'currency' ? s.currency : undefined, currencyDisplay: s.style === 'currency' ? s.show : undefined, currencySign: s.style === 'currency' ? s.sign : undefined, unit: s.style === 'unit' ? s.unit : undefined, unitDisplay: s.style === 'unit' ? s.unitDisplay : undefined, ...numbersSaid(s), useGrouping: s.group, notation: s.notation, compactDisplay: s.notation === 'compact' ? s.compact : undefined, signDisplay: s.signs, ...roundsSaid(s) }),
}, { format: s => bound(s, v => joined(numberParts(s, numberIn(v)))) }, true);
const DateTimeFormat = maker('DateTimeFormat', 0, (l, o) => dateMaker(l, o), {
  formatToParts: (s, t) => dateParts(s, timeIn(t)),
  formatRange: (s, a, b) => { if (a === undefined || b === undefined) throw new TypeError('startDate or endDate cannot be undefined'); return joined(rangeParts(s, timeIn(a), timeIn(b))); },
  formatRangeToParts: (s, a, b) => { if (a === undefined || b === undefined) throw new TypeError('startDate or endDate cannot be undefined'); return rangeParts(s, timeIn(a), timeIn(b)); },
  resolvedOptions: s => {
    const o = s.o, p = s.pattern, wide = { d: 'numeric', D: '2-digit', m: 'numeric', M: '2-digit', A: 'long', B: 'long', a: 'short', b: 'short', c: 'narrow' }, get = l => { const m = new RegExp(`\\{([${l}])\\}`).exec(p); return m && wide[m[1]]; };
    return clean({ locale: where(s.p, { ca: s.p.more.ca === s.ca ? s.ca : '', hc: s.hc && s.p.more.hc === s.hc ? s.hc : '', nu: s.p.more.nu === s.nu ? s.nu : '' }), calendar: s.ca, numberingSystem: s.nu, timeZone: s.zone, hourCycle: s.hc, hour12: s.hc && (s.hc === 'h11' || s.hc === 'h12'), weekday: o.weekday, era: o.era, year: o.year, month: s.ds ? undefined : o.month && (get('mMAaBbc') ?? o.month), day: s.ds ? undefined : o.day && (get('dD') ?? o.day), dayPeriod: o.dayPeriod, hour: o.hour && (/\{H\}/.test(p) ? '2-digit' : o.hour), minute: o.minute && (/\{i\}/.test(p) ? '2-digit' : o.minute), second: o.second && (/\{s\}/.test(p) ? '2-digit' : o.second), fractionalSecondDigits: o.fractionalSecondDigits, timeZoneName: o.timeZoneName, dateStyle: s.ds, timeStyle: s.ts });
  },
}, { format: s => bound(s, t => joined(dateParts(s, timeIn(t)))) }, true);
function collate(asked, options) {
  const p = pick(asked), o = loose(options), s = { p, usage: choice(o, 'usage', ['sort', 'search'], 'sort') };
  choice(o, 'localeMatcher', ['lookup', 'best fit']); const u = p.more; choice(o, 'collation');
  s.numeric = truth(o, 'numeric', 'kn' in u ? u.kn !== 'false' : false); s.caseFirst = choice(o, 'caseFirst', ['upper', 'lower', 'false'], /^(upper|lower)$/.test(u.kf) ? u.kf : 'false');
  s.sensitivity = choice(o, 'sensitivity', ['base', 'accent', 'case', 'variant'], 'variant'); s.skip = truth(o, 'ignorePunctuation', p.name === 'th');
  const north = /^(no|nn|da|fo)/.test(p.name) ? 1 : /^(sv|fi|se)/.test(p.name) ? 2 : 0;
  s.flags = north | (s.numeric ? 4 : 0) | ({ base: 1, accent: 2, case: 3, variant: 0 })[s.sensitivity] << 3 | (s.skip ? 32 : 0) | (s.caseFirst === 'upper' ? 64 : 0); return s;
}
maker('Collator', 0, collate, { resolvedOptions: s => ({ locale: where(s.p, { kn: 'kn' in s.p.more ? 'true' : '' }).replace(/-true$/, ''), usage: s.usage, sensitivity: s.sensitivity, ignorePunctuation: s.skip, collation: 'default', numeric: s.numeric, caseFirst: s.caseFirst }) },
  { compare: s => bound(s, (a, b) => order(String(a), String(b), s.flags)) }, true);
maker('PluralRules', 0, (l, options) => {
  const p = pick(l), o = loose(options); choice(o, 'localeMatcher', ['lookup', 'best fit']); const type = choice(o, 'type', ['cardinal', 'ordinal'], 'cardinal'), notation = choice(o, 'notation', ['standard', 'compact', 'scientific', 'engineering'], 'standard');
  return { p, it: known(p.name), type, notation, r: placesOf(o, 0, 3, false) };
}, {
  select: (s, v) => pluralOf(s, v),
  selectRange: (s, a, b) => { if (a === undefined || b === undefined) throw new TypeError('start or end is undefined'); if (Number.isNaN(Number(a)) || Number.isNaN(Number(b))) throw new RangeError('Invalid number value'); const end = pluralOf(s, b); return s.p.name === 'en' ? 'other' : end; },
  resolvedOptions: s => clean({ locale: s.p.tag, type: s.type, notation: s.notation, ...numbersSaid(s), pluralCategories: [...s.it.pl[s.type === 'ordinal' ? 'os' : 'cs']], ...roundsSaid(s) }),
});
const pluralOf = (s, v) => { const x = numberIn(Number(v)); if (x.nan || x.inf) return 'other'; const got = rounded(x, s.r); return LETTER[plural(s.it, got.whole.replace(/^0+(?=.)/, ''), got.part, s.type === 'ordinal' ? 'o' : 'c')]; };
function listParts(s, list) {
  if (list === undefined) return []; const items = []; for (const v of list) { if (typeof v !== 'string') throw new TypeError('Iterable yielded ' + String(v) + ' which is not a string'); items.push(v); }
  const q = s.it.l[s.type[0] + s.style[0]].map(x => x ?? ''), out = [], last = items.length - 1;
  items.forEach((v, n) => { if (n) { let gap = last === 1 ? q[0] : n === 1 ? q[1] : n === last ? q[3] : q[2];
    if (/^es/.test(s.p.name)) { if (gap.endsWith(' y ') && /^(i|hi(?!a|e))/i.test(v)) gap = gap.replace(' y ', ' e '); if (gap.endsWith(' o ') && /^(o|ho|8|11(?!\d))/i.test(v)) gap = gap.replace(' o ', ' u '); }
    if (gap) out.push({ type: 'literal', value: gap }); } out.push({ type: 'element', value: v }); });
  return out;
}
const listMaker = (l, options) => { const p = pick(l), o = open(options); choice(o, 'localeMatcher', ['lookup', 'best fit']); return { p, it: known(p.name), type: choice(o, 'type', ['conjunction', 'disjunction', 'unit'], 'conjunction'), style: choice(o, 'style', ['long', 'short', 'narrow'], 'long') }; };
maker('ListFormat', 0, listMaker, { format: (s, l) => joined(listParts(s, l)), formatToParts: (s, l) => listParts(s, l), resolvedOptions: s => ({ locale: s.p.tag, type: s.type, style: s.style }) });
const UNITS = ['second', 'minute', 'hour', 'day', 'week', 'month', 'quarter', 'year'];
function nearParts(s, v, unit) {
  v = Number(v); unit = String(unit).replace(/s$/, ''); if (!UNITS.includes(unit)) throw new RangeError(`Invalid unit argument for format() '${unit}'`); if (!Number.isFinite(v)) throw new RangeError('Invalid time value');
  const r = s.it.r, row = r[s.style[0] + unit] ?? r['l' + unit]; if (s.numeric === 'auto' && has(row[2], String(v))) return [{ type: 'literal', value: Object.is(v, -0) ? row[2][0] : row[2][v] }];
  const past = v < 0 || Object.is(v, -0), parts = numberParts(s.nf, numberIn(Math.abs(v))), get = t => parts.filter(p => p.type === t).map(p => p.value).join(''), kind = plural(s.it, String(Math.trunc(Math.abs(v))), /\./.test(String(v)) ? String(v).split('.')[1] : '');
  return fill(of(row[past ? 0 : 1], kind), k => k === 'n' ? parts.map(p => ({ ...p, unit })) : null);
}
maker('RelativeTimeFormat', 0, (l, options) => { const p = pick(l), o = loose(options); choice(o, 'localeMatcher', ['lookup', 'best fit']); const nu = numbering(p, o); return { p, it: known(p.name), nu, style: choice(o, 'style', ['long', 'short', 'narrow'], 'long'), numeric: choice(o, 'numeric', ['always', 'auto'], 'always'), nf: numberMaker(p.tag, { __proto__: null, numberingSystem: nu }) }; },
  { format: (s, v, u) => joined(nearParts(s, v, u)), formatToParts: (s, v, u) => nearParts(s, v, u), resolvedOptions: s => ({ locale: s.p.tag, style: s.style, numeric: s.numeric, numberingSystem: s.nu }) });
function called(s, code) {
  code = String(code); const n = known(s.p.name, '/n'), wrong = () => { throw new RangeError(`Invalid argument to Intl.DisplayNames.prototype.of`); }; let v;
  const lang = tag => { const hit = own(n.l, tag); if (hit && (s.dialect === 'dialect' || !tag.includes('-'))) return hit; const [l, ...rest] = tag.split('-'), main = own(n.l, l) ?? (l === 'nb' || l === 'no' ? own(n.l, l) : undefined); if (!main) return undefined; if (!rest.length) return main; return n.p.replace('{0}', () => main).replace('{1}', () => rest.map(r => own(n.r, r) ?? own(n.s, r) ?? r).join(', ')); };
  switch (s.type) {
    case 'region': if (!/^([a-z]{2}|\d{3})$/i.test(code)) wrong(); code = code.toUpperCase(); v = own(n.r, code); break;
    case 'currency': if (!/^[a-z]{3}$/i.test(code)) wrong(); code = code.toUpperCase(); v = s.style === 'long' ? own(n.c, code) : s.style === 'narrow' ? own(n.w, code) ?? own(n.y, code) : own(n.y, code); if (Array.isArray(v)) v = v[0]; break;
    case 'script': if (!/^[a-z]{4}$/i.test(code)) wrong(); code = code[0].toUpperCase() + code.slice(1).toLowerCase(); v = own(n.s, code); break;
    case 'language': if (!TAG.test(code) || /-[a-z\d]-/i.test(code)) wrong(); code = tidy(code); v = lang(code); break;
    case 'calendar': if (!/^[a-z\d]{3,8}(-[a-z\d]{3,8})*$/i.test(code)) wrong(); code = code.toLowerCase(); break;
    default: if (!['era', 'year', 'quarter', 'month', 'weekOfYear', 'weekday', 'day', 'dayPeriod', 'hour', 'minute', 'second', 'timeZoneName'].includes(code)) wrong();
  }
  return v ?? (s.fallback === 'code' ? code : undefined);
}
maker('DisplayNames', 2, (l, options) => {
  const p = pick(l); if (options === undefined) throw new TypeError('Cannot convert undefined or null to object'); const o = open(options); choice(o, 'localeMatcher', ['lookup', 'best fit']); const style = choice(o, 'style', ['narrow', 'short', 'long'], 'long'), type = choice(o, 'type', ['language', 'region', 'script', 'currency', 'calendar', 'dateTimeField']);
  if (type === undefined) throw new TypeError('Required option "type" must not be undefined'); return { p, style, type, fallback: choice(o, 'fallback', ['code', 'none'], 'code'), dialect: choice(o, 'languageDisplay', ['dialect', 'standard'], 'dialect') };
}, { of: (s, c) => called(s, c), resolvedOptions: s => clean({ locale: s.p.tag, style: s.style, type: s.type, fallback: s.fallback, languageDisplay: s.type === 'language' ? s.dialect : undefined }) });

// ----- letters, words and sentences -----
const MARK = /(?:\r\n|\p{RI}\p{RI}|[#*\d]\uFE0F?\u20E3|(?:\p{Extended_Pictographic}|\p{Emoji_Modifier_Base})(?:\p{Emoji_Modifier}|\p{M}|\uFE0F|[\u{E0020}-\u{E007F}])*(?:\u200D\p{Extended_Pictographic}(?:\p{Emoji_Modifier}|\p{M}|\uFE0F)*)*|[\u1100-\u115F]+[\u1160-\u11A7]*[\u11A8-\u11FF]*|[^\p{Cc}][\p{M}\u200D\u200C\u0E33\u0EB3]*|[^])/uy;
const WORD = /(?:[\p{Script=Han}\p{Script=Hiragana}]|[\p{Script=Katakana}ー]+|[\p{L}\p{N}_\p{M}]+(?:(?:['’.:·](?=\p{L})(?<=\p{L}['’.:·])|[.,;'](?=\p{N})(?<=\p{N}[.,;']))[\p{L}\p{N}_\p{M}]+)*|[ \t\u2000-\u200A]+|\r\n)/uy;
const SENTENCE = /[^.!?\n\u3002\uFF01\uFF1F\u2026]*(?:(?:[.!?\u2026]+["'”’»)\]]*(?:\s+(?![\p{Ll}])|$)|[\u3002\uFF01\uFF1F]+[」』”]*\s*|\n)|[.!?\u2026]+(?=\S)|[.!?\u2026]+\s+|$)/uy;
function pieceAt(s, text, at) {
  const r = s.by === 'grapheme' ? MARK : s.by === 'word' ? WORD : SENTENCE; if (s.by === 'sentence') {
    let to = at; for (;;) { r.lastIndex = to; const m = r.exec(text); if (!m || !m[0]) { to = text.length; break; } to += m[0].length; if (to >= text.length || /([\s\u3002\uFF01\uFF1F」』”])$/u.test(m[0]) && !/^\p{Ll}/u.test(text.slice(to))) break; } return to;
  }
  r.lastIndex = at; const m = r.exec(text); if (m && m[0]) return at + m[0].length; if (s.by === 'word') { MARK.lastIndex = at; const g = MARK.exec(text); if (g) return at + g[0].length; } return at + 1;
}
const pieceOf = (s, text, from, to) => { const segment = text.slice(from, to), out = { segment, index: from, input: text }; if (s.by === 'word') out.isWordLike = /[\p{L}\p{N}]/u.test(segment); return out; };
const Segments = { containing(at) { const { s, text } = keep.get(this); at = Math.trunc(Number(at)) || 0; if (at < 0 || at >= text.length) return undefined; let from = 0; for (;;) { const to = pieceAt(s, text, from); if (to > at) return pieceOf(s, text, from, to); from = to; } },
  [Symbol.iterator]() { const { s, text } = keep.get(this); let from = 0; const it = Object.create(Steps); keep.set(it, () => { if (from >= text.length) return { value: undefined, done: true }; const to = pieceAt(s, text, from), value = pieceOf(s, text, from, to); from = to; return { value, done: false }; }); return it; } };
const Steps = Object.create(Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())), { next: { value: function next() { return keep.get(this)(); }, writable: true, configurable: true }, [Symbol.toStringTag]: { value: 'Segmenter String Iterator', configurable: true } });
for (const k of ['containing', Symbol.iterator]) Object.defineProperty(Segments, k, { enumerable: false });
maker('Segmenter', 0, (l, options) => { const p = pick(l), o = open(options); choice(o, 'localeMatcher', ['lookup', 'best fit']); return { p, by: choice(o, 'granularity', ['grapheme', 'word', 'sentence'], 'grapheme') }; },
  { segment: (s, text) => { const me = Object.create(Segments); keep.set(me, { s, text: String(text) }); return me; }, resolvedOptions: s => ({ locale: s.p.tag, granularity: s.by }) });

// ----- languages by themselves -----
const splitTag = tag => { const [l, ...r] = bare(tag).split('-'); return { l, s: r.find(x => x.length === 4 && /^[A-Za-z]/.test(x)), r: r.find(x => /^([A-Z]{2}|\d{3})$/.test(x)), rest: r.filter(x => x.length > 4 || /^\d.{3}$/.test(x)) }; };
const joinTag = p => [p.l, p.s, p.r, ...p.rest].filter(Boolean).join('-');
const extra = tag => tag.slice(bare(tag).length);
const inMe = (tag, key) => { const m = new RegExp(`-u(?:-[a-z\\d]{2,8})*?-${key}((?:-[a-z\\d]{3,8})*)(?=-|$)`).exec(tag); return m ? m[1].slice(1) : undefined; };
const remade = (s, tag) => new Locale(tag);
const KEYS = { calendar: 'ca', collation: 'co', hourCycle: 'hc', caseFirst: 'kf', numeric: 'kn', numberingSystem: 'nu', firstDayOfWeek: 'fw' };
const Locale = maker('Locale', 1, (tag, options) => {
  if (typeof tag !== 'string' && (typeof tag !== 'object' || tag === null)) throw new TypeError('First argument to Intl.Locale constructor can\'t be empty or missing');
  tag = tidy(keep.get(tag)?.tag ?? tag); const o = loose(options), p = splitTag(tag);
  const part = (name, re, put) => { const v = choice(o, name); if (v === undefined) return; if (!re.test(v)) throw new RangeError('Incorrect locale information provided'); put(v); };
  part('language', /^([a-z]{2,3}|[a-z]{5,8})$/i, v => p.l = v.toLowerCase()); part('script', /^[a-z]{4}$/i, v => p.s = v[0].toUpperCase() + v.slice(1).toLowerCase()); part('region', /^([a-z]{2}|\d{3})$/i, v => p.r = v.toUpperCase());
  const keys = {}; for (const k in KEYS) { let v = k === 'numeric' ? o.numeric === undefined ? undefined : String(Boolean(o.numeric)) : choice(o, k, { hourCycle: ['h11', 'h12', 'h23', 'h24'], caseFirst: ['upper', 'lower', 'false'] }[k]); if (k === 'firstDayOfWeek' && /^[0-7]$/.test(v)) v = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'][v]; if (v !== undefined) { if (!/^[a-z\d]{3,8}(-[a-z\d]{3,8})*$/i.test(v)) throw new RangeError('Incorrect locale information provided'); keys[KEYS[k]] = v.toLowerCase(); } }
  let more = extra(tag); for (const k in keys) { const at = new RegExp(`(-u(?:-[a-z\\d]{2,8})*?)-${k}(?:-[a-z\\d]{3,8})*(?=-|$)`); const text = `-${k}${keys[k] === 'true' ? '' : '-' + keys[k]}`; more = at.test(more) ? more.replace(at, '$1' + text) : /-u-/.test(more) ? more.replace(/(-u(?:-[a-z\d]{2,8})+)/, '$1' + text) : text.replace(/^/, '-u') + more; }
  return { tag: tidy(joinTag(p) + more) };
}, {
  toString: s => s.tag,
  maximize: s => { const p = splitTag(s.tag), full = likely(p); return remade(s, joinTag({ ...full, rest: p.rest }) + extra(s.tag)); },
  minimize: s => { const p = splitTag(s.tag), full = likely(p), same = q => { const f = likely(q); return f.l === full.l && f.s === full.s && f.r === full.r; }; const least = [{ l: full.l }, { l: full.l, r: full.r }, { l: full.l, s: full.s }, full].find(q => same({ ...q, rest: [] })); return remade(s, joinTag({ ...least, rest: p.rest }) + extra(s.tag)); },
  getCalendars: s => [inMe(s.tag, 'ca') ?? (splitTag(s.tag).l === 'th' ? 'buddhist' : 'gregory')], getCollations: s => [inMe(s.tag, 'co') ?? 'emoji', 'eor'].slice(0, inMe(s.tag, 'co') ? 1 : 2), getHourCycles: s => [inMe(s.tag, 'hc') ?? known(near(s.tag) ?? 'en').d.hc],
  getNumberingSystems: s => [inMe(s.tag, 'nu') ?? known(near(s.tag) ?? 'en').n.nu ?? 'latn'], getTextInfo: s => textInfo(s), getWeekInfo: s => weekInfo(s), getTimeZones: s => { const r = splitTag(s.tag).r; return r ? r === 'NO' ? [LOCAL] : [] : undefined; },
}, {
  baseName: s => bare(s.tag), language: s => splitTag(s.tag).l, script: s => splitTag(s.tag).s, region: s => splitTag(s.tag).r, variants: s => splitTag(s.tag).rest.join('-') || undefined,
  calendar: s => inMe(s.tag, 'ca'), collation: s => inMe(s.tag, 'co'), hourCycle: s => inMe(s.tag, 'hc'), caseFirst: s => inMe(s.tag, 'kf'), numeric: s => { const v = inMe(s.tag, 'kn'); return v !== undefined && v !== 'false'; }, numberingSystem: s => inMe(s.tag, 'nu'), firstDayOfWeek: s => inMe(s.tag, 'fw'),
  textInfo: s => textInfo(s), weekInfo: s => weekInfo(s),
});
const textInfo = s => ({ direction: /^(ar|he|fa|ur|ps|yi|sd|ug|dv|ckb)$/.test(splitTag(s.tag).l) || /^(Arab|Hebr)$/.test(splitTag(s.tag).s) ? 'rtl' : 'ltr' });
function weekInfo(s) {
  const r = likely(splitTag(s.tag)).r ?? '001', own = inMe(s.tag, 'fw'), day = { mon: 1, tue: 2, wed: 3, thu: 4, fri: 5, sat: 6, sun: 7 }[own];
  const firstDay = day ?? (' AE AF BH DJ DZ EG IQ IR JO KW LY OM QA SD SY '.includes(` ${r} `) ? 6 : r === 'MV' ? 5 : ' AG AS BD BR BS BT BW BZ CA CO DM DO ET GT GU HK HN ID IL IN JM JP KE KH KR LA MH MM MO MT MX MZ NI NP PA PE PH PK PR PY SA SG SV TH TT TW UM US VE VI WS YE ZA ZW '.includes(` ${r} `) ? 7 : 1);
  return { firstDay, weekend: ' AE BH DZ EG IL IQ JO KW LY OM QA SA SD SY YE '.includes(` ${r} `) && r !== 'AE' ? [5, 6] : r === 'IR' ? [5] : r === 'AF' ? [4, 5] : r === 'IN' ? [7] : [6, 7] };
}
function likely(p) {
  const hit = (own(all.likely, [p.l, p.r].filter(Boolean).join('-')) ?? own(all.likely, p.l)) || (p.l === 'und' ? 'en-Latn-US' : ''), f = hit ? splitTag(hit) : p;
  if (p.l === 'zh' && p.s === 'Hant') return { l: 'zh', s: 'Hant', r: p.r ?? 'TW' }; if (p.l === 'zh' && !p.s && /^(TW|HK|MO)$/.test(p.r)) return { l: 'zh', s: 'Hant', r: p.r };
  return { l: p.l === 'und' ? f.l : p.l, s: p.s ?? f.s, r: p.r ?? f.r };
}

// ----- how long things last -----
const LASTS = ['years', 'months', 'weeks', 'days', 'hours', 'minutes', 'seconds', 'milliseconds', 'microseconds', 'nanoseconds'];
function lastingParts(s, d) {
  if (typeof d === 'string') d = lastingIn(d); if (typeof d !== 'object' || d === null) throw new TypeError('Invalid duration');
  const v = {}; let any = false, sign = 0; for (const k of LASTS) { if (d[k] === undefined) { v[k] = 0; continue; } const n = Number(d[k]); any = true; if (!Number.isInteger(n)) throw new RangeError(`Invalid duration value for ${k}`); v[k] = n; if (n) { if (sign && Math.sign(n) !== sign) throw new RangeError('Invalid duration: mixed signs'); sign = Math.sign(n); } } if (!any) throw new TypeError('Invalid duration');
  s.colon = /\{[hH]\}([^{])\{i\}/.exec(s.it.d.t['0nms'])?.[1] ?? ':'; const groups = []; let minus = sign < 0, clock = false;
  for (let n = 0; n < LASTS.length; n++) {
    const unit = LASTS[n], how = s.o[unit], next = LASTS[n + 1]; let value = v[unit], options = { signDisplay: minus ? 'auto' : 'never' }, whole = false;
    if (n >= 6 && n < 9 && s.o[next] === 'fractional') { const rest = LASTS.slice(n + 1).reduce((t, k, i) => t + v[k] / 10 ** (3 * (i + 1)), 0); value = String(v[unit] + rest); options = { ...options, maximumFractionDigits: s.fraction ?? 9, minimumFractionDigits: s.fraction ?? 0, roundingMode: 'trunc' }; whole = true; }
    const show = s.o[unit + 'Display'] === 'always' || Number(value) !== 0 || unit === 'minutes' && clock && (s.o.secondsDisplay === 'always' || v.seconds || v.milliseconds || v.microseconds || v.nanoseconds);
    if (show) {
      if (minus && Number(value) === 0) value = -0;
      const numeric = how === 'numeric' || how === '2-digit'; if (how === '2-digit' || numeric && clock) options.minimumIntegerDigits = 2;
      if (!numeric) Object.assign(options, { style: 'unit', unit: unit.slice(0, -1), unitDisplay: how }); else options.useGrouping = false;
      const parts = numberParts(numberMaker(s.p.tag, { __proto__: null, ...options, numberingSystem: s.nu }), numberIn(value)).map(p => ({ ...p, unit: unit.slice(0, -1) })); minus = false;
      if (numeric && clock) groups.at(-1).push({ type: 'literal', value: s.colon }, ...parts); else groups.push(parts); clock = numeric && n >= 4 && n < 7;
    }
    if (whole) break;
  }
  const style = s.style === 'digital' ? 'short' : s.style, q = listParts({ p: s.p, it: s.it, type: 'unit', style }, groups.map(joined)); let at = 0; return q.flatMap(p => p.type === 'element' ? groups[at++] : [p]);
}
function lastingIn(text) { const m = /^([-+]?)P(?:(\d+)Y)?(?:(\d+)M)?(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/i.exec(text); if (!m) throw new RangeError(`Invalid duration: ${text}`); const o = {}; ['years', 'months', 'weeks', 'days', 'hours', 'minutes', 'seconds'].forEach((k, n) => { if (m[n + 2]) o[k] = (m[1] === '-' ? -1 : 1) * m[n + 2]; }); return o; }
maker('DurationFormat', 0, (l, options) => {
  const p = pick(l), o = open(options); choice(o, 'localeMatcher', ['lookup', 'best fit']); const s = { p, it: known(p.name), nu: numbering(p, o), style: choice(o, 'style', ['long', 'short', 'narrow', 'digital'], 'short'), o: {} }; let before = '';
  LASTS.forEach((unit, n) => {
    const among = n < 4 ? ['long', 'short', 'narrow'] : n < 7 ? ['long', 'short', 'narrow', 'numeric', '2-digit'] : ['long', 'short', 'narrow', 'numeric']; let how = choice(o, unit, among), usual = 'always'; const after = ['numeric', '2-digit', 'fractional'].includes(before);
    if (how === undefined) { if (s.style === 'digital') { if (n < 4 || n > 6) usual = 'auto'; how = n < 4 ? 'short' : 'numeric'; } else { usual = 'auto'; how = after ? 'numeric' : s.style; if (after && (unit === 'minutes' || unit === 'seconds')) usual = 'always'; } }
    if (how === 'numeric' && n >= 7) { how = 'fractional'; usual = 'auto'; }
    const show = choice(o, unit + 'Display', ['auto', 'always'], usual); if (after) { if (!['numeric', '2-digit', 'fractional'].includes(how)) throw new RangeError(`Invalid option ${unit}`); if ((unit === 'minutes' || unit === 'seconds') && before !== 'fractional') how = '2-digit'; }
    s.o[unit] = how; s.o[unit + 'Display'] = show; if (n >= 4) before = how;
  }); s.fraction = number(o, 'fractionalDigits', 0, 9); return s;
}, { format: (s, d) => joined(lastingParts(s, d)), formatToParts: (s, d) => lastingParts(s, d), resolvedOptions: s => { const o = { locale: s.p.tag, numberingSystem: s.nu, style: s.style }; for (const u of LASTS) { o[u] = s.o[u] === 'fractional' ? 'numeric' : s.o[u]; o[u + 'Display'] = s.o[u + 'Display']; } if (s.fraction !== undefined) o.fractionalDigits = s.fraction; return o; } });

for (const [name, f] of Object.entries({ getCanonicalLocales: l => listOf(l), supportedValuesOf: k => { k = `${k}`; if (k === 'timeZone') return Object.keys(all.zones); if (!has(all.sup, k)) throw new RangeError(`Invalid key : ${k}`); return all.sup[k].split(' '); } })) {
  const m = { [name](v) { return f(v); } }[name]; Object.defineProperty(Intl, name, { value: m, writable: true, configurable: true });
}
// What is asked for over and over is made once.
const seen = new Map(), once = (kind, l, o, make) => { if (o !== undefined || l !== undefined && typeof l !== 'string') return make(); const key = kind + l; let s = seen.get(key); if (!s) { if (seen.size > 40) seen.clear(); seen.set(key, s = make()); } return s; };
return { Intl,
  number: (v, l, o) => joined(numberParts(once('n', l, o, () => numberMaker(l, o)), numberIn(v))),
  date: (t, l, o, need, or) => { const s = once(or, l, o, () => dateMaker(l, o, need, or)); return t !== t ? 'Invalid Date' : joined(dateParts(s, t)); },
  compare: (a, b, l, o) => order(a, b, once('c', l, o, () => collate(l, o)).flags) };
})
