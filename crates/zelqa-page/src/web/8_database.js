  // SPDX-License-Identifier: Apache-2.0
  // Where pages keep more than words (Indexed Database 3.0). All of it is held here while
  // the page is open, and written down as text each time something has been changed.

  const typeOfKey = v => typeof v === 'number' && v === v ? 1 : v instanceof Date && v.getTime() === v.getTime() ? 2 : typeof v === 'string' ? 3 : v instanceof ArrayBuffer || ArrayBuffer.isView(v) ? 4 : Array.isArray(v) ? 5 : 0;
  const badKey = () => { throw new DOMException('That is no key.', 'DataError'); };
  const keyOf = v => {
    switch (typeOfKey(v)) {
      case 1: case 3: return v;
      case 2: return new Date(v);
      case 4: return bytes(v).slice().buffer;
      case 5: return Array.from(v, keyOf);
      default: return badKey();
    }
  };
  const orderKeys = (a, b) => {
    const [s, t] = [typeOfKey(a), typeOfKey(b)];
    if (s !== t) return s < t ? -1 : 1;
    if (s === 2) [a, b] = [+a, +b];
    if (s === 4) [a, b] = [new Uint8Array(a), new Uint8Array(b)];
    if (s < 4) return a < b ? -1 : a > b ? 1 : 0;
    for (let i = 0; i < a.length && i < b.length; i++) {
      const c = s === 5 ? orderKeys(a[i], b[i]) : a[i] - b[i];
      if (c) return c < 0 ? -1 : 1;
    }
    return Math.sign(a.length - b.length);
  };
  // What a path such as `a.b` leads to in a value.
  const along = (v, path) => {
    if (Array.isArray(path)) { const all = path.map(p => along(v, p)); return all.includes(undefined) ? undefined : all; }
    if (path === '') return v;
    for (const part of path.split('.')) {
      if (v === undefined || v === null) return undefined;
      v = v[part];
    }
    return v;
  };
  const goodPath = p => typeof p === 'string' && (p === '' || p.split('.').every(s => /^[\p{L}_$][\p{L}\p{N}_$]*$/u.test(s)));

  // Values as text: what JSON has no word for is put in an object with one name.
  const asText = v => {
    const pack = v => {
      if (v === undefined) return { $: 'u' };
      if (typeof v === 'number' && !Number.isFinite(v) || Object.is(v, -0)) return { $: 'n', v: Object.is(v, -0) ? '-0' : String(v) };
      if (typeof v === 'bigint') return { $: 'i', v: String(v) };
      if (v === null || typeof v !== 'object') return v;
      if (Array.isArray(v)) return Array.from(v, pack);
      if (v instanceof Date) return { $: 'd', v: +v };
      if (v instanceof Map) return { $: 'm', v: [...v].map(pack) };
      if (v instanceof Set) return { $: 's', v: [...v].map(pack) };
      if (v instanceof RegExp) return { $: 'r', v: v.source, f: v.flags };
      const own = v instanceof ArrayBuffer ? new Uint8Array(v) : v instanceof Blob ? v[state] : ArrayBuffer.isView(v) ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : null;
      if (own) {
        let s = '';
        for (let i = 0; i < own.length; i += 8192) s += String.fromCharCode(...own.subarray(i, i + 8192));
        return { $: v instanceof Blob ? 'b' : v.constructor.name, v: btoa(s), t: v.type };
      }
      const out = {};
      for (const k of Object.keys(v)) out[k === '$' ? '$$' : k] = pack(v[k]);
      return out;
    };
    return JSON.stringify(pack(v));
  };
  const fromText = text => {
    const open = v => {
      if (v === null || typeof v !== 'object') return v;
      if (Array.isArray(v)) return v.map(open);
      switch (v.$) {
        case undefined: { const out = {}; for (const k of Object.keys(v)) out[k === '$$' ? '$' : k] = open(v[k]); return out; }
        case 'u': return undefined;
        case 'n': return Number(v.v);
        case 'i': return BigInt(v.v);
        case 'd': return new Date(v.v);
        case 'm': return new Map(v.v.map(open));
        case 's': return new Set(v.v.map(open));
        case 'r': return new RegExp(v.v, v.f);
      }
      const all = Uint8Array.from(atob(v.v), c => c.charCodeAt(0));
      return v.$ === 'ArrayBuffer' ? all.buffer : v.$ === 'b' ? new Blob([all], { type: v.t }) : v.$ === 'DataView' ? new DataView(all.buffer) : new G[v.$](all.buffer);
    };
    return open(JSON.parse(text));
  };

  // The databases of the site by name: a version, and its stores, each with its records in
  // the order of their keys.
  const databases = new Map(), marked = '\u0001idb:';
  const load = name => {
    if (databases.has(name)) return databases.get(name);
    const text = kept.get(marked + name);
    if (text === undefined) return null;
    let db = null;
    try {
      const all = JSON.parse(text);
      db = { name, version: all.version, open: new Set(), stores: new Map(), line: [], waiting: [] };
      for (const s of all.stores) db.stores.set(s.name, { ...s, rows: s.rows.map(([k, v]) => [fromText(k), v]), indexes: new Map(s.indexes.map(i => [i.name, i])) });
      databases.set(name, db);
    } catch { }
    return db;
  };
  const write_down = db => {
    const stores = [...db.stores.values()].map(({ name, path, auto, next, rows, indexes }) => ({ name, path, auto, next, rows: rows.map(([k, v]) => [asText(k), v]), indexes: [...indexes.values()] }));
    const text = JSON.stringify({ version: db.version, stores });
    kept.set(marked + db.name, text);
    return N.store(true, marked + db.name, text);
  };
  const kept = new Map();
  for (let i = 0, all = N.stored(true); i + 1 < all.length; i += 2) if (all[i].startsWith(marked)) kept.set(all[i], all[i + 1]);

  const placeIn = (rows, key) => {
    let [low, high] = [0, rows.length];
    while (low < high) { const mid = low + high >> 1; if (orderKeys(rows[mid][0], key) < 0) low = mid + 1; else high = mid; }
    return low;
  };
  const has = (rows, at, key) => at < rows.length && orderKeys(rows[at][0], key) === 0;

  class IDBKeyRange {
    constructor(...a) { if (a[0] !== state) throw new TypeError('Illegal constructor'); hide(this, { [state]: a.slice(1) }); }
    get lower() { return this[state][0]; } get upper() { return this[state][1]; } get lowerOpen() { return this[state][2]; } get upperOpen() { return this[state][3]; }
    includes(k) {
      k = keyOf(k);
      const [a, b, x, y] = this[state], c = a === undefined ? 1 : orderKeys(k, a), d = b === undefined ? -1 : orderKeys(k, b);
      return (c > 0 || c === 0 && !x) && (d < 0 || d === 0 && !y);
    }
    static only(k) { k = keyOf(k); return new IDBKeyRange(state, k, k, false, false); }
    static lowerBound(k, open = false) { return new IDBKeyRange(state, keyOf(k), undefined, !!open, true); }
    static upperBound(k, open = false) { return new IDBKeyRange(state, undefined, keyOf(k), true, !!open); }
    static bound(a, b, x = false, y = false) {
      [a, b] = [keyOf(a), keyOf(b)];
      const c = orderKeys(a, b);
      if (c > 0 || c === 0 && (x || y)) badKey();
      return new IDBKeyRange(state, a, b, !!x, !!y);
    }
  }
  const rangeOf = (v, must) => v === undefined || v === null ? must ? badKey() : null : v instanceof IDBKeyRange ? v : IDBKeyRange.only(v);
  const fits = (range, k) => !range || range.includes(k);

  class IDBRequest extends EventTarget {
    get result() { const r = this[state].req; if (!r.done) throw new DOMException('It is not done yet.', 'InvalidStateError'); return r.result; }
    get error() { const r = this[state].req; if (!r.done) throw new DOMException('It is not done yet.', 'InvalidStateError'); return r.error; }
    get readyState() { return this[state].req.done ? 'done' : 'pending'; }
    get source() { return this[state].req.source; }
    get transaction() { return this[state].req.tx; }
  }
  class IDBOpenDBRequest extends IDBRequest { }
  handlers(IDBRequest.prototype, 'success error');
  handlers(IDBOpenDBRequest.prototype, 'blocked upgradeneeded');
  const asking = (C, source, tx) => { const r = new C(); hide(r, { [state]: { ...r[state], req: { done: false, result: undefined, error: null, source, tx } } }); return r; };
  const settle = (r, result, error = null) => Object.assign(r[state].req, { done: true, result, error });
  class IDBVersionChangeEvent extends Event { constructor(type, how = {}) { super(type, how); this.oldVersion = how.oldVersion ?? 0; this.newVersion = how.newVersion ?? null; } }

  // ----- transactions -----

  class IDBTransaction extends EventTarget {
    get db() { return this[state].tx.db; }
    get mode() { return this[state].tx.mode; }
    get error() { return this[state].tx.error; }
    get durability() { return 'default'; }
    get objectStoreNames() { return names(this[state].tx.mode === 'versionchange' ? [...this[state].tx.base.stores.keys()] : this[state].tx.scope); }
    abort() { const tx = this[state].tx; if (tx.over) throw new DOMException('The transaction is over.', 'InvalidStateError'); undo(this, null); }
    commit() { const tx = this[state].tx; if (tx.over || !tx.open) throw new DOMException('The transaction is over.', 'InvalidStateError'); tx.committed = true; }
  }
  handlers(IDBTransaction.prototype, 'abort complete error');
  const make = (C, all) => { const o = Object.create(C.prototype); hide(o, { [state]: all }); return o; };
  const names = all => { const out = [...all].sort((a, b) => a < b ? -1 : a > b ? 1 : 0); hide(out, { contains: n => out.includes(String(n)), item: i => out[i] ?? null }); return out; };
  const begin = (db, base, scope, mode) => {
    const t = new IDBTransaction();
    hide(t, { [state]: { ...t[state], tx: { db, base, scope, mode, open: true, over: false, error: null, queue: [], views: new Map(), before: null, begun: false, committed: false } } });
    base.line.push(t);
    setTimeout(() => forward(base));
    return t;
  };
  // Those that only read could go side by side; one at a time is as right.
  const forward = base => {
    const t = base.line[0];
    if (!t) return;
    const tx = t[state].tx;
    if (tx.begun) return;
    tx.begun = true;
    tx.open = false;
    step(t);
  };
  const keepBefore = tx => {
    if (tx.before || tx.mode === 'readonly') return;
    tx.before = { version: tx.base.version, stores: new Map([...tx.base.stores].map(([n, s]) => [n, { ...s, rows: s.rows.slice(), indexes: new Map(s.indexes) }])) };
  };
  const step = t => {
    const tx = t[state].tx;
    if (tx.over) return;
    const next = tx.queue.shift();
    if (!next) {
      tx.over = true;
      if (tx.before && !write_down(tx.base)) return tx.over = false, undo(t, new DOMException('There is no more room.', 'QuotaExceededError'));
      tx.base.line.shift();
      t.dispatchEvent(new Event('complete'));
      if (tx.done) tx.done(true);
      return forward(tx.base);
    }
    const { r, does } = next;
    let failed = null;
    try { settle(r, does()); } catch (e) { failed = e instanceof DOMException ? e : new DOMException(String(e?.message ?? e), 'UnknownError'); settle(r, undefined, failed); }
    tx.open = true;
    const before = H.thrown;
    const goes = r.dispatchEvent(new Event(failed ? 'error' : 'success', { bubbles: !!failed, cancelable: !!failed }));
    // What promises do with the answer may ask for more.
    setTimeout(() => {
      tx.open = false;
      if (tx.over) return;
      if (before !== H.thrown) return undo(t, new DOMException('A script that was told failed.', 'AbortError'));
      if (failed && goes) return undo(t, failed);
      step(t);
    });
  };
  const undo = (t, error) => {
    const tx = t[state].tx;
    tx.over = true;
    tx.error = error;
    if (tx.before) { tx.base.version = tx.before.version; tx.base.stores = tx.before.stores; }
    const left = tx.queue;
    tx.queue = [];
    const at = tx.base.line.indexOf(t);
    if (at >= 0) tx.base.line.splice(at, 1);
    setTimeout(() => {
      for (const { r } of left) { settle(r, undefined, new DOMException('The transaction was given up.', 'AbortError')); r.dispatchEvent(new Event('error', { bubbles: true, cancelable: true })); }
      t.dispatchEvent(new Event('abort', { bubbles: true }));
      if (tx.done) tx.done(false);
      forward(tx.base);
    });
  };
  // Asks for something to be done in its turn.
  const queue = (source, t, does, writes) => {
    const tx = t[state].tx;
    if (tx.over || tx.committed || !tx.open) throw new DOMException('The transaction is not open.', 'TransactionInactiveError');
    if (writes && tx.mode === 'readonly') throw new DOMException('This transaction only reads.', 'ReadOnlyError');
    const r = asking(IDBRequest, source, t);
    r[state].up = t;
    tx.queue.push({ r, does: () => { if (writes) keepBefore(tx); return does(); } });
    return r;
  };

  // ----- stores and indexes -----

  const storeOf = view => {
    const { tx, name } = view[state], s = tx[state].tx.base.stores.get(name);
    if (!s || view[state].gone) throw new DOMException('The store is gone.', 'InvalidStateError');
    return s;
  };
  // The rows an index has: its key, the key in the store, and the value.
  const indexed = (s, index) => {
    const out = [];
    for (const [key, text] of s.rows) {
      const v = along(fromText(text), index.path);
      if (index.many && Array.isArray(v)) {
        const seen = [];
        for (const one of v) if (typeOfKey(one) && !seen.some(k => orderKeys(k, one) === 0)) { seen.push(one); out.push([keyOf(one), key, text]); }
      } else {
        try { out.push([keyOf(v), key, text]); } catch { }
      }
    }
    return out.sort((a, b) => orderKeys(a[0], b[0]) || orderKeys(a[1], b[1]));
  };
  const howMany = n => { if (n === undefined) return undefined; n = Math.trunc(Number(n)); if (!(n >= 0 && n < 2 ** 32)) throw new TypeError('That is no number of them.'); return n; };
  const reading = {
    get(k) { const range = rangeOf(k, true); return this[state].ask(this, rows => { const r = rows().find(r => fits(range, r[0])); return r && fromText(r[2]); }); },
    getKey(k) { const range = rangeOf(k, true); return this[state].ask(this, rows => rows().find(r => fits(range, r[0]))?.[1]); },
    getAll(k, most) { most = howMany(most); const range = rangeOf(k); return this[state].ask(this, rows => rows().filter(r => fits(range, r[0])).slice(0, most || undefined).map(r => fromText(r[2]))); },
    getAllKeys(k, most) { most = howMany(most); const range = rangeOf(k); return this[state].ask(this, rows => rows().filter(r => fits(range, r[0])).slice(0, most || undefined).map(r => r[1])); },
    count(k) { const range = rangeOf(k); return this[state].ask(this, rows => rows().filter(r => fits(range, r[0])).length); },
    openCursor(k, way = 'next') { return walk(this, rangeOf(k), way, true); },
    openKeyCursor(k, way = 'next') { return walk(this, rangeOf(k), way, false); },
  };
  class IDBObjectStore {
    get name() { return this[state].name; }
    set name(to) {
      to = String(to);
      const s = storeOf(this), tx = this[state].tx[state].tx, { stores } = tx.base;
      changing(tx);
      if (to === s.name) return;
      if (stores.has(to)) throw new DOMException('There is a store of that name.', 'ConstraintError');
      keepBefore(tx);
      stores.delete(s.name); tx.views.delete(s.name);
      stores.set(to, tx.base.stores === stores ? Object.assign(s, { name: to }) : s);
      tx.views.set(to, this);
      this[state].name = to;
    }
    get keyPath() { return this[state].path ??= storeOf(this).path ?? null; }
    get autoIncrement() { return !!storeOf(this).auto; }
    get indexNames() { return names(storeOf(this).indexes.keys()); }
    get transaction() { return this[state].tx; }
    put(v, k) { return putIn(this, v, k, true, arguments.length > 1); }
    add(v, k) { return putIn(this, v, k, false, arguments.length > 1); }
    delete(k) { storeOf(this); const range = rangeOf(k, true); return queue(this, this[state].tx, () => { const now = storeOf(this); now.rows = now.rows.filter(r => !range.includes(r[0])); }, true); }
    clear() { storeOf(this); return queue(this, this[state].tx, () => { storeOf(this).rows = []; }, true); }
    index(name) {
      const s = storeOf(this);
      name = String(name);
      if (this[state].tx[state].tx.over) throw new DOMException('The transaction is over.', 'InvalidStateError');
      if (!s.indexes.has(name)) throw new DOMException('There is no such index.', 'NotFoundError');
      const all = this[state].views ??= new Map();
      if (!all.has(name)) all.set(name, indexView(this, name));
      return all.get(name);
    }
    createIndex(name, path, how = {}) {
      const s = storeOf(this), tx = this[state].tx[state].tx;
      name = String(name);
      changing(tx);
      if (s.indexes.has(name)) throw new DOMException('There is an index of that name.', 'ConstraintError');
      if (Array.isArray(path)) path = path.map(String); else path = String(path);
      if (!(Array.isArray(path) ? path.length && path.every(goodPath) : goodPath(path))) throw new DOMException('That is no path.', 'SyntaxError');
      if (how?.multiEntry && Array.isArray(path)) throw new DOMException('One of many cannot have many paths.', 'InvalidAccessError');
      keepBefore(tx);
      const index = { name, path, unique: !!how?.unique, many: !!how?.multiEntry };
      s.indexes.set(name, index);
      if (index.unique) {
        const rows = indexed(s, index);
        if (rows.some((r, i) => i && orderKeys(rows[i - 1][0], r[0]) === 0)) setTimeout(() => tx.over || undo(this[state].tx, new DOMException('Two have the same key.', 'ConstraintError')));
      }
      return this.index(name);
    }
    deleteIndex(name) { const s = storeOf(this), tx = this[state].tx[state].tx; changing(tx); if (!s.indexes.has(String(name))) throw new DOMException('There is no such index.', 'NotFoundError'); keepBefore(tx); s.indexes.delete(String(name)); this[state].views?.delete(String(name)); }
  }
  class IDBIndex {
    get name() { return this[state].name; }
    set name(to) {
      to = String(to);
      const i = this[state].own(), store = this[state].store, tx = store[state].tx[state].tx, { indexes } = storeOf(store);
      changing(tx);
      if (to === i.name) return;
      if (indexes.has(to)) throw new DOMException('There is an index of that name.', 'ConstraintError');
      keepBefore(tx);
      indexes.delete(i.name); store[state].views.delete(i.name);
      indexes.set(to, { ...i, name: to }); store[state].views.set(to, this);
      this[state].name = to;
    }
    get objectStore() { return this[state].store; }
    get keyPath() { return this[state].own().path; }
    get multiEntry() { return this[state].own().many; }
    get unique() { return this[state].own().unique; }
  }
  hide(IDBObjectStore.prototype, reading);
  hide(IDBIndex.prototype, reading);
  const viewOf = (name, tx) => {
    const v = make(IDBObjectStore, { tx, name });
    v[state].rows = () => storeOf(v).rows.map(([k, t]) => [k, k, t]);
    v[state].ask = (view, does) => { storeOf(v); return queue(view, tx, () => does(v[state].rows)); };
    return v;
  };
  const indexView = (store, name) => {
    const own = () => { const i = storeOf(store).indexes.get(view[state].name); if (!i) throw new DOMException('The index is gone.', 'InvalidStateError'); return i; };
    const rows = () => indexed(storeOf(store), own());
    const view = make(IDBIndex, { store, name, own, rows, tx: store[state].tx, ask: (view, does) => { own(); return queue(view, store[state].tx, () => does(rows)); } });
    return view;
  };
  IDBTransaction.prototype.objectStore = function (name) {
    const tx = this[state].tx;
    if (tx.over) throw new DOMException('The transaction is over.', 'InvalidStateError');
    name = String(name);
    if (!tx.base.stores.has(name) || tx.mode !== 'versionchange' && !tx.scope.includes(name)) throw new DOMException('There is no such store.', 'NotFoundError');
    if (!tx.views.has(name)) tx.views.set(name, viewOf(name, this));
    return tx.views.get(name);
  };
  const putIn = (view, v, k, over, said) => {
    const s = storeOf(view), tx = view[state].tx[state].tx;
    if (tx.mode === 'readonly') throw new DOMException('This transaction only reads.', 'ReadOnlyError');
    if (tx.over || !tx.open) throw new DOMException('The transaction is not open.', 'TransactionInactiveError');
    said &&= k !== undefined;
    const hasPath = s.path !== null && s.path !== undefined;
    if (hasPath && said || !hasPath && !s.auto && !said) badKey();
    v = structuredClone(v);
    let key;
    if (hasPath) {
      key = along(v, s.path);
      if (key !== undefined) key = keyOf(key); else if (!s.auto || v === null || typeof v !== 'object') badKey();
    } else if (said) key = keyOf(k);
    return queue(view, view[state].tx, () => {
      const s = storeOf(view);
      let own = key;
      if (own === undefined) {
        own = s.next;
        if (own > 2 ** 53) throw new DOMException('There are no more numbers.', 'ConstraintError');
        if (hasPath) { let at = v; const parts = s.path.split('.'); for (const p of parts.slice(0, -1)) at = at[p] ??= {}; at[parts.at(-1)] = own; }
      }
      if (s.auto && typeof own === 'number' && own >= s.next) s.next = Math.min(Math.floor(own) + 1, 2 ** 53 + 1);
      const at = placeIn(s.rows, own), there = has(s.rows, at, own);
      if (there && !over) throw new DOMException('That key is there already.', 'ConstraintError');
      const text = asText(v);
      for (const index of s.indexes.values()) {
        if (!index.unique) continue;
        const mine = indexed({ rows: [[own, text]] }, index);
        if (mine.length && indexed(s, index).some(r => orderKeys(r[1], own) !== 0 && mine.some(m => orderKeys(m[0], r[0]) === 0))) throw new DOMException('Another has that key.', 'ConstraintError');
      }
      s.rows.splice(at, there ? 1 : 0, [own, text]);
      return own;
    }, true);
  };

  // ----- cursors -----

  class IDBCursor {
    get source() { return this[state].view; } get direction() { return this[state].way; } get key() { return this[state].now[0]; } get primaryKey() { return this[state].now[1]; } get request() { return this[state].r; }
    continue(k) { still(this); if (k !== undefined) { k = keyOf(k); const c = orderKeys(k, this.key); if (this[state].way.startsWith('prev') ? c >= 0 : c <= 0) badKey(); } onward(this, 1, k); }
    continuePrimaryKey(k, p) {
      still(this);
      if (!this[state].view.objectStore || this[state].way.endsWith('unique')) throw new DOMException('Only for an index, and all of it.', 'InvalidAccessError');
      [k, p] = [keyOf(k), keyOf(p)];
      if ((orderKeys(k, this.key) || orderKeys(p, this.primaryKey)) * (this[state].way === 'prev' ? -1 : 1) <= 0) badKey();
      onward(this, 1, k, p);
    }
    advance(n) { if (!(n > 0 && n < 2 ** 32)) throw new TypeError('It must go forward.'); onward(this, n); }
    update(v) { const store = this[state].view.objectStore ?? this[state].view, { path } = storeOf(store); if (path !== null && path !== undefined) { const k = along(v, path); if (k === undefined || orderKeys(keyOf(k), this.primaryKey)) badKey(); return store.put(v); } return store.put(v, this.primaryKey); }
    delete() { return (this[state].view.objectStore ?? this[state].view).delete(this.primaryKey); }
  }
  class IDBCursorWithValue extends IDBCursor { get value() { const s = this[state]; return s.value ??= fromText(s.now[2]); } }
  const walk = (view, range, way, valued) => {
    if (!/^(next|prev)(unique)?$/.test(way)) throw new TypeError('That is no way to go.');
    const c = make(valued ? IDBCursorWithValue : IDBCursor, { view, way, range, now: null, value: undefined, waits: false });
    c[state].r = view[state].ask(view, rows => c[state].next(rows));
    c[state].next = (rows, n = 1, key, own) => {
      const s = c[state], back = way.startsWith('prev'), once = way.endsWith('unique');
      let all = rows().filter(r => fits(range, r[0]));
      if (once) all = all.filter((r, i) => !i || orderKeys(all[i - 1][0], r[0]));
      if (back) all.reverse();
      const sign = back ? -1 : 1, past = r => !s.now || (orderKeys(r[0], s.now[0]) || (once ? 0 : orderKeys(r[1], s.now[1]))) * sign > 0;
      const to = r => key === undefined || (orderKeys(r[0], key) || (own === undefined ? 0 : orderKeys(r[1], own))) * sign >= 0;
      const found = all.filter(r => past(r) && to(r))[n - 1];
      Object.assign(s, { now: found ?? s.now, value: undefined, waits: false });
      return found ? c : null;
    };
    return c[state].r;
  };
  const still = c => {
    const s = c[state], tx = s.view[state].tx[state].tx;
    if (tx.over || !tx.open) throw new DOMException('The transaction is not open.', 'TransactionInactiveError');
    s.view[state].rows();
    if (s.waits || !s.now) throw new DOMException('It is on its way already.', 'InvalidStateError');
  };
  const onward = (c, n, key, own) => {
    still(c);
    const s = c[state], tx = s.view[state].tx[state].tx;
    s.waits = true;
    s.r[state].req.done = false;
    tx.queue.push({ r: s.r, does: () => s.next(s.view[state].rows, n, key, own) });
  };

  // ----- databases -----

  const changing = tx => {
    if (tx.mode !== 'versionchange') throw new DOMException('Only a new version changes that.', 'InvalidStateError');
    if (tx.over || !tx.open) throw new DOMException('The transaction is not open.', 'TransactionInactiveError');
  };
  class IDBDatabase extends EventTarget {
    get name() { return this[state].db.base.name; }
    get version() { return this[state].db.version; }
    get objectStoreNames() { return names(this[state].db.closed ? this[state].db.last ?? [] : this[state].db.base.stores.keys()); }
    createObjectStore(name, how = {}) {
      const { base, change } = this[state].db;
      if (!change) throw new DOMException('Only a new version changes that.', 'InvalidStateError');
      const tx = change[state].tx;
      changing(tx);
      name = String(name);
      let path = how?.keyPath ?? null;
      if (path !== null) path = Array.isArray(path) ? path.map(String) : String(path);
      if (path !== null && !(Array.isArray(path) ? path.length && path.every(goodPath) : goodPath(path))) throw new DOMException('That is no path.', 'SyntaxError');
      if (base.stores.has(name)) throw new DOMException('There is a store of that name.', 'ConstraintError');
      if (how?.autoIncrement && (path === '' || Array.isArray(path))) throw new DOMException('A number has no place there.', 'InvalidAccessError');
      keepBefore(tx);
      base.stores.set(name, { name, path, auto: !!how?.autoIncrement, next: 1, rows: [], indexes: new Map() });
      tx.views.delete(name);
      return change.objectStore(name);
    }
    deleteObjectStore(name) {
      const { base, change } = this[state].db;
      if (!change) throw new DOMException('Only a new version changes that.', 'InvalidStateError');
      const tx = change[state].tx;
      changing(tx);
      name = String(name);
      if (!base.stores.has(name)) throw new DOMException('There is no such store.', 'NotFoundError');
      keepBefore(tx);
      base.stores.delete(name);
      const view = tx.views.get(name);
      if (view) view[state].gone = true;
      tx.views.delete(name);
    }
    transaction(of, mode = 'readonly') {
      const { base, closed, change } = this[state].db;
      if (change && !change[state].tx.over) throw new DOMException('A new version is being made.', 'InvalidStateError');
      if (closed) throw new DOMException('The database is closed.', 'InvalidStateError');
      const scope = [...new Set(typeof of === 'string' ? [of] : [...of].map(String))];
      if (scope.some(n => !base.stores.has(n))) throw new DOMException('There is no such store.', 'NotFoundError');
      if (!scope.length) throw new DOMException('Nothing was asked for.', 'InvalidAccessError');
      if (mode !== 'readonly' && mode !== 'readwrite') throw new TypeError('That is no way to use it.');
      const t = begin(this, base, scope, mode);
      t[state].up = this;
      return t;
    }
    close() { const d = this[state].db; if (d.closed) return; d.last = [...d.base.stores.keys()]; d.closed = true; d.base.open.delete(this); setTimeout(() => letIn(d.base)); }
  }
  handlers(IDBDatabase.prototype, 'abort close error versionchange');
  // Those that wait for others to close have their turn.
  const letIn = base => { while (base.waiting.length && !base.open.size && !base.line.length) base.waiting.shift()(); };
  const wantAlone = (base, r, from, to, then) => {
    if (!base.open.size) return then();
    for (const db of base.open) db.dispatchEvent(new IDBVersionChangeEvent('versionchange', { oldVersion: from, newVersion: to }));
    if (!base.open.size && !base.line.length) return then();
    base.waiting.push(then);
    setTimeout(() => { if (base.open.size) r.dispatchEvent(new IDBVersionChangeEvent('blocked', { oldVersion: from, newVersion: to })); });
  };
  class IDBFactory {
    open(name, version) {
      name = String(name);
      if (version !== undefined) { version = Math.trunc(Number(version)); if (!(version >= 1 && version <= 2 ** 53)) throw new TypeError('That is no version.'); }
      const r = asking(IDBOpenDBRequest, null, null);
      const fail = (what, kind) => { settle(r, undefined, new DOMException(what, kind)); r.dispatchEvent(new Event('error', { bubbles: true, cancelable: true })); };
      setTimeout(() => {
        const base = load(name) ?? { name, version: 0, open: new Set(), stores: new Map(), line: [], waiting: [] };
        databases.set(name, base);
        const to = version ?? (base.version || 1);
        if (to < base.version) return fail('There is a newer version already.', 'VersionError');
        const given = () => {
          const db = new IDBDatabase();
          hide(db, { [state]: { ...db[state], db: { base, version: to, change: null, closed: false } } });
          return db;
        };
        if (to === base.version) {
          const db = given();
          base.open.add(db);
          settle(r, db);
          r.dispatchEvent(new Event('success'));
          return;
        }
        wantAlone(base, r, base.version, to, () => {
          const db = given(), from = base.version;
          base.open.add(db);
          const t = begin(db, base, [], 'versionchange'), tx = t[state].tx;
          t[state].up = db;
          keepBefore(tx);
          base.version = to;
          db[state].db.change = t;
          r[state].req.tx = t;
          tx.queue.push({ r: asking(IDBRequest, null, t), does() { } });
          tx.begun = true;
          tx.done = good => {
            db[state].db.change = null;
            r[state].req.tx = null;
            if (good && !db[state].db.closed) { r.dispatchEvent(new Event('success')); return; }
            base.open.delete(db);
            db[state].db.closed = true;
            if (!base.version) databases.delete(name);
            fail('The new version was given up.', 'AbortError');
            letIn(base);
          };
          settle(r, db);
          const before = H.thrown;
          r.dispatchEvent(new IDBVersionChangeEvent('upgradeneeded', { oldVersion: from, newVersion: to }));
          const failed = before !== H.thrown;
          setTimeout(() => { tx.open = false; if (!tx.over) failed ? undo(t, new DOMException('A script that was told failed.', 'AbortError')) : step(t); });
        });
      });
      return r;
    }
    deleteDatabase(name) {
      name = String(name);
      const r = asking(IDBOpenDBRequest, null, null);
      setTimeout(() => {
        const base = load(name), from = base?.version ?? 0;
        const end = () => {
          databases.delete(name);
          if (kept.delete(marked + name)) N.store(true, marked + name, null);
          settle(r, undefined);
          r.dispatchEvent(new IDBVersionChangeEvent('success', { oldVersion: from, newVersion: null }));
          if (base) letIn(base);
        };
        base ? wantAlone(base, r, from, null, end) : end();
      });
      return r;
    }
    async databases() { for (const k of kept.keys()) load(k.slice(marked.length)); return [...databases.values()].filter(d => d.version).map(({ name, version }) => ({ name, version })); }
    cmp(a, b) { return orderKeys(keyOf(a), keyOf(b)); }
  }
  const indexedDB = new IDBFactory();
  for (const C of [IDBFactory, IDBDatabase, IDBTransaction, IDBObjectStore, IDBIndex, IDBKeyRange, IDBRequest, IDBOpenDBRequest, IDBCursor, IDBCursorWithValue, IDBVersionChangeEvent, CanvasRenderingContext2D, CanvasGradient, CanvasPattern, Path2D, OffscreenCanvas, ImageBitmap, TextMetrics]) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
  give({ indexedDB, IDBFactory, IDBDatabase, IDBTransaction, IDBObjectStore, IDBIndex, IDBKeyRange, IDBRequest, IDBOpenDBRequest, IDBCursor, IDBCursorWithValue, IDBVersionChangeEvent });

