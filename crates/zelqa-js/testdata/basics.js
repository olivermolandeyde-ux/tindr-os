// SPDX-License-Identifier: Apache-2.0
// Values, operators and control flow.
const log = (...a) => console.log(a.map(String).join(' '));
log(1 + 2, '1' + 2, 1 + '2', 1 + null, 1 + undefined, [] + {}, [] + [], [1, 2] + 3, true + true);
log(5 % 3, -5 % 3, 5 % -3, 5.5 % 2, 2 ** 10, 2 ** -1, (-8) ** (1 / 3), 7 / 2, 1 / 0, -1 / 0, 0 / 0);
log(1 / -0, Object.is(-0, 0), -0 === 0, NaN === NaN, NaN !== NaN);
log(5 & 3, 5 | 3, 5 ^ 3, ~5, 1 << 31, -1 >> 1, -1 >>> 1, -1 >>> 0, 1 << 33, 4294967296 | 0, 2147483648 | 0);
log(null == undefined, null == 0, null >= 0, '' == 0, '0' == false, [] == false, [1] == 1, NaN == NaN, '1' === 1);
log('b' > 'a', 'B' > 'a', '10' < '9', 10 < 9, '10' < 9, 'a' < 1, undefined < 1);
log(typeof 1, typeof 'a', typeof undefined, typeof null, typeof {}, typeof [], typeof (() => 1), typeof Symbol(), typeof 1n, typeof nope);
log(!'' , !!'a', !0, !NaN, !!{}, !![], !null);
log(null ?? 1, 0 ?? 1, 0 || 1, 0 && 1, 1 && 2, '' || 'x', undefined?.a, null?.a.b.c, ({ a: 1 })?.a, ({ a: null }).a?.b());
let i = 5; log(i++, i, ++i, i--, --i, -i, +'12', +'', +' 12 ', +'1x', +[], +{}, +null, +true, +undefined, - -3);
let a = 1; a += 2; a *= 5; a -= 3; a /= 4; a **= 3; a %= 5; log(a); a = 7; a <<= 2; a >>= 1; a |= 1; a &= 13; a ^= 6; a >>>= 1; log(a);
let u; u ??= 5; u ||= 6; u &&= 7; log(u);
log((1, 2, 3), void 0, 1 ? 2 : 3, 0 ? 2 : 0 ? 3 : 4);
// loops and labels
let out = [];
for (let i = 0; i < 5; i++) { if (i == 1) continue; if (i == 4) break; out.push(i); }
outer: for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) { if (j == 1) continue outer; if (i == 2) break outer; out.push(i + ':' + j); }
let k = 0; do { k++; } while (k < 3); out.push(k); while (k--) out.push(k);
for (const x in { a: 1, b: 2, 1: 3, 0: 4 }) out.push(x);
for (const x of 'æøå😀') out.push(x);
for (const [x, y] of [[1, 2], [3, 4]]) out.push(x + y);
for (var v of [1, 2]); out.push(v);
blk: { out.push('in'); break blk; }
log(out.join());
const fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); log(fs.map(f => f()));
const gs = []; for (var q = 0; q < 3; q++) gs.push(() => q); log(gs.map(f => f()));
const hs = []; for (let i = 0; i < 3; i++) { hs.push(() => i); i += 0; } log(hs.map(f => f()));
// switch
function sw(x) { let r = ''; switch (x) { case 1: r += 'one'; case 2: r += 'two'; break; default: r += 'def'; case 3: r += 'three'; } return r; }
log(sw(1), sw(2), sw(3), sw(4), sw('1'));
// try
function tr(n) { const o = []; try { o.push('t'); if (n) throw n; return o; } catch (e) { o.push('c' + e); return o; } finally { o.push('f'); } }
log(tr(0), tr(5));
function tf() { for (const x of [1, 2, 3]) { try { if (x == 2) continue; if (x == 3) return 'r' + x; } finally { out.push('fin' + x); } } }
out = []; log(tf(), out);
function over() { try { return 1; } finally { return 2; } } log(over());
function nest() { try { try { throw 1; } finally { out.push('a'); } } catch (e) { out.push('b' + e); } finally { out.push('c'); } }
out = []; nest(); log(out);
try { null.x; } catch (e) { log(e instanceof TypeError, e.name); }
try { nope; } catch (e) { log(e instanceof ReferenceError, e.message); }
try { let z = 1; z(); } catch (e) { log(e.message); }
try { tdz; let tdz = 1; } catch (e) { log(e.name, e.message); }
try { const c = 1; c = 2; } catch (e) { log(e.name, e.message); }
try { throw { a: 1 }; } catch ({ a }) { log(a); }
try { throw 1; } catch { log('no name'); }
// hoisting
log(typeof hoisted, hv, hoisted()); var hv = 1; function hoisted() { return 'up'; }
{ function inner() { return 'block'; } } log(inner());
log((function () { return typeof this; })(), (function () { 'use strict'; return typeof this; })());
log(eval === undefined, typeof globalThis, this === globalThis);
var glob = 5; log(globalThis.glob, 'glob' in globalThis);
log(0x1f, 0b101, 0o17, 1_000, .5, 5., 1e3, 1E-3, 0xFFn, 10n ** 20n, 7n / 2n, -7n % 3n, 1n < 2, 2n == 2, 1n + 2n);
log(`a${1 + 1}b${`c${3}`}d`, 'a\x41\u0042\u{1F600}\n'.length, 'li\
ne');
const tag = (s, ...v) => s.raw.join('|') + v.join(); log(tag`x${1}\n${2}y`);
if (true) ; else log('never');
var x1 = 1; { let x1 = 2; { let x1 = 3; log(x1); } log(x1); } log(x1);
log([..."abc"], [...[1, 2], ...[3]], Math.max(...[1, 5, 3]), { ...{ a: 1 }, b: 2 }.a);
log(delete { a: 1 }.a, 'a' in { a: 1 }, [] instanceof Array, [] instanceof Object);
a = 1
let b2 = 2
;[a, b2] = [b2, a]
log(a, b2)
log(((a, b) => a + b)(1, 2), (a => ({ a }))(3).a, (() => { })(), (async () => 1)() instanceof Promise);
log(new Date(0).getTime(), new (class { x = 5 })().x, new Array(3).length);
var get = 1, set = 2, of = 3, async = 4, let_ = 5; log(get + set + of + async);
log({ get: 1, set: 2, async: 3, if: 4, new: 5, class: 6 }.class, { get a() { return 7; } }.a);
log(((a = 1, b = a + 1, { c = 3 } = {}, [d = 4] = [], ...e) => [a, b, c, d, e.length])(undefined, 5, undefined, undefined, 1, 2));
log(/a/.test('cat') ? 1 / 2 / 1 : 0, 4 / 2 / 1);
