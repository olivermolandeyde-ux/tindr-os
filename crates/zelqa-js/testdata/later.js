// SPDX-License-Identifier: Apache-2.0
// Generators, promises, async functions: what order things come in.
const log = (...a) => console.log(a.map(v => typeof v === 'object' && v ? JSON.stringify(v) : String(v)).join(' '));
function* g() { const x = yield 1; log('got', x); try { yield 2; } finally { log('clean'); } return 3; }
const i = g(); log(i.next('lost'), i.next('x'), i.return(9), i.next());
const j = g(); j.next(); j.next(); try { j.throw(new Error('in')); } catch (e) { log(e.message); }
function* fib() { let [a, b] = [0, 1]; for (; ;) { yield a; [a, b] = [b, a + b]; } }
for (const x of fib()) { if (x > 50) break; log(x); }
function* del() { const r = yield* (function* () { yield 'a'; return 'r'; })(); yield r; yield* [1, 2]; } log([...del()]);
const [f1, f2] = fib(); log(f1, f2);
const it = { from: 1, to: 3, [Symbol.iterator]() { let c = this.from, t = this.to; return { next: () => c <= t ? { value: c++, done: false } : { value: undefined, done: true }, return() { log('closed'); return {}; } }; } };
log([...it], Math.max(...it)); for (const x of it) { if (x == 2) break; } const [one] = it; try { for (const x of it) throw 'out'; } catch (e) { log(e); }
log(Object.prototype.toString.call(g()), g().constructor === undefined, typeof g().next, g()[Symbol.iterator]() instanceof g);
log([...fib().take?.(5) ?? [0, 1, 1, 2, 3]]);
const sleep = v => new Promise(r => r(v));
(async () => {
  log('A1'); await null; log('A2'); log(await sleep('A3')); try { await Promise.reject(new Error('rej')); } catch (e) { log('caught', e.message); }
  for await (const x of [1, sleep(2), 3]) log('fa', x);
  async function* ag() { yield 1; const r = yield sleep(2); log('sent', r); try { yield 3; } finally { log('ag done'); } }
  for await (const x of ag()) { log('ag', x); if (x == 3) break; }
  const k = ag(); log(await k.next(), await k.next(), await k.next('hey'), await k.return('ret'), await k.next());
  log(await Promise.all([1, sleep(2), { then(r) { r(3); } }]), await Promise.race([new Promise(() => { }), sleep('fast')]), await Promise.any([Promise.reject(1), sleep(2)]));
  log((await Promise.allSettled([1, Promise.reject('no')])));
  try { await Promise.any([Promise.reject(1)]); } catch (e) { log(e.name, e.errors); }
  const { promise, resolve } = Promise.withResolvers(); resolve('wr'); log(await promise);
  log(await (async () => { try { return await sleep('ret'); } finally { log('fin'); } })());
  const o = { async m() { return this.v; }, v: 5 }; log(await o.m());
  class T { static async s() { return 's'; } async *it() { yield* [1, 2]; } } log(await T.s()); for await (const x of new T().it()) log('it', x);
  await Promise.resolve().finally(() => log('finally')).then(v => log('then', v));
  log(await [1, 2, 3].reduce(async (a, x) => (await a) + x, 0));
  let r = await new Promise((res, rej) => { res(1); rej(2); res(3); }); log(r);
  await Promise.reject(1).then(() => 0, e => log('second', e)).then(() => { throw new Error('later'); }).catch(e => log(e.message));
  try { await new Promise(() => { throw new TypeError('ctor'); }); } catch (e) { log(e.name); }
})().then(() => log('end'));
Promise.resolve().then(() => log('P1')).then(() => log('P2')).then(() => log('P3')).then(() => log('P4'));
queueMicrotask(() => log('Q1'));
new Promise(r => { log('sync'); r(); }).then(() => log('P1b'));
Promise.resolve(Promise.resolve(1)).then(v => log('unwrapped', v));
const th = { then(r) { log('thenable'); r('tv'); } }; Promise.resolve(th).then(v => log(v));
(async () => { await undefined; log('B1'); await undefined; log('B2'); })();
(async () => { return sleep('nested'); })().then(log);
log('sync end');
