// SPDX-License-Identifier: Apache-2.0
// `with`, as templates of old make use of it.
const log = (...a) => console.log(a.join(' '));
var x = 'page', o = { x: 'in', f() { return this === o; }, u: undefined };
with (o) { log(x, f(), typeof u, typeof nope, u); x = 'set'; var y = x; x += '!'; }
log(x, o.x, y);
function t(data) { let own = 1; with (data) { const inner = 2; return [own, inner, (() => a + own)(), [1, 2].map(function (i) { return b + i + (typeof c); })].join(); } }
log(t({ a: 5, b: 'B' }), t({ a: 5, b: 'B', own: 9, inner: 7 }));
with ({ n: 1 }) with ({ m: 2 }) { log(n + m); n = 5; m = 6; log(n + m); }
with ([1, 2]) log(length, typeof keys, join('-'));
const tpl = new Function('obj', "var p=[];with(obj){p.push('<b>',name,'</b>');for(var i=0;i<list.length;i++){p.push(list[i]);}}return p.join('');");
log(tpl({ name: 'æ', list: [1, 2] }));
try { with (null) { } } catch (e) { log(e.name); }
try { new Function('"use strict"; with (a) {}'); } catch (e) { log(e.name); }
label: with ({ a: 1 }) { for (; ;) break label; }
log((function () { with ({ q: 1 }) { try { return q; } finally { q = 2; } } })());
