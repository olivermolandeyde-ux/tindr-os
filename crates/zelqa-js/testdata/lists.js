// SPDX-License-Identifier: Apache-2.0
// Arrays, maps, sets and typed arrays.
const log = (...a) => console.log(a.map(v => typeof v === 'object' && v ? JSON.stringify(v) : String(v)).join(' '));
const a = [3, 1, 2]; log(a.push(5, 4), a.pop(), a.shift(), a.unshift(9, 8), a, a.length);
log(a.slice(1), a.slice(-2), a.slice(1, -1), a.splice(1, 2, 'x', 'y', 'z'), a, a.splice(-1), a.splice(1), a);
log([1, [2, [3, [4]]]].flat(), [1, [2, [3, [4]]]].flat(Infinity), [1, 2].flatMap(x => [x, x * 2]), [1, 2, 3].concat(4, [5, [6]]));
log([1, 2, 3].indexOf(2), [NaN].indexOf(NaN), [NaN].includes(NaN), [1, 2, 1].lastIndexOf(1), [1, 2, 3].at(-1), [1, 2, 3].find(x => x > 1), [1, 2, 3].findIndex(x => x > 5), [1, 2, 3].findLast(x => x < 3), [1, 2, 3].findLastIndex(x => x < 3));
log([10, 9, 1, 100].sort(), [10, 9, 1, 100].sort((a, b) => a - b), ['b', undefined, 'a', 'C'].sort(), [3, 2, 1].toSorted(), [1, 2].toReversed(), [1, 2, 3].with(1, 9), [1, 2, 3].toSpliced(1, 1, 'q'));
const st = Array.from({ length: 200 }, (_, i) => ({ k: i % 7, i })); st.sort((a, b) => a.k - b.k); log(st.every((v, i) => !i || st[i - 1].k < v.k || (st[i - 1].k === v.k && st[i - 1].i < v.i)));
log([1, 2, 3].reduce((a, b) => a + b), [1, 2, 3].reduce((a, b) => a + b, 10), ['a', 'b'].reduceRight((a, b) => a + b), [1, 2].some(x => x > 1), [1, 2].every(x => x > 1), [].every(x => 0));
log(Array(3).fill(0), new Array(2, 3), Array.of(7), Array.from('abc'), Array.from({ length: 2 }, (_, i) => i * 2), Array.from(new Set([1, 1, 2])), Array.isArray([]), Array.from(new Map([[1, 2]])));
const h = [1, , 3]; log(h.length, 1 in h, h, h.map(x => x * 2), Object.keys(h), h.join('-')); h.forEach(x => log(x)); h.length = 1; log(h); h[5] = 1; log(h.length); h.length = 0; log(h);
log([1, 2, 3, 4, 5].copyWithin(0, 3), [1, 2, 3].reverse(), [..."ab"].entries().next(), [...[7, 8].entries()], [...[7, 8].keys()], [1, [2, 3]].toString(), String([null, undefined, 1]), [[]] + '');
try { [].reduce((a, b) => a); } catch (e) { log(e.name, e.message); } try { new Array(-1); } catch (e) { log(e.name, e.message); }
const al = { length: 2, 0: 'a', 1: 'b' }; log(Array.prototype.map.call(al, x => x + x), Array.prototype.push.call(al, 'c'), al);
const ar = [1, 2, 3]; ar.extra = 'e'; log(Object.keys(ar), ar.length); for (const i in ar) log(i); ar['1'] = 9; log(ar[1], ar['01']); delete ar[0]; log(ar, 0 in ar);
const m = new Map([['a', 1], [NaN, 2], [0, 3]]); m.set({}, 4).set('a', 5); log(m.size, m.get('a'), m.get(NaN), m.get(-0), m.has('b'), m.delete('a'), m.delete('a'), [...m.keys()].length, [...m.values()], m.size);
const ord = new Map(); for (let i = 0; i < 100; i++) ord.set(i, i); for (let i = 0; i < 100; i += 2) ord.delete(i); ord.set(0, 'back'); log([...ord].slice(-2), ord.size); let sum = 0; ord.forEach((v, k) => { sum += k; if (k < 10) ord.delete(k + 2); }); log(sum, ord.size);
const mm = new Map([[1, 1]]); let n = 0; for (const [k] of mm) { if (n++ < 5) { mm.delete(k); mm.set(k + 1, 1); } } log([...mm]);
const s = new Set([1, 2, 2, '2']); s.add(1).add(3); log(s.size, [...s], s.has('2'), [...s.entries()][0]); s.clear(); log(s.size);
log([...new Set([1, 2, 3]).union(new Set([4]))], [...new Set([1, 2, 3]).intersection(new Set([2, 9]))], [...new Set([1, 2]).difference(new Set([2]))], new Set([1]).isSubsetOf(new Set([1, 2])));
const wm = new WeakMap(), key = {}; wm.set(key, 1); log(wm.get(key), wm.has({}), wm.delete(key), wm.has(key), new WeakSet([key]).has(key), new WeakRef(key).deref() === key);
log(Map.groupBy([1, 2, 3], x => x % 2).get(1), Object.fromEntries(new Map([['x', 1]])), new Map([[1, { a: 1 }]]).get(1).a);
const u8 = new Uint8Array([1, 2, 300, -1]); log([...u8], u8.length, u8.byteLength, new Uint8ClampedArray([300, -5, 1.5, 2.5])[2], Array.from(new Int16Array(u8.buffer)), Object.keys(u8));
const f32 = new Float32Array(2); f32[0] = 1.1; f32[5] = 3; log(f32[0], f32[5], f32.length, new Float64Array([1, 2]).map(x => x / 4).join());
const dv = new DataView(new ArrayBuffer(16)); dv.setInt32(0, -2); dv.setFloat64(8, Math.PI, true); log(dv.getUint8(3), dv.getInt32(0), dv.getUint32(0, true), dv.getFloat64(8, true), dv.getInt16(2));
log(u8.subarray(1, 3).length, [...u8.slice(1, 3)], u8.indexOf(2), [...u8].sort(), [...new Uint8Array([3, 1, 2]).sort()], Object.prototype.toString.call(u8), new BigInt64Array([5n, -1n])[1], Uint8Array.from([1, 2]).BYTES_PER_ELEMENT, ArrayBuffer.isView(u8)); u8.set([9, 8], 1); log([...u8], u8.toString());
for (const x of new Uint16Array([5, 6])) log(x);
log([3, 2, 1].map(String), ['1', '2', '3'].map(Number), ['1', '2', '3'].map(parseInt), [0, 1, '', 'a', null].filter(Boolean));
log([1, 2, 3, 4].values().constructor === undefined, typeof [][Symbol.iterator], [][Symbol.iterator] === [].values, [1, 2, 3].join(), [, 1].findIndex(x => x === undefined), [5, 1, 4].sort((a, b) => b > a ? 1 : -1));
const big = []; for (let i = 0; i < 1e5; i++) big.push(i); log(big.length, big.reduce((a, b) => a + b), big.filter(x => x % 1000 == 0).length, Math.max.apply(null, big.slice(0, 5000)));
