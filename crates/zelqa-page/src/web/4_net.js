  // SPDX-License-Identifier: Apache-2.0
  // The fourth part: addresses, where the page is, time, and what is fetched.

  // ----- addresses, read as the standard says (url.spec.whatwg.org) -----

  const special = { ftp: '21', file: '', http: '80', https: '443', ws: '80', wss: '443' };
  const isSpecial = u => Object.hasOwn(special, u.scheme);
  const utf8 = { encode: s => N.toBytes(s.toWellFormed()) };
  // What is written as it is in each part; all other letters by their numbers.
  const alnum = 'A-Za-z0-9\\-._~!$&()*+,;=:@/', inside = s => new RegExp(`[${s}]`);
  const inHash = inside(alnum + "'?|\\[\\]{}\\\\^#%"), inQuery = inside(alnum + "'?|\\[\\]{}\\\\^`%"), inKnownQuery = inside(alnum + '?|\\[\\]{}\\\\^`%'), inPath = inside(alnum + "'|\\[\\]\\\\%"), inUser = /[A-Za-z0-9\-._~!$&()*+,'%]/, inPlain = /[ -~]/;
  const coded = (s, plain) => {
    let out = '';
    for (const c of s) if (plain.test(c)) out += c; else for (const b of utf8.encode(c)) out += '%' + (b < 16 ? '0' : '') + b.toString(16).toUpperCase();
    return out;
  };
  const uncoded = s => {
    if (!s.includes('%')) return s;
    const from = utf8.encode(s), out = [];
    for (let i = 0; i < from.length; i++) {
      const hex = from[i] === 37 && String.fromCharCode(from[i + 1] ?? 32, from[i + 2] ?? 32);
      if (hex && /^[\da-f]{2}$/i.test(hex)) { out.push(parseInt(hex, 16)); i += 2; } else out.push(from[i]);
    }
    return N.fromBytes(new Uint8Array(out));
  };
  // A name with other letters than those of English, as servers know it (RFC 3492).
  const puny = name => name.split('.').map(part => {
    if (!/[^\0-\x7f]/.test(part)) return part;
    const points = [...part.normalize('NFC')].map(c => c.codePointAt(0));
    const plain = points.filter(c => c < 128);
    let out = String.fromCharCode(...plain) + (plain.length ? '-' : '');
    let done = plain.length, n = 128, delta = 0, bias = 72;
    const digit = d => String.fromCharCode(d < 26 ? d + 97 : d + 22);
    while (done < points.length) {
      const next = Math.min(...points.filter(c => c >= n));
      delta += (next - n) * (done + 1);
      n = next;
      for (const c of points) {
        if (c < n) delta++;
        if (c !== n) continue;
        let q = delta;
        for (let k = 36; ; k += 36) {
          const t = k <= bias ? 1 : k >= bias + 26 ? 26 : k - bias;
          if (q < t) break;
          out += digit(t + (q - t) % (36 - t));
          q = Math.floor((q - t) / (36 - t));
        }
        out += digit(q);
        let d = done === plain.length ? Math.floor(delta / 700) : delta >> 1, k = 0;
        d += Math.floor(d / (done + 1));
        for (; d > 455; k += 36) d = Math.floor(d / 35);
        bias = k + Math.floor(36 * d / (d + 38));
        delta = 0;
        done++;
      }
      delta++;
      n++;
    }
    return 'xn--' + out;
  }).join('.');
  const number = part => {
    if (!part) return NaN;
    const hex = /^0x/i.test(part), base = hex ? 16 : part.length > 1 && part[0] === '0' ? 8 : 10, own = hex ? part.slice(2) : base === 8 ? part.slice(1) : part;
    return !own ? 0 : (base === 16 ? /^[\da-f]+$/i : base === 8 ? /^[0-7]+$/ : /^\d+$/).test(own) ? parseInt(own, base) : NaN;
  };
  const readFour = name => {
    const parts = name.split('.');
    if (parts.at(-1) === '' && parts.length > 1) parts.pop();
    const all = parts.map(number);
    if (parts.length > 4 || all.some(isNaN) || all.slice(0, -1).some(n => n > 255) || all.at(-1) >= 256 ** (5 - all.length)) return null;
    let sum = all.at(-1);
    all.slice(0, -1).forEach((n, i) => { sum += n * 256 ** (3 - i); });
    return [24, 16, 8, 0].map(s => Math.floor(sum / 2 ** s) % 256).join('.');
  };
  const readSix = text => {
    const halves = text.split('::');
    if (halves.length > 2) return null;
    const read = (half, last) => {
      if (half === '') return [];
      const parts = half.split(':'), out = [];
      for (let i = 0; i < parts.length; i++) {
        if (last && i === parts.length - 1 && parts[i].includes('.')) {
          const four = parts[i].split('.');
          if (four.length !== 4 || four.some(n => !/^(0|[1-9]\d{0,2})$/.test(n) || +n > 255)) return null;
          out.push(+four[0] * 256 + +four[1], +four[2] * 256 + +four[3]);
        } else if (/^[\da-f]{1,4}$/i.test(parts[i])) out.push(parseInt(parts[i], 16));
        else return null;
      }
      return out;
    };
    const a = read(halves[0], halves.length === 1), b = halves.length === 2 ? read(halves[1], true) : [];
    if (!a || !b || (halves.length === 1 ? a.length !== 8 : a.length + b.length > 7)) return null;
    const all = [...a, ...Array(8 - a.length - b.length).fill(0), ...b];
    // The longest run of nothing is left out.
    let best = [-1, 1];
    for (let i = 0; i < 8; i++) { let n = 0; while (all[i + n] === 0) n++; if (n > best[1]) best = [i, n]; i += n; }
    const words = all.map(n => n.toString(16));
    return '[' + (best[0] < 0 ? words.join(':') : words.slice(0, best[0]).join(':') + '::' + words.slice(best[0] + best[1]).join(':')) + ']';
  };
  const readHost = (text, known) => {
    if (text[0] === '[') return text.at(-1) === ']' ? readSix(text.slice(1, -1)) : null;
    if (!known) return /[\0\t\n\r #/:<>?@[\\\]^|]/.test(text) ? null : coded(text, inPlain);
    let name = uncoded(text).replace(/[\xad\u200b\u2060\ufeff\ufe00-\ufe0f]/g, '').normalize('NFKC').toLowerCase().normalize('NFC').replace(/[\uff01-\uff5e]/g, c => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).toLowerCase().replace(/[\u3002\uff61]/g, '.');
    // Letters that are none, and those that are never written in a name.
    if (/[\ufffd\uffff\ufdd0-\ufdef\u3000\ufffe]/.test(name)) return null;
    name = puny(name);
    if (!name || /[\0-\x20#%/:<>?@[\\\]^|\x7f]/.test(name)) return null;
    const last = name.replace(/\.$/, '').split('.').at(-1);
    return /^\d+$/.test(last) || /^0x[\da-f]*$/i.test(last) ? readFour(name) : name;
  };
  const isDrive = s => /^[a-z][:|]$/i.test(s), leadsToDrive = s => /^[a-z][:|]([/\\?#]|$)/i.test(s);
  const shorten = u => { if (!(u.scheme === 'file' && u.path.length === 1 && /^[a-z]:$/i.test(u.path[0]))) u.path.pop(); };
  // `u` and `only` are given when a part of an address is written by itself.
  const readUrl = (text, base, u, only) => {
    if (!u) {
      u = { scheme: '', username: '', password: '', host: null, port: '', path: [], query: null, fragment: null };
      text = text.replace(/^[\0-\x20]+|[\0-\x20]+$/g, '');
    }
    text = text.replace(/[\t\n\r]/g, '');
    // A whole file written out: long, and with nothing in it to be made otherwise.
    if (!only && /^data:[!-"$-.0-9:;<=>@-~][!-"$->@-~]*$/i.test(text)) return Object.assign(u, { scheme: 'data', path: text.slice(5) });
    const all = [...text], end = all.length, rest = i => all.slice(i).join('');
    let at = only ?? 'scheme start', held = '', signs = false, bracket = false, named = false;
    for (let i = 0; i <= end; i++) {
      const c = all[i], known = isSpecial(u), slash = c === '/' || known && c === '\\';
      switch (at) {
        case 'scheme start':
          if (c && /[a-z]/i.test(c)) { held = c.toLowerCase(); at = 'scheme'; } else if (!only) { at = 'no scheme'; i--; } else return null;
          break;
        case 'scheme':
          if (c && /[a-z0-9+\-.]/i.test(c)) held += c.toLowerCase();
          else if (c === ':') {
            if (only) {
              if (isSpecial(u) !== Object.hasOwn(special, held) || held === 'file' && (u.username || u.password || u.port) || u.scheme === 'file' && !u.host) return u;
              u.scheme = held;
              if (u.port === special[held]) u.port = '';
              return u;
            }
            u.scheme = held;
            held = '';
            if (u.scheme === 'file') at = 'file';
            else if (isSpecial(u) && base && base.scheme === u.scheme) at = 'special relative or authority';
            else if (isSpecial(u)) at = 'special authority slashes';
            else if (all[i + 1] === '/') { at = 'path or authority'; i++; }
            else { u.path = ''; at = 'opaque path'; }
          } else if (!only) { held = ''; at = 'no scheme'; i = -1; } else return null;
          break;
        case 'no scheme':
          if (!base || typeof base.path === 'string' && c !== '#') return null;
          if (typeof base.path === 'string') { Object.assign(u, { scheme: base.scheme, path: base.path, query: base.query, fragment: '' }); at = 'fragment'; }
          else { at = base.scheme === 'file' ? 'file' : 'relative'; i--; }
          break;
        case 'special relative or authority':
          if (c === '/' && all[i + 1] === '/') { at = 'special authority ignore slashes'; i++; } else { at = 'relative'; i--; }
          break;
        case 'path or authority':
          if (c === '/') at = 'authority'; else { at = 'path'; i--; }
          break;
        case 'relative':
          u.scheme = base.scheme;
          if (c === '/' || isSpecial(u) && c === '\\') at = 'relative slash';
          else {
            Object.assign(u, { username: base.username, password: base.password, host: base.host, port: base.port, path: [...base.path], query: base.query });
            if (c === '?') { u.query = ''; at = 'query'; } else if (c === '#') { u.fragment = ''; at = 'fragment'; }
            else if (c !== undefined) { u.query = null; shorten(u); at = 'path'; i--; }
          }
          break;
        case 'relative slash':
          if (known && slash) at = 'special authority ignore slashes';
          else if (c === '/') at = 'authority';
          else { Object.assign(u, { username: base.username, password: base.password, host: base.host, port: base.port }); at = 'path'; i--; }
          break;
        case 'special authority slashes':
          at = 'special authority ignore slashes';
          if (c === '/' && all[i + 1] === '/') i++; else i--;
          break;
        case 'special authority ignore slashes':
          if (c !== '/' && c !== '\\') { at = 'authority'; i--; }
          break;
        case 'authority':
          if (c === '@') {
            if (signs) held = '%40' + held;
            signs = true;
            for (const p of held) {
              if (p === ':' && !named) { named = true; continue; }
              u[named ? 'password' : 'username'] += coded(p, inUser);
            }
            held = '';
          } else if (c === undefined || slash || c === '?' || c === '#') {
            if (signs && !held) return null;
            i -= [...held].length + 1;
            held = '';
            at = 'host';
          } else held += c;
          break;
        case 'host': case 'hostname':
          if (only && u.scheme === 'file') { i--; at = 'file host'; }
          else if (c === ':' && !bracket) {
            if (!held || only === 'hostname') return null;
            const host = readHost(held, known);
            if (host === null) return null;
            u.host = host; held = ''; at = 'port';
          } else if (c === undefined || slash || c === '?' || c === '#') {
            i--;
            if (known && !held || only && !held && (u.username || u.password || u.port)) return null;
            const host = held ? readHost(held, known) : '';
            if (host === null) return null;
            u.host = host; held = ''; at = 'path start';
            if (only) return u;
          } else { if (c === '[') bracket = true; if (c === ']') bracket = false; held += c; }
          break;
        case 'port':
          if (c && /\d/.test(c)) held += c;
          else if (c === undefined || slash || c === '?' || c === '#' || only) {
            if (held) { if (+held > 65535) return only === 'host' ? u : null; u.port = String(+held); if (u.port === special[u.scheme]) u.port = ''; held = ''; if (only) return u; }
            if (only) return only === 'host' ? u : null;
            at = 'path start'; i--;
          } else return null;
          break;
        case 'file':
          u.scheme = 'file';
          u.host = '';
          if (c === '/' || c === '\\') at = 'file slash';
          else if (base && base.scheme === 'file') {
            Object.assign(u, { host: base.host, path: [...base.path], query: base.query });
            if (c === '?') { u.query = ''; at = 'query'; } else if (c === '#') { u.fragment = ''; at = 'fragment'; }
            else if (c !== undefined) { u.query = null; if (!leadsToDrive(rest(i))) shorten(u); else u.path = []; at = 'path'; i--; }
          } else { at = 'path'; i--; }
          break;
        case 'file slash':
          if (c === '/' || c === '\\') at = 'file host';
          else {
            if (base && base.scheme === 'file') { u.host = base.host; if (!leadsToDrive(rest(i)) && /^[a-z]:$/i.test(base.path[0] ?? '')) u.path.push(base.path[0]); }
            at = 'path'; i--;
          }
          break;
        case 'file host':
          if (c === undefined || c === '/' || c === '\\' || c === '?' || c === '#') {
            i--;
            if (!only && isDrive(held)) at = 'path';
            else {
              let host = held ? readHost(held, isSpecial(u)) : '';
              if (host === null) return null;
              if (host === 'localhost') host = '';
              u.host = host;
              if (only) return u;
              held = ''; at = 'path start';
            }
          } else held += c;
          break;
        case 'path start':
          if (known) { at = 'path'; if (c !== '/' && c !== '\\') i--; }
          else if (!only && c === '?') { u.query = ''; at = 'query'; } else if (!only && c === '#') { u.fragment = ''; at = 'fragment'; }
          else if (c !== undefined) { at = 'path'; if (c !== '/') i--; }
          else if (only && u.host === null) u.path.push('');
          break;
        case 'path':
          if (c === undefined || slash || !only && (c === '?' || c === '#')) {
            const plain = held.toLowerCase().replaceAll('%2e', '.');
            if (plain === '..') { shorten(u); if (!slash) u.path.push(''); }
            else if (plain === '.') { if (!slash) u.path.push(''); }
            else { if (u.scheme === 'file' && !u.path.length && isDrive(held)) held = held[0] + ':'; u.path.push(coded(held, inPath)); }
            held = '';
            if (c === '?') { u.query = ''; at = 'query'; }
            if (c === '#') { u.fragment = ''; at = 'fragment'; }
          } else held += c;
          break;
        case 'opaque path':
          if (c === '?') { u.query = ''; at = 'query'; } else if (c === '#') { u.fragment = ''; at = 'fragment'; }
          else if (c === ' ') u.path += all[i + 1] === '?' || all[i + 1] === '#' ? '%20' : ' ';
          else if (c !== undefined) u.path += coded(c, inPlain);
          break;
        case 'query': {
          const to = only ? -1 : all.indexOf('#', i), own = to < 0 ? rest(i) : all.slice(i, to).join('');
          u.query += coded(own, known ? inKnownQuery : inQuery);
          if (to < 0) return u;
          i = to; u.fragment = ''; at = 'fragment';
          break;
        }
        case 'fragment':
          u.fragment += coded(rest(i), inHash);
          return u;
      }
    }
    return u;
  };
  const blobs = new Map();
  const pathIn = u => typeof u.path === 'string' ? u.path : u.path.map(p => '/' + p).join('');
  const hostIn = u => u.host === null ? '' : u.host + (u.port ? ':' + u.port : '');
  const writeUrl = u => u.scheme + ':' + (u.host === null ? typeof u.path !== 'string' && u.path.length > 1 && u.path[0] === '' ? '/.' : ''
    : '//' + (u.username || u.password ? u.username + (u.password ? ':' + u.password : '') + '@' : '') + hostIn(u)) + pathIn(u) + (u.query === null ? '' : '?' + u.query) + (u.fragment === null ? '' : '#' + u.fragment);
  // One part is read by itself, and nothing is changed when it cannot be.
  const setPart = (me, v, only) => {
    const copy = { ...me[state], params: undefined, path: typeof me[state].path === 'string' ? me[state].path : [...me[state].path] };
    const got = readUrl(v, null, copy, only);
    if (got) { delete got.params; Object.assign(me[state], got); }
  };
  const bareOf = u => u.host === null || u.host === '' || u.scheme === 'file';
  class URL {
    constructor(text, base) {
      if (!arguments.length) throw new TypeError("Failed to construct 'URL': 1 argument required, but only 0 present.");
      const from = base === undefined ? null : base instanceof URL ? base[state] : readUrl(String(base), null);
      if (base !== undefined && !from) throw new TypeError("Failed to construct 'URL': Invalid base URL");
      const u = readUrl(String(text), from);
      if (!u) throw new TypeError("Failed to construct 'URL': Invalid URL");
      Object.defineProperty(this, state, { value: u, writable: true });
    }
    get href() { return writeUrl(this[state]); }
    set href(v) {
      const u = readUrl(String(v), null), { params } = this[state];
      if (!u) throw new TypeError("Failed to set the 'href' property on 'URL': Invalid URL");
      this[state] = u;
      if (params) { u.params = params; params[state].url = u; params[state].all = readParams(u.query ?? ''); }
    }
    get origin() {
      const u = this[state];
      if (u.scheme === 'blob') { const own = readUrl(pathIn(u), null); return own && /^https?$/.test(own.scheme) ? own.scheme + '://' + hostIn(own) : 'null'; }
      return isSpecial(u) && u.scheme !== 'file' ? u.scheme + '://' + hostIn(u) : u.scheme === 'file' ? 'file://' : 'null';
    }
    get protocol() { return this[state].scheme + ':'; } set protocol(v) { setPart(this, String(v) + ':', 'scheme start'); }
    get username() { return this[state].username; } set username(v) { if (!bareOf(this[state])) this[state].username = coded(String(v), inUser); }
    get password() { return this[state].password; } set password(v) { if (!bareOf(this[state])) this[state].password = coded(String(v), inUser); }
    get host() { return hostIn(this[state]); } set host(v) { if (typeof this[state].path !== 'string') setPart(this, String(v), 'host'); }
    get hostname() { return this[state].host ?? ''; } set hostname(v) { if (typeof this[state].path !== 'string') setPart(this, String(v), 'hostname'); }
    get port() { return this[state].port; }
    set port(v) { v = String(v); if (!bareOf(this[state])) { if (v === '') this[state].port = ''; else setPart(this, v, 'port'); } }
    get pathname() { return pathIn(this[state]); }
    set pathname(v) { const u = this[state]; if (typeof u.path === 'string') return; u.path = []; setPart(this, String(v), 'path start'); }
    get search() { const { query } = this[state]; return query ? '?' + query : ''; }
    set search(v) {
      const u = this[state];
      v = String(v);
      u.query = v ? '' : null;
      v = v.replace(/^\?/, '');
      if (v) setPart(this, v, 'query');
      if (u.params) u.params[state].all = readParams(v);
    }
    get hash() { const { fragment } = this[state]; return fragment ? '#' + fragment : ''; }
    set hash(v) {
      v = String(v);
      this[state].fragment = v ? '' : null;
      v = v.replace(/^#/, '');
      if (v) setPart(this, v, 'fragment');
    }
    get searchParams() {
      const u = this[state];
      if (!u.params) {
        u.params = new URLSearchParams(u.query ?? '');
        u.params[state].url = u;
      }
      return u.params;
    }
    toString() { return this.href; }
    toJSON() { return this.href; }
    static canParse(t, b) { return !!URL.parse(t, b); }
    static parse(t, b) { try { return new URL(t, b); } catch { return null; } }
    static createObjectURL(b) { const name = 'blob:' + location.origin + '/' + crypto.randomUUID(); blobs.set(name, b); if (b instanceof Blob) N.blob(name, b[state]); return name; }
    static revokeObjectURL(name) { blobs.delete(name); }
  }
  const plus = s => { s = s.replaceAll('+', ' '); try { return decodeURIComponent(s); } catch { return s; } };
  const readParams = s => s.replace(/^\?/, '').split('&').filter(Boolean).map(p => { const at = p.indexOf('='); return at < 0 ? [plus(p), ''] : [plus(p.slice(0, at)), plus(p.slice(at + 1))]; });
  const asForm = s => encodeURIComponent(s).replace(/%20/g, '+').replace(/[!'()~]/g, c => '%' + c.charCodeAt(0).toString(16).toUpperCase());
  const pairs = {
    keys() { return this[state].all.map(p => p[0]).values(); },
    values() { return this[state].all.map(p => p[1]).values(); },
    entries() { return this[state].all.map(p => [...p]).values(); },
    [Symbol.iterator]() { return this.entries(); },
    forEach(f, me) { for (const [k, v] of this[state].all) f.call(me, v, k, this); },
    get(k) { const p = this[state].all.find(p => p[0] === String(k)); return p ? p[1] : null; },
    getAll(k) { return this[state].all.filter(p => p[0] === String(k)).map(p => p[1]); },
  };
  class URLSearchParams {
    constructor(from = '') {
      let all;
      if (!from || typeof from !== 'object') all = readParams(String(from));
      else all = (typeof from[Symbol.iterator] === 'function' ? [...from] : Object.entries(from)).map(([k, v]) => [String(k), String(v)]);
      Object.defineProperty(this, state, { value: { all, url: null } });
    }
    append(k, v) { this[state].all.push([String(k), String(v)]); wrote(this); }
    delete(k, v) { const s = this[state]; s.all = s.all.filter(p => p[0] !== String(k) || v !== undefined && p[1] !== String(v)); wrote(this); }
    has(k, v) { return this[state].all.some(p => p[0] === String(k) && (v === undefined || p[1] === String(v))); }
    set(k, v) {
      const s = this[state], at = s.all.findIndex(p => p[0] === String(k));
      if (at < 0) s.all.push([String(k), String(v)]);
      else {
        s.all[at][1] = String(v);
        s.all = s.all.filter((p, i) => i <= at || p[0] !== String(k));
      }
      wrote(this);
    }
    sort() { this[state].all.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); wrote(this); }
    get size() { return this[state].all.length; }
    toString() { return this[state].all.map(([k, v]) => asForm(k) + '=' + asForm(v)).join('&'); }
  }
  hide(URLSearchParams.prototype, pairs);
  const wrote = p => { const u = p[state].url; if (u) u.query = p[state].all.length ? String(p) : null; };

  // ----- where the page is -----

  let here = null, at = 0;
  const past = [[null, '']];
  class Location { }
  const location = hide(Object.create(Location.prototype), {
    get href() { return here.href; },
    set href(v) { this.assign(v); },
    assign(v) {
      const to = new URL(v, document.baseURI);
      if (to.hash && to.href.split('#')[0] === here.href.split('#')[0]) this.hash = to.hash;
      else N.go(to.href, false);
    },
    replace(v) { N.go(new URL(v, document.baseURI).href, true); },
    reload() { N.go(here.href, true); },
    toString() { return here.href; },
    get origin() { return here.origin; },
    get ancestorOrigins() { return []; },
    get hash() { return here.hash; },
    set hash(v) {
      const old = here.href, to = new URL(old);
      to.hash = v;
      if (to.href === old) return;
      past.splice(at + 1);
      past.push([null, to.href]);
      at++;
      here = to;
      N.at(to.href);
      setTimeout(() => G.dispatchEvent(new eventKinds.HashChangeEvent('hashchange', { oldURL: old, newURL: to.href })));
    },
  });
  for (const part of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search']) {
    Object.defineProperty(location, part, { get: () => here[part], set(v) { const u = new URL(here.href); u[part] = v; N.go(u.href, false); }, configurable: true });
  }
  const moved = (s, u, adds) => {
    const to = u === undefined || u === null ? new URL(here.href) : new URL(u, document.baseURI);
    if (to.origin !== here.origin) throw new DOMException('A history state object with URL cannot be created in a document with another origin', 'SecurityError');
    if (adds) past.splice(++at);
    past[at] = [structuredClone(s ?? null), to.href];
    here = to;
    N.at(to.href);
  };
  const history = {
    get length() { return past.length; }, get state() { return past[at][0]; }, scrollRestoration: 'auto',
    pushState(s, _, u) { moved(s, u, true); }, replaceState(s, _, u) { moved(s, u, false); },
    back() { this.go(-1); }, forward() { this.go(1); },
    go(n = 0) {
      const to = at + n;
      if (!n || to < 0 || to >= past.length) return;
      at = to;
      here = new URL(past[at][1]);
      N.at(here.href);
      setTimeout(() => G.dispatchEvent(new eventKinds.PopStateEvent('popstate', { state: past[at][0] })));
    },
  };
  H.begin = (to, shaded) => { if (shaded) shadesIn(document); here = new URL(to); past[0][1] = here.href; };

  // ----- time -----

  const timers = new Map();
  let last = 0, frames = [], lastFrame = 0;
  const later = (f, ms, args, again) => {
    ms = Math.max(+ms || 0, again ? 4 : 0);
    timers.set(++last, { f, due: N.now() + ms, args, again: again ? ms : -1, id: last });
    N.wake(N.now() + ms);
    return last;
  };
  const setTimeout = (f, ms, ...args) => later(f, ms, args, false), setInterval = (f, ms, ...args) => later(f, ms, args, true);
  const clearTimeout = id => { timers.delete(+id); };
  const requestAnimationFrame = f => { frames.push([++lastFrame, f]); N.wake(N.now() + 16); return lastFrame; };
  const cancelAnimationFrame = id => { frames = frames.filter(f => f[0] !== id); };
  const requestIdleCallback = f => later(() => f({ didTimeout: false, timeRemaining: () => 20 }), 1, [], false);
  // Does the one thing that has waited longest; whether there was any.
  H.tick = () => {
    const now = N.now();
    let next = null;
    for (const t of timers.values()) if (t.due <= now && (!next || t.due < next.due || t.due === next.due && t.id < next.id)) next = t;
    if (!next) return false;
    if (next.again < 0) timers.delete(next.id); else next.due = now + next.again;
    if (typeof next.f === 'function') guard(next.f, G, ...next.args);
    else guard(() => (0, eval)(String(next.f)));
    return true;
  };
  H.frame = () => {
    const all = frames, t = performance.now();
    frames = [];
    for (const [, f] of all) guard(f, G, t);
    return all.length > 0;
  };
  H.due = () => {
    let due = frames.length ? N.now() + 16 : Infinity;
    for (const t of timers.values()) if (t.due < due) due = t.due;
    return due;
  };
  let marks = [];
  const performance = hide(new EventTarget(), {
    timeOrigin: N.begun(), now: () => N.now() - N.begun(),
    mark(name, how) { const e = { name, entryType: 'mark', startTime: how?.startTime ?? performance.now(), duration: 0, detail: how?.detail ?? null }; marks.push(e); return e; },
    measure(name, a, b) {
      const how = typeof a === 'object' && a ? a : { start: a, end: b };
      const when = (x, or) => x === undefined ? or : typeof x === 'number' ? x : marks.findLast(m => m.name === x)?.startTime ?? 0;
      const from = when(how.start, 0), e = { name, entryType: 'measure', startTime: from, duration: when(how.end, performance.now()) - from, detail: how.detail ?? null };
      marks.push(e);
      return e;
    },
    clearMarks(n) { marks = marks.filter(m => m.entryType !== 'mark' || n !== undefined && m.name !== n); }, clearMeasures(n) { marks = marks.filter(m => m.entryType !== 'measure' || n !== undefined && m.name !== n); },
    clearResourceTimings() { }, setResourceTimingBufferSize() { }, getEntries: () => marks.slice(), getEntriesByName: n => marks.filter(m => m.name === n),
    getEntriesByType: t => t === 'navigation' ? [{ name: here.href, entryType: 'navigation', type: 'navigate', startTime: 0, duration: 0, responseStart: 1, domContentLoadedEventEnd: 0, loadEventEnd: 0, activationStart: 0 }] : marks.filter(m => m.entryType === t),
    timing: Object.fromEntries('navigationStart fetchStart requestStart responseStart responseEnd domLoading domInteractive domContentLoadedEventStart domContentLoadedEventEnd domComplete loadEventStart loadEventEnd'.split(' ').map(n => [n, N.begun()])),
    navigation: { type: 0, redirectCount: 0 }, toJSON: () => ({}),
  });
  class PerformanceObserver { observe() { } disconnect() { } takeRecords() { return []; } }
  hide(PerformanceObserver, { supportedEntryTypes: ['mark', 'measure', 'navigation'] });

  // ----- bytes and words -----

  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(s = '') { return N.toBytes(String(s)); }
    encodeInto(s, to) { const b = this.encode(s).subarray(0, to.length); to.set(b); return { read: s.length, written: b.length }; }
  }
  const bytes = b => b instanceof Uint8Array ? b : b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
  class TextDecoder {
    #left = null; #begun = false; #name; #fatal; #keeps;
    constructor(name = 'utf-8', o) {
      this.#name = N.encodingOf(String(name));
      if (!this.#name) throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${name}') is invalid.`);
      this.#fatal = !!o?.fatal; this.#keeps = !!o?.ignoreBOM;
    }
    get encoding() { return this.#name; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#keeps; }
    decode(b, o) {
      let all = b ? bytes(b) : new Uint8Array(0);
      if (this.#left) { const both = new Uint8Array(this.#left.length + all.length); both.set(this.#left); both.set(all, this.#left.length); all = both; this.#left = null; }
      const more = !!o?.stream;
      if (more) {
        // A letter that is only begun waits for the rest of it.
        let n = 0;
        if (this.#name === 'utf-8') {
          for (let i = 1; i < 4 && i <= all.length; i++) {
            const c = all[all.length - i];
            if (c >= 0xc0) { if ((c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : 2) > i) n = i; break; }
            if (c < 0x80) break;
          }
        } else if (/^utf-16/.test(this.#name)) n = all.length % 2;
        else if (/^(shift|gb|big5|euc)/.test(this.#name)) {
          let i = 0;
          while (i < all.length) i += all[i] < 0x81 ? 1 : 2;
          n = i > all.length ? 1 : 0;
        }
        if (n) { this.#left = all.slice(all.length - n); all = all.subarray(0, all.length - n); }
      }
      // The mark at the start says only what is known already.
      const marked = this.#name === 'utf-8' && all[0] === 0xef && all[1] === 0xbb && all[2] === 0xbf;
      const text = N.fromBytes(all, this.#name, this.#fatal);
      if (text === null) { this.#begun = false; throw new TypeError("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid."); }
      const kept = marked && (this.#keeps || this.#begun) ? '\ufeff' : '';
      this.#begun = more && (this.#begun || all.length > 0);
      return kept + text;
    }
  }
  const letters = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const btoa = s => {
    s = String(s);
    let out = '';
    for (let i = 0; i < s.length; i += 3) {
      const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2);
      if (a > 255 || b > 255 || c > 255) throw new DOMException("Failed to execute 'btoa' on 'Window': The string to be encoded contains characters outside of the Latin1 range.", 'InvalidCharacterError');
      const n = a << 16 | b << 8 | c;
      out += letters[n >> 18] + letters[n >> 12 & 63] + (i + 1 < s.length ? letters[n >> 6 & 63] : '=') + (i + 2 < s.length ? letters[n & 63] : '=');
    }
    return out;
  };
  const atob = s => {
    s = String(s).replace(/[\t\n\f\r ]/g, '');
    if (s.length % 4 === 0) s = s.replace(/==?$/, '');
    if (s.length % 4 === 1 || /[^A-Za-z0-9+\/]/.test(s)) throw new DOMException("Failed to execute 'atob' on 'Window': The string to be decoded is not correctly encoded.", 'InvalidCharacterError');
    let out = '', bits = 0, n = 0;
    for (const c of s) {
      n = n << 6 | letters.indexOf(c);
      bits += 6;
      if (bits < 8) continue;
      bits -= 8;
      out += String.fromCharCode(n >> bits & 255);
      n &= (1 << bits) - 1;
    }
    return out;
  };
  const joinBytes = all => {
    const sum = new Uint8Array(all.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of all) {
      sum.set(p, at);
      at += p.length;
    }
    return sum;
  };
  // What is sent, as bytes, and what kind it is.
  const packed = b => {
    if (b === null || b === undefined) return [new Uint8Array(0), null];
    if (b instanceof URLSearchParams) return [N.toBytes(b.toString()), 'application/x-www-form-urlencoded;charset=UTF-8'];
    if (b instanceof Blob) return [b[state], b.type || null];
    if (b instanceof ArrayBuffer || ArrayBuffer.isView(b)) return [bytes(b).slice(), null];
    if (b instanceof ReadableStream) return [b[state].left || new Uint8Array(0), null];
    if (b instanceof FormData) {
      const mark = '----ZELQA' + crypto.randomUUID().replaceAll('-', ''), parts = [];
      for (const [k, v] of b) {
        const file = v instanceof Blob ? `; filename="${v.name || 'blob'}"\r\nContent-Type: ${v.type || 'application/octet-stream'}` : '';
        parts.push(`--${mark}\r\nContent-Disposition: form-data; name="${k.replaceAll('"', '%22')}"${file}\r\n\r\n`, v, '\r\n');
      }
      return [new Blob([...parts, `--${mark}--\r\n`])[state], 'multipart/form-data; boundary=' + mark];
    }
    return [N.toBytes(String(b)), 'text/plain;charset=UTF-8'];
  };
  class Blob {
    constructor(parts = [], how = {}) { Object.defineProperty(this, state, { value: joinBytes([...parts].map(p => packed(p)[0])) }); this.type = how.type ? String(how.type).toLowerCase() : ''; }
    get size() { return this[state].length; }
    text() { return Promise.resolve(N.fromBytes(this[state])); }
    arrayBuffer() { return Promise.resolve(this[state].slice().buffer); }
    bytes() { return Promise.resolve(this[state].slice()); }
    slice(a, b, type = '') { return new Blob([this[state].slice(a, b)], { type }); }
    stream() { return new ReadableStream(this[state]); }
  }
  class File extends Blob { constructor(parts, name, how = {}) { super(parts, how); this.name = String(name); this.lastModified = how.lastModified ?? Date.now(); } }
  class FileReader extends EventTarget {
    result = null; error = null; readyState = 0;
    #read(b, f) {
      this.readyState = 1;
      setTimeout(() => {
        this.result = f(b[state]);
        this.readyState = 2;
        this.dispatchEvent(new Event('load'));
        this.dispatchEvent(new Event('loadend'));
      });
    }
    readAsText(b) { this.#read(b, x => N.fromBytes(x)); }
    readAsArrayBuffer(b) { this.#read(b, x => x.slice().buffer); }
    readAsDataURL(b) { this.#read(b, x => `data:${b.type || 'application/octet-stream'};base64,` + btoa(Array.from(x, c => String.fromCharCode(c)).join(''))); }
    abort() { }
  }
  handlers(FileReader.prototype, 'load loadend error progress loadstart abort');
  class FormData {
    constructor(form, by) {
      const all = [];
      Object.defineProperty(this, state, { value: { all } });
      for (const e of form ? form.elements : []) {
        const name = e.getAttribute('name');
        if (!name || e.disabled) continue;
        if (e.localName === 'select') for (const o of e.selectedOptions) all.push([name, o.value]);
        else if (isTick(e)) { if (e.checked) all.push([name, e.value]); }
        else if (/^(submit|button|reset|image)$/.test(e.type)) { if (e === by) all.push([name, e.value]); }
        else if (e.type !== 'file' && 'value' in e) all.push([name, e.value]);
      }
    }
    append(k, v, n) { this[state].all.push([String(k), !(v instanceof Blob) ? String(v) : n || !v.name ? new File([v], n || 'blob', { type: v.type }) : v]); }
    set(k, v, n) { this.delete(k); this.append(k, v, n); }
    delete(k) { const s = this[state]; s.all = s.all.filter(p => p[0] !== String(k)); }
    has(k) { return this[state].all.some(p => p[0] === String(k)); }
  }
  hide(FormData.prototype, pairs);

  // ----- streams -----

  // All that is fetched is there at once, so a stream of it is one piece. One that a
  // script makes gives what it is given.
  const stir = s => {
    while (s.wait.length) {
      if (s.queue.length) s.wait.shift()[0]({ value: s.queue.shift(), done: false });
      else if (s.failed) s.wait.shift()[1](s.wrong);
      else if (s.ended) s.wait.shift()[0]({ value: undefined, done: true });
      else return;
    }
  };
  class ReadableStream {
    constructor(from = {}) {
      const s = { left: null, queue: [], ended: false, failed: false, wrong: undefined, wait: [], from, locked: false, c: null };
      Object.defineProperty(this, state, { value: s });
      if (from instanceof Uint8Array) {
        s.left = from;
        s.queue = from.length ? [from] : [];
        s.ended = true;
        return;
      }
      s.c = {
        enqueue: v => { s.queue.push(v); stir(s); }, close: () => { s.ended = true; stir(s); },
        error: e => { s.wrong = e; s.failed = true; stir(s); }, get desiredSize() { return 1 - s.queue.length; },
      };
      if (from.start) from.start(s.c);
    }
    get locked() { return this[state].locked; }
    getReader() {
      const s = this[state];
      s.locked = true;
      return {
        read: () => new Promise((yes, no) => {
          s.wait.push([yes, no]);
          stir(s);
          if (s.wait.length && s.from.pull) guard(s.from.pull, s.from, s.c);
        }),
        cancel: () => { s.ended = true; s.queue = []; stir(s); return Promise.resolve(); },
        releaseLock() { s.locked = false; }, get closed() { return Promise.resolve(); },
      };
    }
    cancel() { return this.getReader().cancel(); }
    async *[Symbol.asyncIterator]() {
      const r = this.getReader();
      for (; ;) {
        const { value, done } = await r.read();
        if (done) return;
        yield value;
      }
    }
    tee() {
      const copy = () => { const n = new ReadableStream(); Object.assign(n[state], this[state], { queue: this[state].queue.slice(), wait: [] }); return n; };
      return [copy(), copy()];
    }
    async pipeTo(to) { const w = to.getWriter(); for await (const v of this) await w.write(v); await w.close(); }
    pipeThrough(t) { this.pipeTo(t.writable).catch(() => { }); return t.readable; }
  }
  class WritableStream {
    constructor(to = {}) { Object.defineProperty(this, state, { value: to }); }
    getWriter() {
      const to = this[state];
      return { write: async v => { if (to.write) await to.write(v); }, close: async () => { if (to.close) await to.close(); }, abort: async () => { }, releaseLock() { }, ready: Promise.resolve(), closed: Promise.resolve() };
    }
  }
  class TransformStream {
    constructor(how = {}) {
      let c;
      this.readable = new ReadableStream({ start(x) { c = x; } });
      if (how.start) how.start(c);
      this.writable = new WritableStream({ write: v => how.transform ? how.transform(v, c) : c.enqueue(v), close: async () => { if (how.flush) await how.flush(c); c.close(); } });
    }
  }
  class TextDecoderStream extends TransformStream {
    constructor(name, o) {
      const d = new TextDecoder(name, o), put = (t, c) => { if (t) c.enqueue(t); };
      super({ transform: (v, c) => put(d.decode(v, { stream: true }), c), flush: c => put(d.decode(), c) });
    }
  }
  class TextEncoderStream extends TransformStream { constructor() { const d = new TextEncoder(); super({ transform: (v, c) => c.enqueue(d.encode(v)) }); } }

  // ----- fetching -----

  class AbortSignal extends EventTarget {
    constructor() { super(); Object.defineProperty(this, state, { value: { on: false, why: undefined } }); }
    get aborted() { return this[state].on; }
    get reason() { return this[state].why; }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    static abort(why) { const c = new AbortController(); c.abort(why); return c.signal; }
    static timeout(ms) { const c = new AbortController(); setTimeout(() => c.abort(new DOMException('signal timed out', 'TimeoutError')), ms); return c.signal; }
    static any(all) {
      const c = new AbortController();
      for (const s of all) {
        if (s.aborted) c.abort(s.reason);
        else s.addEventListener('abort', () => c.abort(s.reason));
      }
      return c.signal;
    }
  }
  handlers(AbortSignal.prototype, 'abort');
  class AbortController {
    constructor() { this.signal = new AbortSignal(); }
    abort(why = new DOMException('signal is aborted without reason', 'AbortError')) {
      const s = this.signal[state];
      if (s.on) return;
      s.on = true;
      s.why = why;
      this.signal.dispatchEvent(new Event('abort'));
    }
  }
  class Headers {
    constructor(from) {
      Object.defineProperty(this, state, { value: new Map() });
      if (from) for (const [k, v] of typeof from[Symbol.iterator] === 'function' ? from : Object.entries(from)) this.append(k, v);
    }
    append(k, v) { const had = this.get(k); this.set(k, had === null ? v : had + ', ' + String(v).trim()); }
    set(k, v) { this[state].set(String(k).toLowerCase(), String(v).trim()); }
    get(k) { return this[state].get(String(k).toLowerCase()) ?? null; }
    has(k) { return this[state].has(String(k).toLowerCase()); }
    delete(k) { this[state].delete(String(k).toLowerCase()); }
    getSetCookie() { return []; }
    forEach(f, me) { for (const [k, v] of this) f.call(me, v, k, this); }
    keys() { return [...this].map(p => p[0]).values(); }
    values() { return [...this].map(p => p[1]).values(); }
    entries() { return this[Symbol.iterator](); }
    [Symbol.iterator]() { return [...this[state]].sort((a, b) => a[0] < b[0] ? -1 : 1).values(); }
  }
  const used = async o => {
    const s = o[state];
    if (s.used) throw new TypeError('body stream already read');
    s.used = true;
    if (!(s.from instanceof ReadableStream)) return s.body || new Uint8Array(0);
    const all = [];
    for await (const p of s.from) all.push(packed(p)[0]);
    return joinBytes(all);
  };
  const Body = {
    get body() { const s = this[state]; return s.from instanceof ReadableStream ? s.from : s.body ? s.stream || (s.stream = new ReadableStream(s.body)) : null; },
    get bodyUsed() { return this[state].used; },
    bytes() { return used(this); }, arrayBuffer() { return used(this).then(b => b.slice().buffer); }, text() { return used(this).then(b => N.fromBytes(b)); },
    json() { return used(this).then(b => JSON.parse(N.fromBytes(b))); }, blob() { return used(this).then(b => new Blob([b], { type: this.headers.get('content-type') || '' })); },
    formData() { return this.text().then(t => { const f = new FormData(); for (const [k, v] of new URLSearchParams(t)) f.append(k, v); return f; }); },
  };
  class Request {
    constructor(what, how) {
      how = how || {};
      const o = what instanceof Request ? what : null;
      const [body, type] = how.body !== undefined && how.body !== null ? packed(how.body) : [o ? o[state].body : null, null];
      Object.defineProperty(this, state, { value: { body, from: null, used: false } });
      this.url = o ? o.url : new URL(what, document.baseURI).href;
      this.method = String(how.method ?? (o ? o.method : 'GET')).toUpperCase();
      this.headers = new Headers(how.headers ?? (o ? o.headers : undefined));
      if (type && !this.headers.has('content-type')) this.headers.set('content-type', type);
      this.signal = how.signal ?? (o ? o.signal : new AbortSignal());
      for (const [k, or] of [['credentials', 'same-origin'], ['mode', 'cors'], ['cache', 'default'], ['redirect', 'follow'], ['referrer', 'about:client'], ['integrity', ''], ['keepalive', false], ['destination', '']]) this[k] = how[k] ?? (o ? o[k] : or);
    }
    clone() { return new Request(this); }
  }
  hide(Request.prototype, Body);
  class Response {
    constructor(body = null, how) {
      how = how || {};
      const [b, type] = packed(body);
      Object.defineProperty(this, state, { value: { body: body === null || body === undefined ? null : b, from: body, used: false } });
      this.status = how.status ?? 200;
      this.statusText = how.statusText ?? '';
      this.headers = new Headers(how.headers);
      if (type && !this.headers.has('content-type')) this.headers.set('content-type', type);
      this.type = 'default';
      this.url = '';
      this.redirected = false;
    }
    get ok() { return this.status >= 200 && this.status < 300; }
    clone() { const { url, type, redirected } = this; return Object.assign(new Response(this[state].body, this), { url, type, redirected }); }
    static json(v, how) { return new Response(JSON.stringify(v), { ...how, headers: { 'content-type': 'application/json', ...how?.headers } }); }
    static error() { return Object.assign(new Response(), { status: 0, type: 'error' }); }
    static redirect(u, status = 302) { return new Response(null, { status, headers: { location: u } }); }
  }
  hide(Response.prototype, Body);
  const asked = new Map();
  const ask = (method, to, headers, body, done, known = 'same-origin') => { const id = N.ask(method, to, [...headers].flat(), body || new Uint8Array(0), known); asked.set(id, done); return id; };
  H.answer = (id, status, to, headers, body) => {
    const done = asked.get(id), all = [];
    asked.delete(id);
    for (let i = 0; i + 1 < headers.length; i += 2) all.push([headers[i], headers[i + 1]]);
    if (done) guard(done, null, status, to, all, body);
  };
  // What is not on the web but in the address itself, or held by the page.
  const local = to => {
    if (to.startsWith('blob:')) { const b = blobs.get(to); return b ? [[['content-type', b.type]], b[state]] : null; }
    const m = /^data:([^,]*?)(;base64)?,(.*)$/s.exec(to);
    if (!m) return undefined;
    const text = plus(m[3].replaceAll('+', '%2B'));
    return [[['content-type', m[1] || 'text/plain']], m[2] ? Uint8Array.from(atob(text), c => c.charCodeAt(0)) : N.toBytes(text)];
  };
  const fetch = (what, how) => new Promise((yes, no) => {
    const r = new Request(what, how), s = r.signal, failed = () => no(new TypeError('Failed to fetch'));
    if (s.aborted) return no(s.reason);
    const own = local(r.url);
    if (own) return yes(Object.assign(new Response(own[1], { headers: own[0] }), { url: r.url }));
    if (!/^https?:/.test(r.url)) return failed();
    const id = ask(r.method, r.url, r.headers, r[state].body, (status, to, headers, body) => {
      if (!status) return failed();
      yes(Object.assign(new Response(/^(204|205|304)$/.test(status) ? null : body, { status, headers }), { url: to, type: 'basic', redirected: to !== r.url }));
    }, r.credentials);
    s.addEventListener('abort', () => { if (asked.delete(id)) no(s.reason); });
  });
  class XMLHttpRequestEventTarget extends EventTarget { }
  handlers(XMLHttpRequestEventTarget.prototype, 'load loadstart loadend progress error abort timeout');
  class XMLHttpRequest extends XMLHttpRequestEventTarget {
    #how = null; #headers = new Headers(); #got = null; #body = null; #id = 0;
    readyState = 0; status = 0; statusText = ''; responseURL = ''; responseType = ''; timeout = 0; withCredentials = false; upload = new XMLHttpRequestEventTarget();
    #reach(n) { this.readyState = n; this.dispatchEvent(new Event('readystatechange')); }
    #tell(type, size = 0) { this.dispatchEvent(new eventKinds.ProgressEvent(type, { loaded: size, total: size, lengthComputable: size > 0 })); }
    #end(status, to, headers, body) {
      this.#id = 0;
      this.status = status;
      if (!status) {
        this.#reach(4);
        this.#tell('error');
        return this.#tell('loadend');
      }
      this.statusText = status === 200 ? 'OK' : '';
      this.responseURL = to;
      this.#got = new Headers(headers);
      this.#body = body;
      for (const n of [2, 3, 4]) this.#reach(n);
      for (const type of ['progress', 'load', 'loadend']) this.#tell(type, body.length);
    }
    open(method, to) {
      this.#how = [String(method).toUpperCase(), new URL(to, document.baseURI).href];
      this.#headers = new Headers();
      this.#got = this.#body = null;
      this.status = 0;
      this.#reach(1);
    }
    setRequestHeader(k, v) { this.#headers.append(k, v); }
    send(body = null) {
      const [b, type] = packed(body), [method, to] = this.#how, own = local(to);
      if (type && !this.#headers.has('content-type')) this.#headers.set('content-type', type);
      this.#tell('loadstart');
      if (own) setTimeout(() => this.#end(200, to, ...own));
      else this.#id = ask(method, to, this.#headers, b, (...got) => this.#end(...got), this.withCredentials ? 'include' : 'same-origin');
    }
    abort() {
      if (!this.#id || !asked.delete(this.#id)) return;
      this.#id = this.status = 0;
      this.#reach(4);
      this.#tell('abort');
      this.#tell('loadend');
      this.readyState = 0;
    }
    getResponseHeader(k) { return this.#got ? this.#got.get(k) : null; }
    getAllResponseHeaders() { return this.#got ? [...this.#got].map(([k, v]) => k + ': ' + v + '\r\n').join('') : ''; }
    overrideMimeType() { }
    get responseText() { return this.#body ? N.fromBytes(this.#body) : ''; }
    get responseXML() {
      if (!this.#body) return null;
      if (/html/.test(this.responseType === 'document' ? this.getResponseHeader('content-type') ?? '' : '')) return detached(this.responseText);
      const doc = detachedXml(this.responseText, 'text/xml');
      return doc[unread] ? null : doc;
    }
    get response() {
      const type = this.responseType;
      if (!type || type === 'text') return this.responseText;
      if (this.readyState !== 4 || !this.#body) return null;
      if (type === 'json') try { return JSON.parse(this.responseText); } catch { return null; }
      if (type === 'arraybuffer') return this.#body.slice().buffer;
      if (type === 'blob') return new Blob([this.#body], { type: this.getResponseHeader('content-type') || '' });
      return this.responseXML;
    }
  }
  handlers(XMLHttpRequest.prototype, 'readystatechange');
  for (const at of [XMLHttpRequest, XMLHttpRequest.prototype]) hide(at, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });
  // What keeps a line open there is nothing for yet: it says at once that it has fallen.
  const fallen = (name, end) => {
    const C = {
      [name]: class extends EventTarget {
        constructor(to) {
          super();
          this.url = String(to);
          this.readyState = 0;
          setTimeout(() => {
            this.readyState = end;
            this.dispatchEvent(new Event('error'));
            if (name === 'WebSocket') this.dispatchEvent(new eventKinds.CloseEvent('close', { code: 1006 }));
          });
        }
        send() { throw new DOMException('Still in CONNECTING state', 'InvalidStateError'); }
        close() { } postMessage() { } terminate() { }
      }
    }[name];
    handlers(C.prototype, 'open message error close messageerror');
    return hide(C, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: end });
  };
  const WebSocket = fallen('WebSocket', 3), EventSource = fallen('EventSource', 2), Worker = fallen('Worker', 0);
