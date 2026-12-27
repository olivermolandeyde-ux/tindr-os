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
  // Held as long as the page is, and no longer yet.
  class Storage {
    constructor() { Object.defineProperty(this, state, { value: new Map() }); }
    getItem(k) { return this[state].get(String(k)) ?? null; }
    setItem(k, v) { this[state].set(String(k), String(v)); }
    removeItem(k) { this[state].delete(String(k)); }
    clear() { this[state].clear(); }
    key(i) { return [...this[state].keys()][i] ?? null; }
    get length() { return this[state].size; }
  }
  const store = () => new Proxy(new Storage(), {
    get: (t, k) => typeof k === 'symbol' || k in t ? typeof t[k] === 'function' ? t[k].bind(t) : t[k] : t.getItem(k) ?? undefined,
    set: (t, k, v) => (t.setItem(k, v), true), has: (t, k) => k in t || t[state].has(k), deleteProperty: (t, k) => (t.removeItem(k), true),
    ownKeys: t => [...t[state].keys()], getOwnPropertyDescriptor: (t, k) => t[state].has(k) ? { value: t.getItem(k), enumerable: true, configurable: true, writable: true } : undefined,
  });
  const crypto = {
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
    supports: (a, b) => b !== undefined || /^[\s(]*[\w-]+\s*:/.test(a) || /^selector\(/.test(a),
  };
  class DOMParser { parseFromString(s) { return detached(String(s)); } }
  class XMLSerializer { serializeToString(n) { return n.outerHTML ?? n.documentElement?.outerHTML ?? n.data ?? ''; } }
  const queries = [];
  class MediaQueryList extends EventTarget {
    constructor(q) { super(); this.media = String(q); Object.defineProperty(this, state, { value: N.media(this.media), writable: true }); queries.push(this); }
    get matches() { return N.media(this.media); }
    addListener(f) { this.addEventListener('change', f); }
    removeListener(f) { this.removeEventListener('change', f); }
  }
  handlers(MediaQueryList.prototype, 'change');

  // What an element looks like, as far as the page tells without being asked of all: where
  // it stands, what is written on it, and what most are like.
  const inline = /^(a|span|b|i|em|strong|small|code|label|img|svg|br|sub|sup|u|s|q|abbr|cite|time|input|button|select|textarea|picture|video|audio|canvas)$/;
  const usual = {
    visibility: 'visible', opacity: '1', position: 'static', 'font-size': '16px', 'line-height': 'normal', color: 'rgb(0, 0, 0)', 'background-color': 'rgba(0, 0, 0, 0)', transform: 'none', 'z-index': 'auto',
    'overflow-x': 'visible', 'overflow-y': 'visible', overflow: 'visible', 'animation-name': 'none', 'animation-duration': '0s', 'animation-delay': '0s', 'transition-duration': '0s', 'transition-delay': '0s',
    float: 'none', direction: 'ltr', content: 'none', 'pointer-events': 'auto', cursor: 'auto', 'font-family': 'sans-serif', 'font-weight': '400',
  };
  const getComputedStyle = el => {
    const read = name => {
      if (name.startsWith('--')) {
        for (let at = el; at && at.style; at = at.parentElement) { const v = at.style.getPropertyValue(name); if (v) return v; }
        return N.variable(name) || '';
      }
      const v = el.style ? el.style.getPropertyValue(name) : '', p = N.place(el);
      if (name === 'display') return v || (p || !N.isLaid() ? inline.test(el.localName) ? 'inline' : 'block' : 'none');
      if (p && name === 'width') return p[2] + 'px';
      if (p && name === 'height') return p[3] + 'px';
      return v || (/^(margin|padding|border)(-\w+)*$/.test(name) ? '0px' : usual[name] ?? '');
    };
    const fixed = { getPropertyValue: name => read(String(name)), getPropertyPriority: () => '', length: 0, cssText: '', item: () => '' };
    return new Proxy(fixed, { get: (t, k) => typeof k === 'symbol' || k in t ? t[k] : read(dashed(k)), set: () => true, has: () => true });
  };

  // ----- the window -----

  class Window extends EventTarget { }
  // Elements are found by their `id` alone, when nothing else goes by that name.
  const byName = k => typeof k === 'string' && k && document ? N.byId(k) : null;
  Object.setPrototypeOf(Window.prototype, new Proxy(EventTarget.prototype, {
    has: (t, k) => k in t || !!byName(k),
    get: (t, k, me) => k in t ? Reflect.get(t, k, me) : byName(k) ?? undefined,
    getOwnPropertyDescriptor: (t, k) => Reflect.getOwnPropertyDescriptor(t, k),
  }));
  handlers(Window.prototype, events + ' afterprint beforeprint beforeunload hashchange languagechange message messageerror offline online pagehide pageshow popstate rejectionhandled storage unhandledrejection unload DOMContentLoaded');
  Object.setPrototypeOf(G, Window.prototype);
  for (const [name, C] of Object.entries({ '#element': HTMLElement, '#drawn': SVGElement, '#text': Text, '#comment': Comment, '#document': Document, '#fragment': DocumentFragment })) N.proto(name, C.prototype);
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
    open(to) { if (to) N.go(new URL(to, document.baseURI).href, false); return null; }, reportError: report,
    postMessage(v) { v = structuredClone(v); setTimeout(() => G.dispatchEvent(new MessageEvent('message', { data: v, origin: location.origin, source: G }))); },
    createImageBitmap: () => Promise.reject(new DOMException('No pictures can be drawn on yet.', 'NotSupportedError')), localStorage: store(), sessionStorage: store(),
    Image: making('img', (el, w, h) => { if (w !== undefined) el.width = w; if (h !== undefined) el.height = h; }), Audio: making('audio', (el, src) => { if (src) el.src = src; }),
    Option: making('option', (el, text = '', value, def) => { el.textContent = text; if (value !== undefined) el.value = value; if (def) el.defaultSelected = true; }),
    DOMException, EventTarget, Node, CharacterData, Text, Comment, NodeList, HTMLCollection, HTMLFormControlsCollection: HTMLCollection, HTMLOptionsCollection: HTMLCollection, DOMTokenList, CSSStyleDeclaration, CSSStyleSheet,
    Element, HTMLElement, SVGElement, SVGSVGElement, SVGGraphicsElement: SVGElement, Document, HTMLDocument: Document, DocumentFragment, ShadowRoot, Range, TreeWalker, DOMRect, DOMRectReadOnly: DOMRect, DOMPoint, DOMMatrix, DOMMatrixReadOnly: DOMMatrix, Animation,
    NodeFilter: { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 4294967295, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128 },
    MutationObserver, IntersectionObserver, ResizeObserver, PerformanceObserver, URL, webkitURL: URL, URLSearchParams, Location, AbortController, AbortSignal, Headers, Request, Response, TextEncoder, TextDecoder, TextDecoderStream, TextEncoderStream,
    Blob, File, FileReader, FormData, ReadableStream, WritableStream, TransformStream, XMLHttpRequest, XMLHttpRequestEventTarget, WebSocket, EventSource, Worker, MessagePort, MessageChannel, BroadcastChannel, DOMParser, XMLSerializer, MediaQueryList, Window, Navigator, Storage,
    IntersectionObserverEntry: class IntersectionObserverEntry { get isIntersecting() { return false; } get intersectionRatio() { return 0; } }, CustomElementRegistry: class CustomElementRegistry { }, ...dressed,
  });
  for (const [name, of] of Object.entries({ innerWidth: 0, innerHeight: 1, outerWidth: 0, outerHeight: 1, scrollY: 2, pageYOffset: 2 })) Object.defineProperty(G, name, { get: () => N.view()[of], set() { }, configurable: true, enumerable: true });
  for (const name of ['scrollX', 'pageXOffset', 'screenX', 'screenY', 'screenLeft', 'screenTop']) G[name] = 0;
  for (const name of ['top', 'parent', 'frames']) Object.defineProperty(G, name, { get: () => G, set() { }, configurable: true });
  Object.defineProperty(G, 'location', { get: () => location, set(v) { location.href = v; } });
  Object.defineProperty(G, 'origin', { get: () => location.origin, configurable: true });
  G.devicePixelRatio = 1;
  G.visualViewport = Object.assign(new EventTarget(), { scale: 1, offsetTop: 0, offsetLeft: 0, pageLeft: 0 });
  for (const [name, of] of [['width', 0], ['height', 1], ['pageTop', 2]]) Object.defineProperty(G.visualViewport, name, { get: () => N.view()[of] });
  const called = [
    EventTarget, Node, Element, HTMLElement, Document, Window, NodeList, SVGElement, SVGSVGElement, DocumentFragment, ShadowRoot, Headers, Request, Response, URL, URLSearchParams, FormData, Blob, File, AbortController, AbortSignal,
    DOMTokenList, Text, Comment, MutationObserver, IntersectionObserver, ResizeObserver, Navigator, Location, Storage, ...Object.values(dressed), ...Object.values(eventKinds),
  ];
  for (const C of called) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });

  // ----- what the machine asks of the page -----

  H.reach = s => {
    ready = s;
    document.dispatchEvent(new Event('readystatechange'));
    if (s === 'interactive') document.dispatchEvent(new Event('DOMContentLoaded', { bubbles: true }));
    if (s !== 'complete') return;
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
  H.pay = (form, by) => new URLSearchParams([...new FormData(form, by)].map(([k, v]) => [k, v instanceof File ? v.name : v])).toString();
  // Something the user has done; whether the page is to do what it does by itself.
  H.user = (el, type, how) => {
    const all = { bubbles: true, cancelable: true, composed: true, view: G, ...how };
    if (type === 'click') {
      for (const [C, t] of [[PointerEvent, 'pointerdown'], [MouseEvent, 'mousedown'], [PointerEvent, 'pointerup'], [MouseEvent, 'mouseup']]) el.dispatchEvent(new C(t, all));
      press(el, { ...how, trusted: true });
      return false;
    }
    switch (type) {
      case 'keydown': case 'keyup': return el.dispatchEvent(new KeyboardEvent(type, all));
      case 'input': return el.dispatchEvent(new InputEvent('input', { ...all, inputType: 'insertText', cancelable: false }));
      case 'change': return el.dispatchEvent(new Event('change', { bubbles: true }));
      case 'submit': submit(formOf(el), el); return false;
      case 'focus': el.dispatchEvent(new FocusEvent('focus')); return el.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
      case 'blur': el.dispatchEvent(new FocusEvent('blur')); return el.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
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
})
