  // SPDX-License-Identifier: Apache-2.0
  // Ways to elements written as paths (XPath 1.0).
  {
  const XPathResult = function XPathResult() { throw new TypeError('Illegal constructor'); };
  const XPathEvaluator = function XPathEvaluator() { };
  const XPathExpression = function XPathExpression() { throw new TypeError('Illegal constructor'); };
  const resultKinds = ['ANY_TYPE', 'NUMBER_TYPE', 'STRING_TYPE', 'BOOLEAN_TYPE', 'UNORDERED_NODE_ITERATOR_TYPE', 'ORDERED_NODE_ITERATOR_TYPE', 'UNORDERED_NODE_SNAPSHOT_TYPE', 'ORDERED_NODE_SNAPSHOT_TYPE', 'ANY_UNORDERED_NODE_TYPE', 'FIRST_ORDERED_NODE_TYPE'];
  resultKinds.forEach((k, n) => { XPathResult[k] = n; Object.defineProperty(XPathResult.prototype, k, { value: n }); });
  const pathWrong = said => { throw new DOMException(`Failed to execute 'evaluate' on 'Document': The string '${said}' is not a valid XPath expression.`, 'SyntaxError'); };
  const axes = {
    child: n => n.kids ?? [...n.childNodes], self: n => [n], parent: n => { const p = upOf(n); return p ? [p] : []; },
    descendant: n => { const out = []; for (const c of n.childNodes ?? []) out.push(c, ...axes.descendant(c)); return out; },
    'descendant-or-self': n => [n, ...axes.descendant(n)],
    ancestor: n => { const out = []; for (let p = upOf(n); p; p = upOf(p)) out.push(p); return out; },
    'ancestor-or-self': n => [n, ...axes.ancestor(n)],
    'following-sibling': n => { const out = []; for (let s = n.nextSibling; s; s = s.nextSibling) out.push(s); return out; },
    'preceding-sibling': n => { const out = []; for (let s = n.previousSibling; s; s = s.previousSibling) out.push(s); return out; },
    following: n => axes['ancestor-or-self'](n).flatMap(a => axes['following-sibling'](a).flatMap(axes['descendant-or-self'])).sort(byPlace),
    preceding: n => axes['ancestor-or-self'](n).flatMap(a => axes['preceding-sibling'](a).flatMap(axes['descendant-or-self'])).sort(byPlace).reverse(),
    attribute: n => n.nodeType === 1 ? [...n.attributes] : [], namespace: () => [],
  };
  const upOf = n => n.nodeType === 2 ? n.ownerElement : n.parentNode;
  const byPlace = (a, b) => {
    if (a === b) return 0;
    const x = a.nodeType === 2 ? a.ownerElement : a, y = b.nodeType === 2 ? b.ownerElement : b;
    if (x === y) return a.nodeType !== 2 ? -1 : b.nodeType !== 2 ? 1 : [...x.attributes].indexOf(a) - [...x.attributes].indexOf(b);
    return x.compareDocumentPosition(y) & 4 ? -1 : 1;
  };
  // In the order they were come upon, until it matters which is first.
  const once = all => [...new Set(all)], inOrder = all => all.length > 1 ? [...all].sort(byPlace) : all;
  const wordsOf = n => n.nodeType === 2 ? n.value : n.nodeType === 9 ? n.documentElement?.textContent ?? '' : n.textContent ?? '';
  const asText = v => Array.isArray(v) ? v.length ? wordsOf(inOrder(v)[0]) : '' : String(v);
  const asNumber = v => { if (typeof v === 'number') return v; if (typeof v === 'boolean') return +v; const s = asText(v).trim(); return /^-?(\d+(\.\d*)?|\.\d+)$/.test(s) ? +s : NaN; };
  const asTrue = v => Array.isArray(v) ? v.length > 0 : !!v;
  const spaced = s => s.trim().replace(/[ \t\r\n]+/g, ' ');
  const pathCalls = {
    last: c => c.size, position: c => c.at, count: (c, a) => a.length,
    id: (c, a) => once((Array.isArray(a) ? a.map(wordsOf) : [asText(a)]).join(' ').split(/\s+/).map(i => i && document.getElementById(i)).filter(Boolean)),
    'local-name': (c, a = [c.node]) => a[0] ? a[0].localName ?? '' : '', name: (c, a = [c.node]) => a[0] ? a[0].nodeType === 2 ? a[0].name : a[0].nodeType === 1 ? a[0].localName : '' : '',
    'namespace-uri': (c, a = [c.node]) => a[0]?.namespaceURI ?? '', string: (c, a = [c.node]) => asText(a), concat: (c, ...a) => a.map(asText).join(''),
    'starts-with': (c, a, b) => asText(a).startsWith(asText(b)), contains: (c, a, b) => asText(a).includes(asText(b)),
    'substring-before': (c, a, b) => { const s = asText(a), i = s.indexOf(asText(b)); return i < 0 ? '' : s.slice(0, i); },
    'substring-after': (c, a, b) => { const s = asText(a), t = asText(b), i = s.indexOf(t); return i < 0 ? '' : s.slice(i + t.length); },
    substring: (c, a, from, long) => {
      const near = v => Math.floor(asNumber(v) + 0.5), s = near(from), e = long === undefined ? Infinity : s + near(long);
      return [...asText(a)].filter((_, i) => i + 1 >= s && i + 1 < e).join('');
    },
    'string-length': (c, a = [c.node]) => [...asText(a)].length, 'normalize-space': (c, a = [c.node]) => spaced(asText(a)),
    translate: (c, a, from, to) => { const f = [...asText(from)], t = [...asText(to)]; return [...asText(a)].map(x => { const i = f.indexOf(x); return i < 0 ? x : t[i] ?? ''; }).join(''); },
    boolean: (c, a) => asTrue(a), not: (c, a) => !asTrue(a), true: () => true, false: () => false,
    lang: (c, a) => { for (let n = c.node; n; n = upOf(n)) if (n.nodeType === 1 && n.hasAttribute('xml:lang')) { const l = n.getAttribute('xml:lang').toLowerCase(), w = asText(a).toLowerCase(); return l === w || l.startsWith(w + '-'); } return false; },
    number: (c, a = [c.node]) => asNumber(a), sum: (c, a) => a.reduce((s, n) => s + asNumber(wordsOf(n)), 0), floor: (c, a) => Math.floor(asNumber(a)), ceiling: (c, a) => Math.ceil(asNumber(a)), round: (c, a) => Math.floor(asNumber(a) + 0.5),
  };
  const compare = (op, a, b) => {
    const two = (x, y) => {
      if (op === '=' || op === '!=') {
        const same = typeof x === 'boolean' || typeof y === 'boolean' ? asTrue(x) === asTrue(y) : typeof x === 'number' || typeof y === 'number' ? asNumber(x) === asNumber(y) : x === y;
        return same === (op === '=');
      }
      [x, y] = [asNumber(x), asNumber(y)];
      return op === '<' ? x < y : op === '>' ? x > y : op === '<=' ? x <= y : x >= y;
    };
    const [A, B] = [Array.isArray(a), Array.isArray(b)];
    if (A && typeof b === 'boolean' || B && typeof a === 'boolean') return two(asTrue(a), asTrue(b));
    return (A ? a.map(wordsOf) : [a]).some(x => (B ? b.map(wordsOf) : [b]).some(y => two(x, y)));
  };
  // Read into a function of where it is asked from.
  const readPath = said => {
    const tokens = [];
    const each = /\s*(?:(\d+(?:\.\d*)?|\.\d+)|"([^"]*)"|'([^']*)'|(::|\/\/|\.\.|<=|>=|!=|[()[\]@,/|+\-=<>*$.])|([\p{L}_][\p{L}\p{N}_.\-]*(?::(?!:)(?:\*|[\p{L}_][\p{L}\p{N}_.\-]*))?))/uy;
    for (let at = 0; at < said.length;) {
      if (!said.slice(at).trim()) break;
      each.lastIndex = at;
      const m = each.exec(said);
      if (!m) pathWrong(said);
      at = each.lastIndex;
      const last = tokens.at(-1);
      // After something that has a value a name or a star is what is done with it.
      const does = last && !(last.op && !/^(\)|\]|\.|\.\.|star)$/.test(last.v));
      if (m[1] !== undefined) tokens.push({ num: +m[1] });
      else if (m[2] !== undefined || m[3] !== undefined) tokens.push({ str: m[2] ?? m[3] });
      else if (m[4]) tokens.push({ op: true, v: m[4] === '*' && !does ? 'star' : m[4] });
      else if (does && /^(and|or|div|mod)$/.test(m[5])) tokens.push({ op: true, v: m[5] });
      else tokens.push({ name: m[5] });
    }
    let i = 0;
    const is = v => tokens[i]?.op && tokens[i].v === v, take = v => is(v) && !!++i, need = v => take(v) || pathWrong(said);
    const sides = (ops, next, run) => () => {
      let a = next();
      for (;;) {
        const op = ops.find(is);
        if (!op) return a;
        i++;
        const x = a, b = next();
        a = c => run(op, x, b, c);
      }
    };
    const math = (op, a, b, c) => { const [x, y] = [asNumber(a(c)), asNumber(b(c))]; return op === '+' ? x + y : op === '-' ? x - y : op === '*' ? x * y : op === 'div' ? x / y : x % y; };
    const union = sides(['|'], () => path(), (_, a, b, c) => once([...a(c), ...b(c)]));
    const minus = () => { if (!take('-')) return union(); const a = minus(); return c => -asNumber(a(c)); };
    const either = sides(['or'], sides(['and'], sides(['=', '!='], sides(['<=', '>=', '<', '>'], sides(['+', '-'], sides(['*', 'div', 'mod'], minus, math), math), (op, a, b, c) => compare(op, a(c), b(c))), (op, a, b, c) => compare(op, a(c), b(c))), (_, a, b, c) => asTrue(a(c)) && asTrue(b(c))), (_, a, b, c) => asTrue(a(c)) || asTrue(b(c)));
    const asked = () => { const out = []; while (take('[')) { out.push(either()); need(']'); } return out; };
    const kept = (all, tests) => tests.reduce((all, t) => all.filter((node, n) => { const v = t({ node, at: n + 1, size: all.length }); return typeof v === 'number' ? v === n + 1 : asTrue(v); }), all);
    const step = () => {
      if (take('.')) return n => [n];
      if (take('..')) return axes.parent;
      let axis = 'child';
      if (take('@')) axis = 'attribute';
      else if (tokens[i]?.name && tokens[i + 1]?.v === '::') { axis = tokens[i].name; i += 2; if (!Object.hasOwn(axes, axis)) pathWrong(said); }
      let test;
      if (take('star')) test = n => n.nodeType === (axis === 'attribute' ? 2 : 1);
      else {
        const name = tokens[i++]?.name ?? pathWrong(said);
        if (take('(')) {
          const what = tokens[i]?.str; if (what !== undefined) i++;
          need(')');
          const kind = { text: 3, comment: 8, 'processing-instruction': 7, node: 0 }[name] ?? pathWrong(said);
          test = n => !kind || n.nodeType === kind;
        } else {
          const own = name.replace(/^.*:/, ''), low = own.toLowerCase();
          test = own === '*' ? n => n.nodeType === (axis === 'attribute' ? 2 : 1) : axis === 'attribute' ? n => n.name === own || n.name === low
            : n => n.nodeType === 1 && (n.localName === own || n.namespaceURI === 'http://www.w3.org/1999/xhtml' && n.localName === low);
        }
      }
      const tests = asked();
      return n => kept(axes[axis](n).filter(test), tests);
    };
    const steps = first => {
      const all = first ? [first] : [];
      if (!first) all.push(step());
      while (is('/') || is('//')) { if (tokens[i++].v === '//') all.push(axes['descendant-or-self']); all.push(step()); }
      return from => { let now = from; for (const s of all) now = once(now.flatMap(s)); return now; };
    };
    const starts = () => { const t = tokens[i]; return t && (t.name !== undefined || t.op && /^(\.|\.\.|@|star)$/.test(t.v)); };
    const path = () => {
      const t = tokens[i];
      if (!t) pathWrong(said);
      const top = c => [N.root(c.node.nodeType === 2 ? c.node.ownerElement : c.node)];
      if (take('/')) { if (!starts()) return top; const s = steps(); return c => s(top(c)); }
      if (take('//')) { const s = steps(); return c => s(once(top(c).flatMap(axes['descendant-or-self']))); }
      let own;
      if (t.num !== undefined) { i++; own = () => t.num; }
      else if (t.str !== undefined) { i++; own = () => t.str; }
      else if (take('(')) { own = either(); need(')'); }
      else if (t.name && tokens[i + 1]?.v === '(' && !/^(text|comment|node|processing-instruction)$/.test(t.name)) {
        const f = Object.hasOwn(pathCalls, t.name) ? pathCalls[t.name] : pathWrong(said), args = [];
        i += 2;
        if (!take(')')) { do args.push(either()); while (take(',')); need(')'); }
        own = c => f(c, ...args.map(a => a(c)));
      }
      if (!own) { const s = steps(); return c => s([c.node]); }
      const tests = asked(), more = is('/') || is('//') ? steps(n => [n]) : null;
      return c => { let v = own(c); if (tests.length) v = kept(inOrder(v), tests); return more ? more(v) : v; };
    };
    const all = either();
    if (i < tokens.length) pathWrong(said);
    return all;
  };
  const resultOf = (v, type) => {
    const r = Object.create(XPathResult.prototype), nodes = Array.isArray(v);
    if (nodes && (type === 5 || type === 7 || type === 9)) v = inOrder(v);
    if (!type) type = nodes ? 4 : typeof v === 'number' ? 1 : typeof v === 'string' ? 2 : 3;
    if (type > 3 && !nodes) throw new TypeError("Failed to execute 'evaluate' on 'Document': The result is not a node set, and therefore cannot be converted to the desired type.");
    const wrong = () => { throw new TypeError('The result type is not the one that was asked for.'); };
    let at = 0;
    const known = {
      resultType: () => type, numberValue: () => type === 1 ? asNumber(v) : wrong(), stringValue: () => type === 2 ? asText(v) : wrong(), booleanValue: () => type === 3 ? asTrue(v) : wrong(),
      singleNodeValue: () => type >= 8 ? v[0] ?? null : wrong(), snapshotLength: () => type === 6 || type === 7 ? v.length : wrong(), invalidIteratorState: () => false,
    };
    for (const k in known) Object.defineProperty(r, k, { get: known[k], configurable: true });
    hide(r, { iterateNext: () => type === 4 || type === 5 ? v[at++] ?? null : wrong(), snapshotItem: n => type === 6 || type === 7 ? v[n] ?? null : wrong() });
    return r;
  };
  const paths = new Map();
  const pathOf = said => {
    said = String(said);
    if (!paths.has(said)) { if (paths.size > 500) paths.clear(); paths.set(said, readPath(said)); }
    return paths.get(said);
  };
  const ways = {
    evaluate(said, node, _, type) { return resultOf(pathOf(said)({ node: node ?? document, at: 1, size: 1 }), +type || 0); },
    createExpression(said) { const f = pathOf(said); return Object.assign(Object.create(XPathExpression.prototype), { evaluate: (node, type) => resultOf(f({ node, at: 1, size: 1 }), +type || 0) }); },
    createNSResolver(n) { return n; },
  };
  hide(XPathEvaluator.prototype, ways);
  hide(Document.prototype, ways);
  for (const C of [XPathResult, XPathEvaluator, XPathExpression]) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
  give({ XPathResult, XPathEvaluator, XPathExpression });
  }
