  // SPDX-License-Identifier: Apache-2.0
  // The last part: the window and all that is found in it, what the machine asks of the
  // page, and what the language has lately got.

  class MessagePort extends EventTarget {
    postMessage(v) {
      const to = this[state];
      v = structuredClone(v);
      if (to) setTimeout(() => to.dispatchEvent(new MessageEvent('message', { data: v })));
    }
    start() { }
    close() { this[state] = null; }
  }
  handlers(MessagePort.prototype, 'message messageerror');
  class MessageChannel {
    constructor() {
      this.port1 = new MessagePort();
      this.port2 = new MessagePort();
      this.port1[state] = this.port2;
      this.port2[state] = this.port1;
    }
  }
  class BroadcastChannel extends EventTarget { constructor(name) { super(); this.name = name; } postMessage() { } close() { } }
  handlers(BroadcastChannel.prototype, 'message messageerror');
  const structuredClone = v => {
    const seen = new Map();
    const no = what => { throw new DOMException(`${what} could not be cloned.`, 'DataCloneError'); };
    const copy = v => {
      if (typeof v === 'function' || typeof v === 'symbol') no(String(v));
      if (v === null || typeof v !== 'object') return v;
      if (seen.has(v)) return seen.get(v);
      if (v instanceof Date) return new Date(v);
      if (v instanceof RegExp) return new RegExp(v.source, v.flags);
      if (v instanceof ArrayBuffer) return v.slice(0);
      if (ArrayBuffer.isView(v)) return new v.constructor(v);
      if (v instanceof Blob) return v;
      if (v instanceof Boolean || v instanceof Number || v instanceof String) return Object(v.valueOf());
      if (v instanceof Node) no(v.nodeName);
      const is = kind => { const to = kind; seen.set(v, to); return to; };
      if (v instanceof Map) { const to = is(new Map()); for (const [k, x] of v) to.set(copy(k), copy(x)); return to; }
      if (v instanceof Set) { const to = is(new Set()); for (const x of v) to.add(copy(x)); return to; }
      if (v instanceof Error) {
        const to = is(Object.create(Object.getPrototypeOf(v)));
        for (const k of ['message', 'stack', 'cause']) if (Object.hasOwn(v, k)) Object.defineProperty(to, k, { value: v[k], configurable: true, writable: true });
        return to;
      }
      const to = is(Array.isArray(v) ? new Array(v.length) : {});
      for (const k of Object.keys(v)) to[k] = copy(v[k]);
      return to;
    };
    return copy(v);
  };
  // What lasts is kept from one visit to the next, and the rest as long as the program runs.
  const lasting = new WeakMap();
  class Storage {
    constructor(lasts) {
      const all = new Map(), kept = N.stored(lasts);
      for (let i = 0; i + 1 < kept.length; i += 2) if (!kept[i].startsWith('\u0001')) all.set(kept[i], kept[i + 1]);
      Object.defineProperty(this, state, { value: all });
      lasting.set(all, !!lasts);
    }
    getItem(k) { return this[state].get(String(k)) ?? null; }
    setItem(k, v) {
      const all = this[state];
      k = String(k); v = String(v);
      if (!N.store(lasting.get(all), k, v)) throw new DOMException(`Failed to execute 'setItem' on 'Storage': Setting the value of '${k}' exceeded the quota.`, 'QuotaExceededError');
      all.set(k, v);
    }
    removeItem(k) { const all = this[state]; k = String(k); if (all.delete(k)) N.store(lasting.get(all), k, null); }
    clear() { for (const k of [...this[state].keys()]) this.removeItem(k); }
    key(i) { return [...this[state].keys()][i] ?? null; }
    get length() { return this[state].size; }
  }
  const store = lasts => new Proxy(new Storage(lasts), {
    get: (t, k) => typeof k === 'symbol' || k in t ? typeof t[k] === 'function' ? t[k].bind(t) : t[k] : t.getItem(k) ?? undefined,
    set: (t, k, v) => (t.setItem(k, v), true), has: (t, k) => k in t || t[state].has(k), deleteProperty: (t, k) => (t.removeItem(k), true),
    ownKeys: t => [...t[state].keys()], getOwnPropertyDescriptor: (t, k) => t[state].has(k) ? { value: t.getItem(k), enumerable: true, configurable: true, writable: true } : undefined,
  });
  const crypto = {
    subtle: {
      async digest(how, of) {
        const got = N.digest(String(how?.name ?? how).toUpperCase(), bytes(of).slice());
        if (!got) throw new DOMException('Unrecognized name.', 'NotSupportedError');
        return got.buffer;
      },
    },
    getRandomValues(to) { N.random(bytes(to)); return to; },
    randomUUID() {
      const b = this.getRandomValues(new Uint8Array(16));
      b[6] = b[6] & 15 | 64;
      b[8] = b[8] & 63 | 128;
      const h = Array.from(b, x => x.toString(16).padStart(2, '0')).join('');
      return [h.slice(0, 8), h.slice(8, 12), h.slice(12, 16), h.slice(16, 20), h.slice(20)].join('-');
    },
  };
  const CSS = {
    escape: s => String(s).replace(/[\0-\x1f\x7f]|^-?\d|^-$|[^\w\-\u0080-\uffff]/g, c => c === '\0' ? '\ufffd'
      : /[\x01-\x1f\x7f]|\d/.test(c) ? (c.length > 1 ? '-' : '') + '\\' + c.charCodeAt(c.length - 1).toString(16) + ' ' : '\\' + c),
    supports: (a, b) => b !== undefined ? N.hasCss(String(a), String(b)) : N.asksCss(String(a)) || N.asksCss('(' + a + ')'),
  };
  class DOMParser {
    parseFromString(s, type) {
      if (type === 'text/html') return detached(String(s));
      if (!/^(text\/xml|application\/xml|application\/xhtml\+xml|image\/svg\+xml)$/.test(type)) throw new TypeError(`Failed to execute 'parseFromString' on 'DOMParser': ${type === undefined ? '2 arguments required, but only 1 present' : `The provided value '${type}' is not a valid enum value of type SupportedType`}.`);
      return detachedXml(String(s), type);
    }
  }
  class XMLSerializer { serializeToString(n) { return writeXml(n); } }
  const queries = [];
  class MediaQueryList extends EventTarget {
    constructor(q) { super(); this.media = String(q); Object.defineProperty(this, state, { value: N.media(this.media), writable: true }); queries.push(this); }
    get matches() { return N.media(this.media); }
    addListener(f) { this.addEventListener('change', f); }
    removeListener(f) { this.removeEventListener('change', f); }
  }
  handlers(MediaQueryList.prototype, 'change');

  // How an element looks, as the sheets have it. Sizes are those it came to have.
  const measuredNames = /^(width|height|top|right|bottom|left|(margin|padding)-(top|right|bottom|left)|inline-size|block-size)$/;
  const four = ['top', 'right', 'bottom', 'left'], corners = ['top-left', 'top-right', 'bottom-right', 'bottom-left'];
  const logical = { 'inline-size': 'width', 'block-size': 'height', 'min-inline-size': 'min-width', 'min-block-size': 'min-height', 'max-inline-size': 'max-width', 'max-block-size': 'max-height', 'word-wrap': 'overflow-wrap', 'grid-row-gap': 'row-gap', 'grid-column-gap': 'column-gap', 'overflow-inline': 'overflow-x', 'overflow-block': 'overflow-y', 'border-start-start-radius': 'border-top-left-radius', 'border-start-end-radius': 'border-top-right-radius', 'border-end-start-radius': 'border-bottom-left-radius', 'border-end-end-radius': 'border-bottom-right-radius' };
  for (const [flow, at] of Object.entries({ 'block-start': 'top', 'block-end': 'bottom', 'inline-start': 'left', 'inline-end': 'right' })) {
    logical['inset-' + flow] = at;
    for (const k of ['margin', 'padding', 'scroll-margin', 'scroll-padding']) logical[k + '-' + flow] = k + '-' + at;
    for (const k of ['width', 'style', 'color']) logical['border-' + flow + '-' + k] = 'border-' + at + '-' + k;
  }
  const lines = (name, what) => [name + '-width', name + '-style', name + '-color'];
  const parts = {
    margin: four.map(s => 'margin-' + s), padding: four.map(s => 'padding-' + s), inset: four, 'scroll-margin': four.map(s => 'scroll-margin-' + s), 'scroll-padding': four.map(s => 'scroll-padding-' + s),
    'border-width': four.map(s => `border-${s}-width`), 'border-style': four.map(s => `border-${s}-style`), 'border-color': four.map(s => `border-${s}-color`),
    'margin-block': ['margin-top', 'margin-bottom'], 'margin-inline': ['margin-left', 'margin-right'], 'padding-block': ['padding-top', 'padding-bottom'], 'padding-inline': ['padding-left', 'padding-right'], 'inset-block': ['top', 'bottom'], 'inset-inline': ['left', 'right'],
    overflow: ['overflow-x', 'overflow-y'], gap: ['row-gap', 'column-gap'], 'grid-gap': ['row-gap', 'column-gap'], 'overscroll-behavior': ['overscroll-behavior-x', 'overscroll-behavior-y'],
    'place-items': ['align-items', 'justify-items'], 'place-content': ['align-content', 'justify-content'], 'place-self': ['align-self', 'justify-self'],
  };
  const strung = {
    outline: ['outline-color', 'outline-style', 'outline-width'], flex: ['flex-grow', 'flex-shrink', 'flex-basis'], 'list-style': ['list-style-position', 'list-style-image', 'list-style-type'],
    'text-decoration': ['text-decoration-line', 'text-decoration-style', 'text-decoration-color'], 'column-rule': lines('column-rule'),
    'border-top': lines('border-top'), 'border-right': lines('border-right'), 'border-bottom': lines('border-bottom'), 'border-left': lines('border-left'),
  };
  const slashed = { 'grid-row': ['grid-row-start', 'grid-row-end'], 'grid-column': ['grid-column-start', 'grid-column-end'], 'grid-area': ['grid-row-start', 'grid-column-start', 'grid-row-end', 'grid-column-end'] };
  H.partsOf = name => parts[name] || strung[name] || slashed[name] || (name === 'border' ? four.flatMap(s => lines('border-' + s)) : name === 'border-radius' ? corners.map(c => `border-${c}-radius`) : name === 'background' ? 'color image position position-x position-y size repeat attachment origin clip'.split(' ').map(k => 'background-' + k) : null);
  H.logicalName = name => logical[name] || name;
  H.shortest = all => shortest(all);
  // What a short name says of one of its parts: each word goes to the first part that can
  // say it.
  H.partOf = (short, value, part) => {
    if (/\bvar\(/.test(value)) return '';
    if (/^(inherit|initial|unset|revert|revert-layer)$/i.test(value)) return value;
    const words = value.match(/(?:[^\s()]|\((?:[^()]|\((?:[^()]|\([^()]*\))*\))*\))+/g) || [];
    if (parts[short]) {
      const at = parts[short].indexOf(part), n = words.length;
      return parts[short].length === 2 ? words[at] ?? words[0] : words[at] ?? words[at - 2] ?? words[0];
    }
    if (short === 'border-radius') return value.includes('/') ? '' : ((at, n) => words[at] ?? words[at - 2] ?? words[0])(corners.findIndex(c => part.includes(c)));
    if (slashed[short]) { const all = value.split('/').map(v => v.trim()), at = slashed[short].indexOf(part); return all[at] ?? (at >= 2 && all[at - 2] && !/^\d|span/.test(all[at - 2]) ? all[at - 2] : 'auto'); }
    if (short === 'flex' && /^(none|auto|initial)$/.test(value)) return { none: ['0', '0', 'auto'], auto: ['1', '1', 'auto'], initial: ['0', '1', 'auto'] }[value][strung.flex.indexOf(part)];
    if (short === 'background' && value.includes(',') && !/^[^,]*\([^()]*\)[^,]*$/.test(value)) return '';
    const names = short === 'border' ? lines(part.replace(/-(width|style|color)$/, '')) : H.partsOf(short), left = [...names], said = {};
    for (const word of words) { const at = left.findIndex(k => N.isCss(k, word)); if (at >= 0) said[left.splice(at, 1)[0]] = word; }
    const first = { 'flex-grow': '1', 'flex-shrink': '1', 'flex-basis': '0%', 'list-style-position': 'outside', 'list-style-type': 'disc', 'text-decoration-style': 'solid', 'background-position': '0% 0%', 'background-repeat': 'repeat', 'background-size': 'auto', 'background-attachment': 'scroll', 'background-color': 'transparent' };
    return said[part] ?? first[part] ?? (/width$/.test(part) ? 'medium' : /color$/.test(part) ? 'currentcolor' : 'none');
  };
  const shortest = all => {
    all = all.slice();
    if (all.length === 4 && all[3] === all[1]) { all.pop(); if (all[2] === all[0]) { all.pop(); if (all[1] === all[0]) all.pop(); } }
    else if (all.length === 2 && all[1] === all[0]) all.pop();
    return all.join(' ');
  };
  const px = v => String(+v.toFixed(4)) + 'px';
  const boxed = /^(none|contents|inline|table-column|table-column-group)$/;
  // What a share of the box around it comes to.
  const inPx = (v, of) => {
    if (/^-?[\d.e-]+px$/.test(v)) return parseFloat(v);
    if (/^-?[\d.e-]+%$/.test(v)) return parseFloat(v) * of / 100;
    const m = /^calc\((-?[\d.e-]+)% ([+-]) ([\d.e-]+)px\)$/.exec(v);
    return m ? m[1] * of / 100 + (m[2] === '-' ? -m[3] : +m[3]) : null;
  };
  const styleIn = (el, part = '') => {
    const ask = name => { const v = N.style(el, part, name); return v && v.includes('url(') ? v.replace(/url\((['"]?)(.*?)\1\)/g, (all, _, u) => { const [a, b] = u.split('\u0001'); try { return `url("${b === undefined ? new URL(a, document.baseURI).href : new URL(b, a).href}")`; } catch { return `url("${a}")`; } }) : v; };
    const n = name => parseFloat(ask(name)) || 0;
    // The size of the insides of the box that shares are counted of.
    const around = () => {
      const position = ask('position');
      if (position === 'fixed') return [N.view()[0], N.view()[1]];
      let up = part ? el : el.parentElement;
      while (up && (position === 'absolute' ? N.style(up, '', 'position') === 'static' : /^(contents|inline)$/.test(N.style(up, '', 'display')))) up = up.parentElement;
      if (!up) return [N.view()[0], N.view()[1]];
      const p = N.place(up) || [0, 0, 0, 0], of = k => parseFloat(N.style(up, '', k)) || 0, pad = position === 'absolute' ? 0 : 1;
      return [p[2] - of('border-left-width') - of('border-right-width') - pad * (of('padding-left') + of('padding-right')), p[3] - of('border-top-width') - of('border-bottom-width') - pad * (of('padding-top') + of('padding-bottom'))];
    };
    const size = name => {
      const v = ask(name), place = part || !el.isConnected ? null : N.place(el);
      if (!place || boxed.test(ask('display'))) return v;
      const wide = name === 'width', all = place[wide ? 2 : 3];
      if (ask('box-sizing') === 'border-box') return px(all);
      const [a, b] = wide ? ['left', 'right'] : ['top', 'bottom'];
      return px(Math.max(0, all - n(`border-${a}-width`) - n(`border-${b}-width`) - pixels('padding-' + a) - pixels('padding-' + b)));
    };
    const pixels = name => { const v = ask(name); return v.endsWith('px') && !v.startsWith('calc') ? parseFloat(v) : inPx(v, around()[0]) ?? 0; };
    const edge = name => {
      const v = ask(name);
      if (/^-?[\d.]+px$/.test(v) || part || !N.place(el) || ask('display') === 'none') return v;
      if (/^(margin|padding)/.test(name)) {
        if (v !== 'auto') return px(inPx(v, around()[0]) ?? 0);
        const up = el.parentElement && N.place(el.parentElement), p = N.place(el);
        if (!up || !/^margin-(left|right)$/.test(name)) return '0px';
        const of = k => parseFloat(N.style(el.parentElement, '', k)) || 0;
        return px(Math.max(0, name === 'margin-left' ? p[0] - up[0] - of('border-left-width') - of('padding-left') : up[0] + up[2] - of('border-right-width') - of('padding-right') - p[0] - p[2]));
      }
      const position = ask('position'), down = name === 'top' || name === 'bottom';
      if (position === 'static') return v;
      if (v !== 'auto') return px(inPx(v, around()[down ? 1 : 0]) ?? 0);
      const other = ask({ top: 'bottom', bottom: 'top', left: 'right', right: 'left' }[name]);
      if (position === 'relative') return other === 'auto' ? '0px' : px(-(inPx(other, around()[down ? 1 : 0]) ?? 0));
      if (position === 'sticky') return v;
      const from = position === 'fixed' ? null : offsetParent(el), p = N.place(el), q = from ? N.place(from) || [0, 0, 0, 0] : [0, 0, ...N.view()];
      const of = k => from ? parseFloat(N.style(from, '', k)) || 0 : 0, still = from && N.style(from, '', 'position') === 'static';
      const box = still ? [0, 0, N.view()[0], N.view()[1]] : [q[0] + of('border-left-width'), q[1] + of('border-top-width'), q[2] - of('border-left-width') - of('border-right-width'), q[3] - of('border-top-width') - of('border-bottom-width')];
      return px({ left: p[0] - box[0], top: p[1] - box[1], right: box[0] + box[2] - p[0] - p[2], bottom: box[1] + box[3] - p[1] - p[3] }[name] - n('margin-' + name));
    };
    const read = name => {
      name = logical[name] || name;
      if (name.startsWith('--')) return ask(name) ?? '';
      if (parts[name]) { const all = parts[name].map(read); return all.includes('') ? '' : shortest(all); }
      if (strung[name]) return strung[name].map(read).join(' ');
      if (slashed[name]) { const all = slashed[name].map(read); while (all.length > 1 && all[all.length - 1] === 'auto') all.pop(); return all.join(' / '); }
      if (name === 'border') { const all = four.map(s => read('border-' + s)); return all.every(v => v === all[0]) ? all[0] : ''; }
      if (name === 'border-radius') {
        const all = corners.map(c => read(`border-${c}-radius`).split(' ')), a = shortest(all.map(v => v[0])), b = shortest(all.map(v => v[1] ?? v[0]));
        return a === b ? a : a + ' / ' + b;
      }
      if (name === 'white-space') { const a = read('white-space-collapse'), b = read('text-wrap-mode'); return { 'collapse wrap': 'normal', 'collapse nowrap': 'nowrap', 'preserve nowrap': 'pre', 'preserve wrap': 'pre-wrap', 'preserve-breaks wrap': 'pre-line' }[a + ' ' + b] || a + ' ' + b; }
      if (name === 'transform-origin' || name === 'perspective-origin') { const p = N.place(el) || [0, 0, 0, 0]; return ask(name) || px(p[2] / 2) + ' ' + px(p[3] / 2); }
      if (name === 'width' || name === 'height') return size(name);
      const sized = /^grid-template-(columns|rows)$/.exec(name);
      if (sized && !part && el.isConnected && /grid$/.test(ask('display')) && N.place(el)) {
        const own = N.tracks(el, sized[1] === 'rows');
        return !own ? 'none' : ask(name).startsWith('subgrid') ? 'subgrid []' + ' []'.repeat(own.split(' ').length) : own;
      }
      if (measuredNames.test(name)) return edge(name);
      return ask(name) ?? '';
    };
    return read;
  };
  let allNames = null;
  const getComputedStyle = (el, part) => {
    if (!(el instanceof Element)) throw new TypeError("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'.");
    part = part && /^::?/.test(part) ? String(part) : '';
    const read = styleIn(el, part), names = () => allNames ??= N.styleNames();
    const get = name => { name = String(name); return el.isConnected ? read(name.startsWith('--') ? name : name.toLowerCase()) : ''; };
    const no = () => { throw new DOMException('These styles are computed, and therefore read-only.', 'NoModificationAllowedError'); };
    const fixed = Object.create(CSSStyleDeclaration.prototype, Object.getOwnPropertyDescriptors({
      getPropertyValue: get, getPropertyPriority: () => '', setProperty: no, removeProperty: no, get length() { return el.isConnected ? names().length : 0; }, get cssText() { return ''; }, set cssText(v) { no(); },
      item: i => names()[i] ?? '', parentRule: null, [Symbol.iterator]: () => names()[Symbol.iterator](),
    }));
    return new Proxy(fixed, {
      get: (t, k) => typeof k === 'symbol' || k in t ? t[k] : /^\d+$/.test(k) ? names()[k] : isProperty(dashed(k)) ? get(dashed(k)) : undefined,
      set: (t, k, v) => { if (typeof k === 'string' && isProperty(dashed(k))) no(); t[k] = v; return true; }, has: (t, k) => k in t || typeof k === 'string' && isProperty(dashed(k)),
    });
  };
  const isProperty = name => { name = logical[name] || name; return name in parts || name in strung || name in slashed || /^(border|border-radius|white-space|font|background|transition|animation|grid|grid-template|flex-flow|columns|mask|border-image)$/.test(name) || (allNames ??= N.styleNames()).includes(name); };
  H.isProperty = isProperty;

  // ----- the window -----

  class Window extends EventTarget { }
  // Elements are found by their `id` alone, when nothing else goes by that name.
  let namedAt = -1, namedFrames = new Map();
  const frameBy = k => {
    if (namedAt !== N.version()) {
      // While the page is read, more may come without it being changed.
      namedAt = document.readyState === 'loading' ? -1 : N.version();
      namedFrames = new Map([...document.querySelectorAll('iframe[name]')].map(f => [made.getAttribute.call(f, 'name'), f]));
    }
    return namedFrames.get(k)?.contentWindow;
  };
  const byName = k => typeof k === 'string' && k && document ? frameBy(k) ?? N.byId(k) : null;
  Object.setPrototypeOf(Window.prototype, new Proxy(EventTarget.prototype, {
    has: (t, k) => k in t || !!byName(k),
    get: (t, k, me) => k in t ? Reflect.get(t, k, me) : byName(k) ?? undefined,
    getOwnPropertyDescriptor: (t, k) => Reflect.getOwnPropertyDescriptor(t, k),
  }));
  handlers(Window.prototype, events + ' afterprint beforeprint beforeunload hashchange languagechange message messageerror offline online pagehide pageshow popstate rejectionhandled storage unhandledrejection unload DOMContentLoaded');
  Object.setPrototypeOf(G, Window.prototype);
  for (const [name, C] of Object.entries({ '#element': HTMLElement, '#other': Element, '#drawn': SVGElement, '#text': Text, '#comment': Comment, '#document': Document, '#fragment': DocumentFragment })) N.proto(name, C.prototype);
  document = N.document();
  const denied = why => () => Promise.reject(new DOMException(why, 'NotAllowedError'));
  class Navigator { }
  const navigator = hide(new Navigator(), {
    userAgent: N.agent(), appName: 'Netscape', appVersion: '5.0', appCodeName: 'Mozilla', product: 'Gecko', productSub: '20030107', vendor: '', vendorSub: '', platform: 'ZELQA',
    language: 'nb-NO', languages: Object.freeze(['nb-NO', 'nb', 'no', 'en']), onLine: true, cookieEnabled: true, doNotTrack: '1', globalPrivacyControl: true, hardwareConcurrency: 4, maxTouchPoints: 0, webdriver: false,
    pdfViewerEnabled: false, plugins: [], mimeTypes: [], javaEnabled: () => false, vibrate: () => false,
    sendBeacon(to, body) { fetch(to, { method: 'POST', body }).catch(() => { }); return true; },
    clipboard: { writeText: denied('Write permission denied.'), readText: denied('Read permission denied.') },
    permissions: { query: ({ name }) => Promise.resolve(Object.assign(new EventTarget(), { name, state: 'denied', onchange: null })) },
    geolocation: { getCurrentPosition(_, no) { if (no) setTimeout(() => no({ code: 1, message: 'User denied Geolocation' })); }, watchPosition(_, no) { this.getCurrentPosition(_, no); return 1; }, clearWatch() { } },
    mediaDevices: { getUserMedia: denied('Permission denied'), enumerateDevices: () => Promise.resolve([]) },
    storage: { estimate: () => Promise.resolve({ quota: 0, usage: 0 }), persist: () => Promise.resolve(false), persisted: () => Promise.resolve(false) },
    locks: { request: async (name, a, b) => (b || a)({ name }) },
  });
  const screen = { colorDepth: 24, pixelDepth: 24, orientation: Object.assign(new EventTarget(), { type: 'landscape-primary', angle: 0 }) };
  for (const [name, of] of Object.entries({ width: 0, height: 1, availWidth: 0, availHeight: 1 })) Object.defineProperty(screen, name, { get: () => N.view()[of], enumerable: true });
  const selection = { anchorNode: null, focusNode: null, anchorOffset: 0, focusOffset: 0, isCollapsed: true, rangeCount: 0, type: 'None', removeAllRanges() { }, addRange() { }, getRangeAt() { return new Range(); }, collapse() { }, selectAllChildren() { }, empty() { }, containsNode: () => false, toString: () => '' };
  const scrollTo = (x, y) => { const to = typeof x === 'object' && x ? x.top : y; if (to !== undefined) N.scroll(+to || 0); };
  const asks = name => m => { console.info(name + ':', m); return name === 'confirm' ? false : name === 'prompt' ? null : undefined; };
  const making = (tag, dress) => function (...a) { const el = document.createElement(tag); dress(el, ...a); return el; };
  give({
    window: G, self: G, document, history, navigator, screen, performance, crypto, customElements, CSS, name: '', closed: false, status: '', opener: null, frameElement: null, length: 0, isSecureContext: true, crossOriginIsolated: false,
    setTimeout, setInterval, clearTimeout, clearInterval: clearTimeout, requestAnimationFrame, cancelAnimationFrame, requestIdleCallback, cancelIdleCallback: clearTimeout, structuredClone, fetch, btoa, atob, getComputedStyle,
    matchMedia: q => new MediaQueryList(q), getSelection: () => selection, scrollTo, scroll: scrollTo, scrollBy: (x, y) => scrollTo(0, N.view()[2] + (typeof x === 'object' && x ? x.top || 0 : +y || 0)),
    alert: asks('alert'), confirm: asks('confirm'), prompt: asks('prompt'), print() { }, focus() { }, blur() { }, close() { }, stop() { }, moveTo() { }, resizeTo() { },
    open(to, where = '_blank') {
      // Only when the user has just done something: a page does not open tabs by itself.
      if (!to || performance.now() - usedAt > 5000) return null;
      const own = /^_(self|top|parent)$/i.test(where);
      N.go((own ? '' : 'ny-fane:') + new URL(to, document.baseURI).href, false);
      return null;
    }, reportError: report,
    postMessage(v, only) { v = structuredClone(v); if (typeof only === 'object' && only) only = only.targetOrigin; if (only && only !== '*' && only !== '/' && only !== location.origin && new URL(only, here.href).origin !== location.origin) return; setTimeout(() => G.dispatchEvent(new MessageEvent('message', { data: v, origin: location.origin, source: G }))); },
    createImageBitmap: () => Promise.reject(new DOMException('No pictures can be drawn on yet.', 'NotSupportedError')), localStorage: store(true), sessionStorage: store(false),
    Image: making('img', (el, w, h) => { if (w !== undefined) el.width = w; if (h !== undefined) el.height = h; }), Audio: making('audio', (el, src) => { if (src) el.src = src; }),
    Option: making('option', (el, text = '', value, def, on) => { el.textContent = text; if (value !== undefined) el.value = value; if (def) el.defaultSelected = true; if (on) el.selected = true; }),
    DOMException, EventTarget, Node, CharacterData, Text, Comment, NodeList, HTMLCollection, HTMLFormControlsCollection: HTMLCollection, HTMLOptionsCollection, DOMTokenList, CSSStyleDeclaration, CSSStyleSheet,
    Element, HTMLElement, SVGElement, SVGSVGElement, SVGGraphicsElement: SVGElement, Document, HTMLDocument: Document, DocumentFragment, ShadowRoot, Range, TreeWalker, DOMRect, DOMRectReadOnly: DOMRect, DOMPoint, DOMMatrix, DOMMatrixReadOnly: DOMMatrix, Animation,
    NodeFilter: { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 4294967295, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128 },
    MutationObserver, IntersectionObserver, ResizeObserver, PerformanceObserver, URL, webkitURL: URL, URLSearchParams, Location, AbortController, AbortSignal, Headers, Request, Response, TextEncoder, TextDecoder, TextDecoderStream, TextEncoderStream,
    Blob, File, FileReader, FormData, ReadableStream, WritableStream, TransformStream, XMLHttpRequest, XMLHttpRequestEventTarget, WebSocket, EventSource, Worker, MessagePort, MessageChannel, BroadcastChannel, DOMParser, XMLSerializer, MediaQueryList, Window, Navigator, Storage,
    IntersectionObserverEntry: class IntersectionObserverEntry { get isIntersecting() { return false; } get intersectionRatio() { return 0; } }, CustomElementRegistry: class CustomElementRegistry { }, ...dressed,
  });
  for (const [name, of] of Object.entries({ innerWidth: 0, innerHeight: 1, outerWidth: 0, outerHeight: 1, scrollY: 2, pageYOffset: 2 })) Object.defineProperty(G, name, { get: () => N.view()[of], set() { }, configurable: true, enumerable: true });
  for (const name of ['scrollX', 'pageXOffset', 'screenX', 'screenY', 'screenLeft', 'screenTop']) G[name] = 0;
  // Another page's window: all that may be done with it is to say something to it.
  const others = new Map();
  // Where the page in a frame is, for one that may know: a page of the same place.
  const seenAt = el => {
    const src = el instanceof Element ? made.getAttribute.call(el, 'src') : null, at = src ? URL.parse(src, document.baseURI) : null;
    if (at?.origin === location.origin) return at;
    throw new DOMException('Blocked a frame from accessing a cross-origin frame.', 'SecurityError');
  };
  const siteOf = (at, go = () => { }) => {
    const place = { replace: go, assign: go, reload() { }, toString: () => at().href };
    for (const part of ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin']) Object.defineProperty(place, part, { get: () => at()[part], set: part === 'href' ? go : () => { }, enumerable: true });
    return place;
  };
  const windowOf = (to, go) => {
    if (others.has(to)) return others.get(to);
    const w = {
      postMessage(v, only = '/') {
        if (typeof only === 'object' && only) only = only.targetOrigin ?? '/';
        only = only === '/' ? location.origin : only === '*' ? '*' : new URL(only).origin;
        const text = JSON.stringify({ v: structuredClone(v) });
        N.post(to, text, only);
      },
      closed: false, length: 0, focus() { }, blur() { }, close() { }, get window() { return w; }, get self() { return w; }, get frames() { return w; },
      get parent() { return go ? G : w; }, get top() { return go ? G.top : w; }, opener: null,
      get location() { return siteOf(() => seenAt(to), go); }, set location(v) { if (go) go(v); },
      get document() { throw new DOMException('Blocked a frame from accessing a cross-origin frame.', 'SecurityError'); },
    };
    others.set(to, w);
    return w;
  };
  // The page in a frame with no address of its own: its scripts are this page's, and what
  // they put in it is seen there.
  const blanks = new WeakMap();
  H.blankOf = el => {
    const src = made.getAttribute.call(el, 'src');
    if (made.hasAttribute.call(el, 'srcdoc') || src && !/^\s*(about:blank|javascript:)/i.test(src)) return null;
    if (blanks.has(el)) return blanks.get(el);
    const doc = H.detached(''), w = Object.create(G);
    let said = null, shown = false, writes = 0, later = false, old = true, ran = new WeakSet();
    const show = () => {
      // Nothing is shown of what has never had anything in it.
      if (!shown && !doc.body?.firstChild && !doc.head?.firstChild) return;
      shown = true;
      N.fill(el, N.whole(doc.documentElement));
    };
    const put = text => {
      const read = N.readPage(text).querySelector('html'), at = doc.documentElement;
      old = !/^\s*<!doctype html/i.test(text);
      for (const a of [...at.attributes]) at.removeAttribute(a.name);
      for (const a of read.attributes) at.setAttribute(a.name, a.value);
      // What was there has been run, if it is the same from the start.
      const before = [...at.querySelectorAll('script')].filter(s => ran.has(s)), all = [...read.querySelectorAll('script')];
      const open = /<script\b(?![\s\S]*<\/script)/i.test(text);
      all.forEach((s, n) => { if (n < before.length || open && n === all.length - 1) ran.add(s); });
      at.replaceChildren(...read.childNodes);
      if (open && all.length) ran.delete(all.at(-1));
      show();
    };
    const flush = () => { later = false; if (said !== null) put(said); };
    H.runs.set(doc, s => {
      if (ran.has(s) || !/^$|javascript|ecmascript/.test(s.type)) return;
      ran.add(s);
      const run = text => {
        if (!pagesIn.has(doc)) return;
        // What it says is there for all is so in the window of the frame.
        let deep = 0, called = '';
        for (const [all, name] of text.matchAll(/"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\[\s\S]|[^`\\])*`|\/\/.*|\/\*[\s\S]*?\*\/|[{}]|\b(?:var|function\s*\*?)\s+([\w$]+)/g)) {
          if (all === '{') deep++;
          else if (all === '}') deep--;
          else if (!name || deep) continue;
          else if (all.startsWith('var')) { if (!Object.hasOwn(w, name)) w[name] = undefined; }
          else called += `if (typeof ${name} === 'function') w.${name} = ${name};`;
        }
        w.currentScript = s;
        try { Function('w', `with (w) { ${called} ${text}\n}`).call(w, w); } catch (e) { report(e); }
      };
      if (!s.src) return run(s.textContent);
      fetch(s.src).then(r => r.ok ? r.text() : Promise.reject(r)).then(t => { run(t); s.dispatchEvent(new Event('load')); }, () => s.dispatchEvent(new Event('error')));
    });
    const all = {};
    for (const name of ['createElement', 'createElementNS', 'createTextNode', 'createComment', 'createDocumentFragment']) {
      const from = doc[name];
      all[name] = (...a) => { const made = from(...a); madeFor.set(made, doc); return made; };
    }
    hide(doc, {
      ...all,
      open() { said = ''; ran = new WeakSet(); put(''); return doc; }, close() { flush(); said = null; el.dispatchEvent(new Event('load')); },
      write(...all) {
        said = (said ?? N.whole(doc.documentElement)) + all.join('');
        // Each time all of it is read again: with very many it waits for the last.
        if (++writes < 40) put(said);
        else if (!later) { later = true; queueMicrotask(flush); }
      }, writeln(...all) { doc.write(...all, '\n'); },
      readyState: 'complete', URL: 'about:blank', documentURI: 'about:blank', cookie: '', activeElement: null, designMode: 'off',
      get compatMode() { return old ? 'BackCompat' : 'CSS1Compat'; }, styleSheets: [], hasFocus: () => false, execCommand: () => false, getSelection: () => null,
    });
    Object.defineProperty(doc, 'defaultView', { value: w, configurable: true });
    const heard = new EventTarget();
    for (const name of ['addEventListener', 'removeEventListener', 'dispatchEvent']) Object.defineProperty(w, name, { value: heard[name].bind(heard), writable: true, configurable: true });
    const own = { document: doc, window: w, self: w, frames: w, globalThis: w, parent: G, top: G.top, frameElement: el, length: 0, name: made.getAttribute.call(el, 'name') ?? '', closed: false, opener: null };
    for (const k of Object.keys(own)) Object.defineProperty(w, k, { value: own[k], writable: true, configurable: true });
    // Led somewhere, the frame shows that page, and this window is the one of it.
    const go = to => { const at = new URL(to, document.baseURI); if (at.protocol !== 'about:') el.src = at.href; };
    const nowhere = new URL('about:blank'), place = siteOf(() => H.blankOf(el) === doc ? nowhere : seenAt(el), go);
    for (const on of [w, doc]) Object.defineProperty(on, 'location', { get: () => place, set: go, configurable: true });
    Object.defineProperty(w, 'postMessage', { value(v, only) {
      if (H.blankOf(el) !== doc) return windowOf(el, go).postMessage(v, only);
      const data = structuredClone(v); setTimeout(() => heard.dispatchEvent(new MessageEvent('message', { data, origin: location.origin, source: G })));
    }, writable: true, configurable: true });
    for (const [name, side] of [['innerWidth', 'clientWidth'], ['innerHeight', 'clientHeight']]) Object.defineProperty(w, name, { get: () => el[side], configurable: true });
    pagesIn.set(doc, heard);
    anyFrames = true;
    N.live(doc);
    new MutationObserver(show).observe(doc, { childList: true, subtree: true, attributes: true, characterData: true });
    blanks.set(el, doc);
    return doc;
  };
  H.runs = new WeakMap();
  H.runIn = (doc, script) => H.runs.get(doc)?.(script);
  // Put back on the page it begins again.
  H.forget = el => { const doc = blanks.get(el); if (doc) { pagesIn.delete(doc); blanks.delete(el); } };
  H.windowOf = el => windowOf(el, to => { el.src = String(to); });
  H.message = (from, text, origin) => {
    let v;
    try { v = JSON.parse(text).v; } catch { }
    G.dispatchEvent(new MessageEvent('message', { data: v, origin, source: from ? windowOf(from, to => { from.src = String(to); }) : around(0) }));
  };
  let framed = false;
  const around = n => framed ? windowOf(n) : G;
  H.framed = () => { framed = true; };
  Object.defineProperty(G, 'parent', { get: () => around(0), set() { }, configurable: true });
  Object.defineProperty(G, 'top', { get: () => around(1), configurable: true });
  const framesHere = () => document.querySelectorAll('iframe, frame');
  Object.defineProperty(G, 'length', { get: () => framesHere().length, set() { }, configurable: true });
  for (let n = 0; n < 32; n++) Object.defineProperty(G, n, { get: () => framesHere()[n]?.contentWindow, set(v) { Object.defineProperty(G, n, { value: v, writable: true, configurable: true }); }, configurable: true });
  Object.defineProperty(G, 'frames', { get: () => G, set() { }, configurable: true });
  Object.defineProperty(G, 'location', { get: () => location, set(v) { location.href = v; } });
  Object.defineProperty(G, 'origin', { get: () => location.origin, configurable: true });
  G.devicePixelRatio = 1;
  G.visualViewport = Object.assign(new EventTarget(), { scale: 1, offsetTop: 0, offsetLeft: 0, pageLeft: 0 });
  for (const [name, of] of [['width', 0], ['height', 1], ['pageTop', 2]]) Object.defineProperty(G.visualViewport, name, { get: () => N.view()[of] });
  const called = [
    EventTarget, Node, Element, HTMLElement, Document, Window, NodeList, HTMLCollection, HTMLOptionsCollection, SVGElement, SVGSVGElement, DocumentFragment, ShadowRoot, Headers, Request, Response, URL, URLSearchParams, FormData, Blob, File, AbortController, AbortSignal,
    DOMTokenList, Text, Comment, MutationObserver, IntersectionObserver, ResizeObserver, Navigator, Location, Storage, ...Object.values(dressed), ...Object.values(eventKinds),
  ];
  for (const C of called) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });

  // ----- what the machine asks of the page -----

  H.reach = s => {
    if (s !== 'interactive') {
      ready = s === 'read' ? 'interactive' : s;
      document.dispatchEvent(new Event('readystatechange'));
    }
    if (s === 'interactive') H.pictures(true);
    if (s === 'interactive') document.dispatchEvent(new Event('DOMContentLoaded', { bubbles: true }));
    if (s !== 'complete') return;
    H.pictures();
    G.dispatchEvent(new Event('load'));
    G.dispatchEvent(new eventKinds.PageTransitionEvent('pageshow'));
  };
  H.report = report;
  H.join = to => new URL(to, document.baseURI).href;
  const maps = { imports: new Map(), scopes: new Map() };
  const mapped = all => new Map(Object.entries(all || {}).flatMap(([k, v]) => { try { return [[/^[.\/]/.test(k) ? new URL(k, document.baseURI).href : k, new URL(v, document.baseURI).href]]; } catch { return []; } }));
  H.map = text => {
    let read;
    try { read = JSON.parse(text); } catch (e) { return report(e); }
    for (const [k, v] of mapped(read.imports)) if (!maps.imports.has(k)) maps.imports.set(k, v);
    for (const [k, v] of Object.entries(read.scopes || {})) maps.scopes.set(new URL(k, document.baseURI).href, mapped(v));
  };
  // Where a module that is named in another is; nothing when it cannot be told.
  H.resolve = (name, from) => {
    const whole = /^(\.{0,2}\/|[a-z][a-z0-9+.\-]*:)/i.test(name) ? URL.parse(name, from.startsWith('http') ? from : document.baseURI)?.href : null;
    const look = map => {
      const key = whole ?? name;
      if (map.has(key)) return map.get(key);
      let best = null;
      for (const [k, v] of map) if (k.endsWith('/') && key.startsWith(k) && (!best || k.length > best[0].length)) best = [k, v];
      return best ? best[1] + key.slice(best[0].length) : null;
    };
    for (const [scope, map] of [...maps.scopes].sort((a, b) => b[0].length - a[0].length)) if (from === scope || scope.endsWith('/') && from.startsWith(scope)) { const to = look(map); if (to) return to; }
    return look(maps.imports) ?? whole;
  };
  H.current = el => { current = el; };
  H.ended = (el, good) => { el.dispatchEvent(new Event(good ? 'load' : 'error')); };
  H.unheard = (promise, reason) => {
    if (G.dispatchEvent(new eventKinds.PromiseRejectionEvent('unhandledrejection', { promise, reason, cancelable: true }))) console.error('Uncaught (in promise)', reason);
  };
  H.resized = () => {
    for (const q of queries) {
      const now = q.matches;
      if (now === q[state]) continue;
      q[state] = now;
      q.dispatchEvent(new eventKinds.MediaQueryListEvent('change', { media: q.media, matches: now }));
    }
    G.dispatchEvent(new Event('resize'));
  };
  H.scrolled = () => { document.dispatchEvent(new Event('scroll', { bubbles: true })); };
  H.rolled = el => { el.dispatchEvent(new Event('scroll')); };
  H.pay = (form, by) => new URLSearchParams([...new FormData(form, by)].map(([k, v]) => [k, v instanceof File ? v.name : v])).toString();
  // Something the user has done; whether the page is to do what it does by itself.
  let pointed = null, usedAt = -Infinity;
  H.user = (el, type, how) => {
    const all = { bubbles: true, cancelable: true, composed: true, view: G, ...how };
    if (type === 'click' || type === 'keydown') usedAt = performance.now();
    if (type === 'click') {
      for (const [C, t] of [[PointerEvent, 'pointerdown'], [MouseEvent, 'mousedown'], [PointerEvent, 'pointerup'], [MouseEvent, 'mouseup']]) el.dispatchEvent(new C(t, all));
      H.pressedOutside(el);
      press(el, { ...how, trusted: true });
      return false;
    }
    switch (type) {
      case 'framed': return el.dispatchEvent(new Event('load'));
      case 'keydown': case 'keyup': {
        const goes = el.dispatchEvent(new KeyboardEvent(type, all));
        return goes && !(type === 'keydown' && how.key === 'Escape' && H.escape());
      }
      case 'hover': case 'unhover': {
        const to = type === 'hover' ? el : null, from = pointed && pointed.isConnected ? pointed : null;
        const tell = (C, at, kind, bubbles, other) => at.dispatchEvent(new C(kind, { ...all, bubbles, cancelable: bubbles, relatedTarget: other }));
        const both = (at, kind, bubbles, other) => { tell(PointerEvent, at, 'pointer' + kind, bubbles, other); tell(MouseEvent, at, 'mouse' + kind, bubbles, other); };
        if (from !== to) {
          pointed = to;
          N.over(to);
          const up = n => { const out = []; for (; n; n = n.parentElement) out.push(n); return out; };
          const [old, now] = [up(from), up(to)];
          if (from) { both(from, 'out', true, to); for (const n of old) if (!now.includes(n)) both(n, 'leave', false, to); }
          if (to) { both(to, 'over', true, from); for (const n of now.reverse()) if (!old.includes(n)) both(n, 'enter', false, from); }
        }
        if (to) both(to, 'move', true, null);
        return true;
      }
      case 'input': return el.dispatchEvent(new InputEvent('input', { ...all, inputType: 'insertText', cancelable: false }));
      case 'change': return el.dispatchEvent(new Event('change', { bubbles: true }));
      case 'submit': submit(formOf(el), el); return false;
      case 'focus': el.dispatchEvent(new FocusEvent('focus')); return el.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
      case 'blur': el.dispatchEvent(new FocusEvent('blur')); return el.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
      case 'animationstart': case 'animationend': case 'animationiteration': case 'animationcancel': return el.dispatchEvent(new eventKinds.AnimationEvent(type, { ...how, bubbles: true }));
      case 'transitionrun': case 'transitionstart': case 'transitionend': case 'transitioncancel': return el.dispatchEvent(new eventKinds.TransitionEvent(type, { ...how, bubbles: true }));
      default: return el.dispatchEvent(new MouseEvent(type, { ...all, bubbles: !/enter|leave/.test(type) }));
    }
  };

  // ----- what the language has lately got -----

  const lately = (to, all) => { for (const k in all) if (!(k in to)) Object.defineProperty(to, k, { value: all[k], writable: true, configurable: true }); };
  const Helper = Object.create(Iterator.prototype);
  const lazily = f => function (...a) { const g = f.call(this, ...a); return Object.create(Helper, { next: { value: () => g.next() }, return: { value: v => g.return(v) } }); };
  lately(Iterator.prototype, {
    map: lazily(function* (f) { let i = 0; for (const v of this) yield f(v, i++); }), filter: lazily(function* (f) { let i = 0; for (const v of this) if (f(v, i++)) yield v; }),
    take: lazily(function* (n) { if (n > 0) for (const v of this) { yield v; if (--n <= 0) return; } }), drop: lazily(function* (n) { for (const v of this) if (n > 0) n--; else yield v; }),
    flatMap: lazily(function* (f) { let i = 0; for (const v of this) yield* f(v, i++); }),
  });
  lately(Iterator, { from: o => { const it = o[Symbol.iterator] ? o[Symbol.iterator]() : o; return it instanceof Iterator ? it : Object.create(Helper, { next: { value: () => it.next() } }); } });
  lately(Array, {
    async fromAsync(from, f, me) {
      const out = [];
      if (!from[Symbol.asyncIterator] && !from[Symbol.iterator]) from = Array.from(from);
      for await (const v of from) out.push(f ? await f.call(me, v, out.length) : v);
      return out;
    },
  });
  lately(Promise, { try: (f, ...a) => new Promise(yes => yes(f(...a))) });
  lately(RegExp, { escape: s => String(s).replace(/^[0-9a-zA-Z]/, c => '\\x' + c.charCodeAt(0).toString(16)).replace(/[\^$\\.*+?()[\]{}|\/]/g, '\\$&') });
  for (const M of [Map, WeakMap]) lately(M.prototype, { getOrInsert(k, v) { if (!this.has(k)) this.set(k, v); return this.get(k); }, getOrInsertComputed(k, f) { if (!this.has(k)) this.set(k, f(k)); return this.get(k); } });
  lately(Error, { isError: v => v instanceof Error, captureStackTrace(o) { o.stack = new Error().stack; } });
