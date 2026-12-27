// SPDX-License-Identifier: Apache-2.0
// Objects, classes, functions, destructuring.
const log = (...a) => console.log(a.map(v => typeof v === 'object' && v ? JSON.stringify(v) : String(v)).join(' '));
const o = { a: 1, 'b c': 2, 3: 4, [`d${1}`]: 5, get g() { return this.a + 1; }, set g(v) { this.a = v; }, m() { return super.toString === Object.prototype.toString; } };
o.g = 10; log(o.g, o.a, o['b c'], o[3], o.d1, o.m(), Object.keys(o));
log(Object.entries({ x: 1, y: 2 }), Object.values({ x: 1 }), Object.fromEntries([['a', 1], ['b', 2]]));
log(Object.assign({}, { a: 1 }, null, { b: 2 }), { ...o }.g, { ...'ab' }, { ...[1, 2] }, { ...null });
const { a, b: { c = 5, ...rest } = {}, ...others } = { a: 1, b: { d: 2, e: 3 }, f: 4, g: 5 }; log(a, c, rest, others);
const [p, , q = 9, ...r] = [1, 2, undefined, 4, 5]; log(p, q, r);
let t1, t2; ({ x: t1, y: [t2] } = { x: 1, y: [2] }); log(t1, t2);
const obj = {}; [obj.a, obj['b']] = [1, 2]; ({ q: obj.c = 7 } = {}); log(obj);
class A { static s = 1; static #ps = 2; #p = 3; x = this.#p + 1; ['comp' + 1] = 5;
  constructor(y) { this.y = y; } get p() { return this.#p; } set p(v) { this.#p = v; } #m() { return 'pm' + this.#p; } m() { return this.#m(); }
  static f() { return this.s + A.#ps; } static { this.block = 'ran'; } has(o) { return #p in o; } toString() { return 'A!'; } *gen() { yield 1; } async as() { return 1; } }
const i = new A(7); i.p = 8; log(i.x, i.y, i.p, i.m(), A.f(), A.block, i.has(i), i.has({}), `${i}`, i.comp1, Object.keys(i), A.name, A.length);
class B extends A { constructor() { super(1); this.z = super.m(); } m() { return 'B' + super.m(); } static f() { return super.f() * 2; } get p() { return 'bp'; } }
const b = new B(); log(b.z, b.m(), B.f(), b.p, b instanceof A, Object.getPrototypeOf(B) === A, B.s, b.constructor.name);
class C extends B { } log(new C().m(), new C() instanceof A);
class D extends Array { sum() { return this.reduce((a, b) => a + b, 0); } } const d = D.from([1, 2, 3]); log(d.sum(), d.length, d instanceof D, d.map(x => x * 2).sum(), d.filter(x => x > 1) instanceof D);
class E extends Error { constructor(m) { super(m); this.name = 'E'; } } try { throw new E('bad'); } catch (e) { log(e.message, e.name, String(e), e instanceof E, e instanceof Error, typeof e.stack); }
log(new Error('x', { cause: 5 }).cause, new AggregateError([1, 2], 'm').errors, Error('no new').message);
try { class F extends A { constructor() { this.x = 1; } } new F(); } catch (e) { log(e.name); }
try { A(); } catch (e) { log(e.name, e.message); }
function Old(x) { if (!new.target) return new Old(x); this.x = x; } Old.prototype.get = function () { return this.x; }; log(Old(5).get(), new Old(6).get(), Old.prototype.constructor === Old);
function Par() { } Par.prototype.hi = () => 'hi'; function Chi() { Par.call(this); } Chi.prototype = Object.create(Par.prototype, { constructor: { value: Chi, enumerable: false } }); log(new Chi().hi(), new Chi().constructor === Chi, new Chi());
log((function () { return arguments.length + arguments[1]; })(1, 2, 3), (function (a) { arguments[1] = 9; return a; })(1), (function (a) { 'use strict'; arguments[0] = 9; return a; })(1));
const bound = function (a, b) { return [this.v, a, b]; }.bind({ v: 1 }, 2); log(bound(3), bound.length, bound.name);
log(Math.max.apply(null, [1, 2, 3]), Array.prototype.slice.call({ 0: 'a', 1: 'b', length: 2 }), (function () { }).call.name);
const dp = {}; Object.defineProperty(dp, 'h', { value: 1, enumerable: false, configurable: true }); Object.defineProperty(dp, 'g', { get: () => 5, enumerable: true });
log(Object.keys(dp), dp.h, dp.g, Object.getOwnPropertyDescriptor(dp, 'h'), Object.getOwnPropertyNames(dp), dp.propertyIsEnumerable('h'), dp.hasOwnProperty('h'), Object.hasOwn(dp, 'q'));
dp.h = 2; log(dp.h); try { (() => { 'use strict'; dp.h = 2; })(); } catch (e) { log(e.name, e.message); }
const fr = Object.freeze({ a: 1, n: { b: 1 } }); fr.a = 2; fr.n.b = 2; delete fr.a; fr.z = 1; log(fr, Object.isFrozen(fr), Object.isSealed(fr), Object.isExtensible(fr));
const se = Object.seal({ a: 1 }); se.a = 2; se.b = 3; delete se.a; log(se);
log(Object.getPrototypeOf(Object.create(null)), Object.create({ inh: 1 }).inh, 'toString' in {}, { __proto__: { z: 1 } }.z);
for (const k in Object.create({ inh: 1 }, { own: { value: 1, enumerable: true } })) log(k);
const order = { z: 1, 10: 1, a: 1, 2: 1, [Symbol('s')]: 1 }; delete order.z; order.z = 2; log(Object.keys(order), Reflect.ownKeys(order).length);
const s = Symbol('d'); log(s.description, s.toString(), Symbol.for('x') === Symbol.for('x'), Symbol.keyFor(Symbol.for('x')), { [s]: 1 }[s]);
log({ [Symbol.toPrimitive](h) { return h; } } + '', +{ valueOf() { return 4; } }, `${{ toString() { return 'ts'; } }}`, { valueOf() { return 1; }, toString() { return 'x'; } } + 1);
log(Object.prototype.toString.call([]), Object.prototype.toString.call(null), Object.prototype.toString.call(new Date()), Object.prototype.toString.call(/a/), Object.prototype.toString.call(() => { }), Object.prototype.toString.call({ [Symbol.toStringTag]: 'Me' }), Object.prototype.toString.call(1), Object.prototype.toString.call(function () { return arguments; }()));
const prox = new Proxy({ a: 1 }, { get: (t, k) => k in t ? t[k] : 'no ' + String(k), has: (t, k) => k === 'yes', set(t, k, v) { t[k] = v * 2; return true; }, deleteProperty(t, k) { t.deleted = k; return true; }, ownKeys: () => ['a', 'zz'], getOwnPropertyDescriptor: () => ({ value: 1, enumerable: true, configurable: true }) });
prox.b = 4; delete prox.q; log(prox.a, prox.b, prox.c, 'yes' in prox, 'a' in prox, prox.deleted, Object.keys(prox));
const pf = new Proxy(function () { }, { apply: (t, th, a) => a.length, construct: (t, a) => ({ made: a }) }); log(pf(1, 2), new pf(3).made);
log(Reflect.has({ a: 1 }, 'a'), Reflect.apply(Math.max, null, [1, 2]), Reflect.construct(Date, [0]).getTime(), Reflect.getPrototypeOf([]) === Array.prototype, Reflect.set({}, 'a', 1), Reflect.defineProperty({}, 'a', { value: 1 }));
log((x => x).name, (function foo() { }).name, o.m.name, Object.getOwnPropertyDescriptor(o, 'g').get.name, (class Q { }).name, ((a, b = 1, c) => { }).length);
log(o?.['a'], o.nope?.(), o.m?.(), delete o?.a, o.a);
var self = { n: 1, f() { return [1].map(() => this.n); }, g: function () { return (() => arguments[0])(); } }; log(self.f(), self.g(4));
const cnt = (() => { let c = 0; return { inc: () => ++c, get c() { return c; } }; })(); cnt.inc(); cnt.inc(); log(cnt.c);
const fact = function f(n) { return n < 2 ? 1 : n * f(n - 1); }; log(fact(10), fact(20), fact(25));
log(Object.groupBy([1, 2, 3], x => x % 2 ? 'odd' : 'even'), Object.is(NaN, NaN), Object(1) instanceof Number, new String('ab').length, new String('ab')[1], typeof Object('a'));
o.__defineGetter__?.('dg', () => 1); log(o.dg, o.__lookupGetter__?.('dg')());
log([1, 2, 3].constructor === Array, (5).constructor === Number, 'a'.constructor.name, ({}).constructor.name);
log(isNaN('a'), isFinite('5'), encodeURIComponent('æ /?&=å'), decodeURIComponent('%C3%A6%20x'), encodeURI('http://a.b/æ ?q=1&r#h'), decodeURI('%2Fa%C3%A6'), escape('æ a'), unescape('%E6%20a'));
try { decodeURIComponent('%'); } catch (e) { log(e.name, e.message); }
log(new Function('a', 'b', 'return a*b')(3, 4), Function('return 5')(), (0, eval)('1+1'), eval('var ev = 3; ev * 2'));
