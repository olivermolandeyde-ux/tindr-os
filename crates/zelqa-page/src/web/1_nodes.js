// SPDX-License-Identifier: Apache-2.0
// What the scripts of a page find around them, in five parts that are one function. It is
// run before any of them, with `N`, the functions of the machine itself that they are not
// given, and `H`, where the machine finds what it is to call. This part: errors, events,
// and what is common to all nodes.
(function (N, H) {
  'use strict';
  const G = globalThis;
  let document = null;
  const listeners = Symbol(), cached = Symbol(), state = Symbol();
  const hide = (to, all) => {
    for (const key of Reflect.ownKeys(all)) {
      const d = Object.getOwnPropertyDescriptor(all, key);
      d.enumerable = false;
      Object.defineProperty(to, key, d);
    }
    return to;
  };
  const give = all => hide(G, all);
  const report = e => {
    const event = new ErrorEvent('error', { message: 'Uncaught ' + String(e), error: e, cancelable: true });
    if (G.dispatchEvent(event)) console.error('Uncaught', e);
  };
  H.thrown = 0;
  const guard = (f, me, ...args) => {
    try { return f.apply(me, args); } catch (e) { H.thrown++; report(e); }
  };

  // ----- errors -----

  const codes = {
    IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NotFoundError: 8,
    NotSupportedError: 9, InvalidStateError: 11, SyntaxError: 12, SecurityError: 18, NetworkError: 19, AbortError: 20,
    QuotaExceededError: 22, TimeoutError: 23, DataCloneError: 25,
  };
  class DOMException extends Error {
    constructor(message = '', name = 'Error') {
      super(message);
      Object.defineProperty(this, 'name', { value: name, configurable: true });
      Object.defineProperty(this, 'code', { value: codes[name] || 0, configurable: true });
    }
  }
  H.fail = (name, why) => { throw new DOMException(why, name); };

  // ----- events -----

  class Event {
    constructor(type, init = {}) {
      init = init || {};
      Object.defineProperty(this, state, { value: { stopped: false, ended: false, target: null, at: null, phase: 0, path: [], prevented: false, trusted: false } });
      this.type = String(type);
      this.bubbles = !!init.bubbles;
      this.cancelable = !!init.cancelable;
      this.composed = !!init.composed;
      this.timeStamp = performance.now();
    }
    get target() { return this[state].target; }
    get srcElement() { return this[state].target; }
    get currentTarget() { return this[state].at; }
    get eventPhase() { return this[state].phase; }
    get defaultPrevented() { return this[state].prevented; }
    get returnValue() { return !this[state].prevented; }
    set returnValue(v) { if (!v) this.preventDefault(); }
    get cancelBubble() { return this[state].stopped; }
    set cancelBubble(v) { if (v) this.stopPropagation(); }
    get isTrusted() { return this[state].trusted; }
    composedPath() { return this[state].path.slice(); }
    stopPropagation() { this[state].stopped = true; }
    stopImmediatePropagation() { this[state].stopped = this[state].ended = true; }
    preventDefault() { if (this.cancelable && !this[state].passive) this[state].prevented = true; }
    initEvent(type, bubbles, cancelable) { this.type = type; this.bubbles = !!bubbles; this.cancelable = !!cancelable; }
  }
  Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
  hide(Event.prototype, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
  const kinds = (name, above, fields) => ({
    [name]: class extends above {
      constructor(type, init) {
        super(type, init);
        for (const key in fields) this[key] = init && init[key] !== undefined ? init[key] : fields[key];
      }
    }
  })[name];
  class CustomEvent extends Event {
    constructor(type, init) { super(type, init); this.detail = init && init.detail !== undefined ? init.detail : null; }
    initCustomEvent(type, bubbles, cancelable, detail) { this.initEvent(type, bubbles, cancelable); this.detail = detail; }
  }
  const UIEvent = kinds('UIEvent', Event, { view: null, detail: 0 });
  const keysHeld = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
  const MouseEvent = kinds('MouseEvent', UIEvent, {
    ...keysHeld, clientX: 0, clientY: 0, pageX: 0, pageY: 0, offsetX: 0, offsetY: 0, screenX: 0, screenY: 0,
    movementX: 0, movementY: 0, button: 0, buttons: 0, relatedTarget: null,
  });
  const modified = { getModifierState(k) { return !!this[k.toLowerCase() + 'Key']; } };
  hide(MouseEvent.prototype, { get x() { return this.clientX; }, get y() { return this.clientY; }, get which() { return this.button + 1; }, ...modified });
  const PointerEvent = kinds('PointerEvent', MouseEvent, { pointerId: 1, width: 1, height: 1, pressure: 0, pointerType: 'mouse', isPrimary: true });
  const WheelEvent = kinds('WheelEvent', MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
  const KeyboardEvent = kinds('KeyboardEvent', UIEvent, { ...keysHeld, key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, which: 0, charCode: 0 });
  hide(KeyboardEvent.prototype, modified);
  const FocusEvent = kinds('FocusEvent', UIEvent, { relatedTarget: null });
  const InputEvent = kinds('InputEvent', UIEvent, { data: null, inputType: '', isComposing: false, dataTransfer: null });
  const more = {
    CompositionEvent: { data: '' }, MessageEvent: { data: null, origin: '', lastEventId: '', source: null, ports: [] },
    PopStateEvent: { state: null }, HashChangeEvent: { oldURL: '', newURL: '' },
    ErrorEvent: { message: '', filename: '', lineno: 0, colno: 0, error: null }, PromiseRejectionEvent: { promise: null, reason: undefined },
    ProgressEvent: { lengthComputable: false, loaded: 0, total: 0 },
    StorageEvent: { key: null, oldValue: null, newValue: null, url: '', storageArea: null }, PageTransitionEvent: { persisted: false },
    TransitionEvent: { propertyName: '', elapsedTime: 0, pseudoElement: '' }, AnimationEvent: { animationName: '', elapsedTime: 0, pseudoElement: '' },
    SubmitEvent: { submitter: null }, BeforeUnloadEvent: {}, CloseEvent: { wasClean: false, code: 0, reason: '' },
    ClipboardEvent: { clipboardData: null }, DragEvent: { dataTransfer: null }, TouchEvent: { touches: [], targetTouches: [], changedTouches: [] },
    MediaQueryListEvent: { media: '', matches: false }, ToggleEvent: { oldState: '', newState: '' }, SecurityPolicyViolationEvent: {}, FormDataEvent: { formData: null },
  };
  const eventKinds = { Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, WheelEvent, KeyboardEvent, FocusEvent, InputEvent };
  for (const name in more) eventKinds[name] = kinds(name, name === 'DragEvent' ? MouseEvent : Event, more[name]);
  give(eventKinds);
  const { ErrorEvent, MessageEvent } = eventKinds;

  // The windows of the pages in frames with no address of their own, and those pages by what
  // has been made for them.
  const pagesIn = new WeakMap(), madeFor = new WeakMap();
  let anyFrames = false, anyShades = false;
  const pageOf = n => { const top = N.root(n); return top === document ? document : pagesIn.has(top) ? top : madeFor.get(n) ?? document; };
  // The place in the shadow of its parent that a node is put in.
  const slotOf = n => {
    const up = n.parentNode, shade = up && up.nodeType === 1 && up.localName !== 'template' && (n.nodeType === 1 || n.nodeType === 3) && N.inner(up);
    if (!shade) return null;
    const name = n.nodeType === 1 && n.getAttribute('slot') || '';
    for (const s of shade.querySelectorAll('slot')) if ((s.getAttribute('name') || '') === name) return s;
    return null;
  };
  // What `at` is to one who stands at `to` and does not see into shadows.
  const seenFrom = (at, to) => {
    for (;;) {
      if (!(at instanceof Node)) return at;
      const top = N.root(at), host = N.hostOf(top);
      if (!host) return at;
      for (let up = to instanceof Node ? N.root(to) : null; up;) {
        if (up === top) return at;
        const h = N.hostOf(up);
        up = h && N.root(h);
      }
      at = host;
    }
  };
  const above = (at, event, first) => {
    if (at === G || !at) return null;
    if (at === document) return G;
    if (!(at instanceof Node)) return at[state]?.up ?? null;
    if (anyShades) {
      const host = at.nodeType === 11 && N.hostOf(at);
      if (host) return !event.composed && N.root(first) === at ? null : host;
      const slot = slotOf(at);
      if (slot) return slot;
    }
    return at.parentNode || pagesIn.get(at) || null;
  };
  const keep = at => {
    if (!at[listeners]) Object.defineProperty(at, listeners, { value: { all: new Map(), on: Object.create(null) } });
    return at[listeners];
  };
  // What `onclick` and its like in the markup say, made into a function the first time.
  const forWindow = /^(blur|error|focus|load|resize|scroll|afterprint|beforeprint|beforeunload|hashchange|languagechange|message|messageerror|offline|online|pagehide|pageshow|popstate|rejectionhandled|storage|unhandledrejection|unload)$/;
  const own = (at, type) => {
    const on = 'on' + type;
    const held = at[listeners];
    if (held && on in held.on) return held.on[on];
    // Those of the window may be written on the body.
    const from = at === G ? forWindow.test(type) && document ? document.body : null : at;
    if (!(from instanceof Element) || !from.hasAttribute(on) || at !== G && from.localName === 'body' && forWindow.test(type)) return null;
    let f = null;
    // The page, the form and the element itself lie round what is written there.
    try { f = Function(`with (this.ownerDocument || {}) { with (this.form || {}) { with (this) { return function on${type}(${at === G && type === 'error' ? 'event, source, lineno, colno, error' : 'event'}) {\n${from.getAttribute(on)}\n} } } }`).call(from); } catch (e) { report(e); }
    keep(at).on[on] = f;
    return f;
  };
  // `down` for those who want to hear of it on its way to where it happened.
  const tell = (event, at, phase, down) => {
    const s = event[state];
    s.at = at;
    s.phase = phase;
    const held = at[listeners];
    // Those that are added while they are told hear of the next, not of this.
    const live = held && held.all.get(event.type), all = live && live.slice();
    if (!down) {
      const f = own(at, event.type);
      if (typeof f === 'function') {
        const got = event.type === 'error' && at === G
          ? guard(f, at, event.message, event.filename, event.lineno, event.colno, event.error)
          : guard(f, at, event);
        if (got === false) event.preventDefault();
      }
    }
    if (!all) return;
    for (const one of all) {
      if (s.ended) return;
      if (one.gone || down !== one.capture) continue;
      if (one.once) {
        one.gone = true;
        live.splice(live.indexOf(one), 1);
      }
      s.passive = one.passive;
      if (typeof one.f === 'function') guard(one.f, at, event);
      else if (one.f && typeof one.f.handleEvent === 'function') guard(one.f.handleEvent, one.f, event);
      s.passive = false;
    }
  };
  // As it is told where there are shadows: those outside one only know what casts it.
  const throughShades = (event, s, first, path) => {
    const other = event.relatedTarget ?? null;
    let steps = path.map(at => ({ at, seen: seenFrom(first, at), other: other && seenFrom(other, at) }));
    if (other) {
      const end = steps.findIndex(p => p.seen === p.other);
      if (end > 0) steps = steps.slice(0, end);
      s.path = steps.map(p => p.at);
    }
    const one = (p, down) => {
      if (s.stopped) return;
      const here = p.at === p.seen;
      if (!down && !here && !event.bubbles) return;
      s.target = p.seen;
      if (other) event.relatedTarget = p.other;
      tell(event, p.at, here ? 2 : down ? 1 : 3, down);
    };
    for (let i = steps.length - 1; i >= 0; i--) one(steps[i], true);
    for (const p of steps) one(p, false);
    const last = steps[steps.length - 1];
    // One that has never been told outside a shadow keeps what is in there to itself.
    s.target = last.seen instanceof Node && N.hostOf(N.root(last.seen)) ? null : last.seen;
    if (other) event.relatedTarget = s.target && last.other;
    s.at = null;
    s.phase = 0;
    s.path = [];
    return !s.prevented;
  };
  const captures = how => typeof how === 'object' && how ? !!how.capture : !!how;
  class EventTarget {
    addEventListener(type, f, how) {
      if (!f) return;
      const at = this ?? G, capture = captures(how);
      const { once = false, passive = false, signal } = typeof how === 'object' && how || {};
      if (signal && signal.aborted) return;
      const all = keep(at).all;
      let list = all.get(type = String(type));
      if (!list) all.set(type, list = []);
      if (list.some(l => l.f === f && l.capture === capture)) return;
      list.push({ f, capture, once: !!once, passive: !!passive, gone: false });
      if (signal) signal.addEventListener('abort', () => at.removeEventListener(type, f, capture));
    }
    removeEventListener(type, f, how) {
      const at = this ?? G, capture = captures(how);
      const list = at[listeners] && at[listeners].all.get(String(type));
      if (!list) return;
      const i = list.findIndex(l => l.f === f && l.capture === capture);
      if (i >= 0) {
        list[i].gone = true;
        list.splice(i, 1);
      }
    }
    dispatchEvent(event) {
      const at = this ?? G;
      const s = event && event[state];
      if (!s) throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.");
      s.target = at;
      s.stopped = s.ended = false;
      const path = [];
      for (let up = at; up; up = above(up, event, at)) {
        path.push(up);
        // The page does not hear of what has been loaded in it.
        if (up === document && event.type === 'load') break;
      }
      s.path = path;
      if (anyShades && at instanceof Node && path.some(p => p.nodeType === 11)) return throughShades(event, s, at, path);
      for (let i = path.length - 1; i > 0 && !s.stopped; i--) tell(event, path[i], 1, true);
      if (!s.stopped) tell(event, at, 2, true);
      if (!s.stopped) tell(event, at, 2, false);
      if (event.bubbles) for (let i = 1; i < path.length && !s.stopped; i++) tell(event, path[i], 3, false);
      s.at = null;
      s.phase = 0;
      s.path = [];
      return !s.prevented;
    }
  }
  const handlers = (proto, names) => {
    for (const name of names.split(' ')) {
      if (!name) continue;
      Object.defineProperty(proto, 'on' + name, {
        get() { return own(this ?? G, name); },
        set(f) { keep(this ?? G).on['on' + name] = typeof f === 'function' || typeof f === 'object' ? f : null; },
        configurable: true, enumerable: true,
      });
    }
  };

  // ----- nodes -----

  class Node extends EventTarget {
    constructor() { super(); throw new TypeError('Illegal constructor'); }
  }
  N.common(Node.prototype);
  const nodeKinds = {
    ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8,
    DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_DISCONNECTED: 1,
    DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8,
    DOCUMENT_POSITION_CONTAINED_BY: 16, DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32,
  };
  hide(Node, nodeKinds);
  hide(Node.prototype, nodeKinds);
  const asNode = x => x instanceof Node ? x : N.make(3, String(x));
  const nodes = all => {
    if (all.length === 1) return asNode(all[0]);
    const f = N.make(11, '');
    for (const x of all) f.appendChild(asNode(x));
    return f;
  };
  const isText = n => n.nodeType === 3 || n.nodeType === 8;
  hide(Node.prototype, {
    get ownerDocument() { return this === document || pagesIn.has(this) ? null : anyFrames ? pageOf(this) : document; },
    get baseURI() { return document.baseURI; },
    get textContent() { return this.nodeType === 9 ? null : N.text(this); },
    set textContent(v) { N.setText(this, v); },
    get nodeValue() { return isText(this) ? N.text(this) : null; },
    set nodeValue(v) { if (isText(this)) N.setText(this, v); },
    replaceChild(a, b) {
      if (a === b) return b;
      this.insertBefore(a, b);
      return this.removeChild(b);
    },
    cloneNode(deep = false) { return upgradeAll(N.copy(this, deep)); },
    normalize() {
      for (let at = this.firstChild; at;) {
        const next = at.nextSibling;
        if (at.nodeType === 3) {
          if (!at.data) this.removeChild(at);
          else if (next && next.nodeType === 3) {
            at.data += next.data;
            this.removeChild(next);
            continue;
          }
        } else at.normalize();
        at = next;
      }
    },
    isSameNode(o) { return this === o; },
    isEqualNode(o) { return !!o && this.nodeType === o.nodeType && (this.outerHTML || this.data) === (o.outerHTML || o.data); },
    compareDocumentPosition(o) { return N.order(this, o); },
    getRootNode(how) {
      let top = N.root(this);
      while (how && how.composed && N.hostOf(top)) top = N.root(N.hostOf(top));
      return top;
    },
    lookupNamespaceURI() { return null; },
    isDefaultNamespace() { return true; },
  });
  const Parent = {
    append(...all) { if (all.length) this.appendChild(nodes(all)); },
    prepend(...all) { if (all.length) this.insertBefore(nodes(all), this.firstChild); },
    replaceChildren(...all) {
      const made = all.length ? nodes(all) : null;
      while (this.firstChild) this.removeChild(this.firstChild);
      if (made) this.appendChild(made);
    },
  };
  const Child = {
    before(...all) { if (this.parentNode && all.length) this.parentNode.insertBefore(nodes(all), this); },
    after(...all) { if (this.parentNode && all.length) this.parentNode.insertBefore(nodes(all), this.nextSibling); },
    replaceWith(...all) {
      const at = this.parentNode;
      if (!at) return;
      const next = this.nextSibling, made = all.length ? nodes(all) : null;
      if (this.parentNode === at && made !== this) at.removeChild(this);
      if (made) at.insertBefore(made, next && next.parentNode === at ? next : null);
    },
  };
  class CharacterData extends Node {
    get data() { return N.text(this); }
    set data(v) { N.setText(this, v); }
    get length() { return this.data.length; }
    substringData(a, n) { return this.data.substr(a, n); }
    appendData(s) { this.data += s; }
    insertData(a, s) { const d = this.data; this.data = d.slice(0, a) + s + d.slice(a); }
    deleteData(a, n) { const d = this.data; this.data = d.slice(0, a) + d.slice(a + n); }
    replaceData(a, n, s) { const d = this.data; this.data = d.slice(0, a) + s + d.slice(a + n); }
  }
  hide(CharacterData.prototype, Child);
  const said = (name, kind) => {
    const C = { [name]: function (s = '') { return N.make(kind, String(s)); } }[name];
    C.prototype = Object.create(CharacterData.prototype, { constructor: { value: C, writable: true, configurable: true } });
    return Object.setPrototypeOf(C, CharacterData);
  };
  const Text = said('Text', 3), Comment = said('Comment', 8);
  hide(Text.prototype, {
    get wholeText() { return this.data; },
    splitText(at) {
      const rest = N.make(3, this.data.slice(at));
      this.data = this.data.slice(0, at);
      if (this.parentNode) this.parentNode.insertBefore(rest, this.nextSibling);
      return rest;
    },
  });

  // A list as it was when it was asked for.
  class NodeList {
    item(i) { return this[i] ?? null; }
    namedItem(name) {
      for (const el of this) if (el.id === name || el.getAttribute('name') === name) return el;
      return null;
    }
  }
  Object.setPrototypeOf(NodeList.prototype, Array.prototype);
  class HTMLCollection extends NodeList { }
  class HTMLOptionsCollection extends HTMLCollection { }
  N.lists(NodeList.prototype);
  const none = Object.setPrototypeOf([], NodeList.prototype);
  // A list that is always as the page is: found anew when it has changed.
  const live = (find, more, kind = HTMLCollection) => {
    let all = null, at = -1;
    const now = () => { const v = N.version(); if (v !== at) { all = Object.setPrototypeOf(find(), kind.prototype); at = v; } return all; };
    const named = k => typeof k === 'string' && k && !/^\d+$/.test(k) ? now().find(e => e.id === k || e.getAttribute('name') === k) : undefined;
    return new Proxy(none, {
      get: (_, k) => { if (more && k in more) return more[k]; const t = now(); return k in t ? t[k] : named(k); },
      has: (_, k) => k in now() || !!named(k),
      ownKeys: () => Reflect.ownKeys(now()),
      getOwnPropertyDescriptor: (_, k) => { const d = Reflect.getOwnPropertyDescriptor(now(), k); if (d && k !== 'length') d.configurable = true; return d; },
      getPrototypeOf: () => kind.prototype,
      set: (_, k, v) => { if (more) more.put(k, v); return !!more; },
    });
  };

  for (const name of ['getElementsByTagName', 'getElementsByClassName']) {
    const find = Node.prototype[name];
    Node.prototype[name] = { [name](what) { what = String(what); return live(() => find.call(this, what)); } }[name];
  }

  // ----- words in an attribute -----

  const words = list => { const v = list.value; return v ? [...new Set(v.split(/[\t\n\f\r ]+/).filter(Boolean))] : []; };
  const check = w => {
    w = String(w);
    if (!w) throw new DOMException('The token provided must not be empty.', 'SyntaxError');
    if (/\s/.test(w)) throw new DOMException(`The token provided ('${w}') contains HTML space characters, which are not valid in tokens.`, 'InvalidCharacterError');
    return w;
  };
  class DOMTokenList {
    constructor(el, attr) { Object.defineProperty(this, state, { value: [el, attr] }); }
    get value() { return this[state][0].getAttribute(this[state][1]) || ''; }
    set value(v) { this[state][0].setAttribute(this[state][1], v); }
    get length() { return words(this).length; }
    item(i) { return words(this)[i] ?? null; }
    contains(w) { return words(this).includes(String(w)); }
    add(...all) {
      const have = words(this), n = have.length;
      for (const w of all.map(check)) if (!have.includes(w)) have.push(w);
      if (have.length !== n) this.value = have.join(' ');
    }
    remove(...all) {
      all = all.map(check);
      const have = words(this), left = have.filter(w => !all.includes(w));
      if (left.length !== have.length) this.value = left.join(' ');
    }
    toggle(w, on) {
      const has = this.contains(w = check(w));
      if (on === undefined) on = !has;
      if (on && !has) this.add(w);
      if (!on && has) this.remove(w);
      return !!on;
    }
    replace(a, b) {
      const have = words(this), at = have.indexOf(check(a));
      if (at < 0) return false;
      have[at] = check(b);
      this.value = [...new Set(have)].join(' ');
      return true;
    }
    supports() { return true; }
    forEach(f, me) { words(this).forEach((w, i) => f.call(me, w, i, this)); }
    keys() { return words(this).keys(); }
    values() { return words(this).values(); }
    entries() { return words(this).entries(); }
    [Symbol.iterator]() { return words(this).values(); }
    toString() { return this.value; }
  }
  // What belongs to an element and is made the first time it is asked for.
  const hold = (el, name, make) => {
    if (!el[cached]) Object.defineProperty(el, cached, { value: {} });
    const all = el[cached];
    return all[name] || (all[name] = make());
  };

  // ----- style in an attribute -----

  const dashed = name => name === 'cssFloat' ? 'float' : name.startsWith('--') ? name
    : name.replace(/[A-Z]/g, c => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
  // `free` is for what stands in a rule that has other names than those of properties.
  const readStyle = (text, free = false) => {
    const all = new Map();
    let from = 0, deep = 0, quote = '';
    const take = part => {
      const at = part.indexOf(':');
      if (at < 1) return;
      let name = part.slice(0, at).trim(), value = part.slice(at + 1).trim(), hard = '';
      if (!name.startsWith('--')) name = name.toLowerCase();
      if (/!\s*important$/i.test(value)) {
        hard = 'important';
        value = value.replace(/\s*!\s*important$/i, '');
      }
      if (value) {
        if (!free && !N.isCss(name, value)) return;
        all.delete(name);
        all.set(name, [value, hard]);
      }
    };
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (quote) {
        if (c === '\\') i++;
        else if (c === quote) quote = '';
      } else if (c === '"' || c === "'") quote = c;
      else if (c === '(') deep++;
      else if (c === ')') deep--;
      else if (c === ';' && deep <= 0) {
        take(text.slice(from, i));
        from = i + 1;
      }
    }
    take(text.slice(from));
    return all;
  };
  const writeStyle = all => {
    let out = '';
    for (const [k, [v, hard]] of all) out += (out ? ' ' : '') + k + ': ' + v + (hard ? ' !important;' : ';');
    return out;
  };
  const styles = d => {
    const s = d[state], text = s.get();
    if (text !== s.text || !s.all) {
      s.text = text;
      s.all = readStyle(text, s.free);
    }
    return s.all;
  };
  const styleProxy = {
    get(t, k) {
      if (typeof k === 'symbol' || k in t) return Reflect.get(t, k, t);
      return /^\d+$/.test(k) ? t.item(+k) : t.getPropertyValue(dashed(k));
    },
    set(t, k, v) {
      if (typeof k === 'symbol' || k === 'cssText') t[k] = v;
      else t.setProperty(dashed(k), v);
      return true;
    },
    has(t, k) { return k in t || typeof k === 'string' && /^[a-z-]+$/i.test(k); },
  };
  class CSSStyleDeclaration {
    constructor(get, set, free = false) {
      Object.defineProperty(this, state, { value: { get, set, free, text: null, all: null } });
      return new Proxy(this, styleProxy);
    }
    get cssText() { return writeStyle(styles(this)); }
    set cssText(v) { this[state].set(writeStyle(readStyle(String(v)))); }
    get length() { return styles(this).size; }
    get parentRule() { return null; }
    item(i) { return [...styles(this).keys()][i] ?? ''; }
    getPropertyValue(name) {
      name = String(name);
      const all = styles(this), plain = name.startsWith('--') ? name : name.toLowerCase(), v = all.get(plain);
      if (v || name.startsWith('--') || !all.size) return v ? v[0] : '';
      const own = H.logicalName(plain), mine = H.partsOf(plain);
      if (own !== plain && all.has(own)) return all.get(own)[0];
      // Said by a shorter name, the last one that does.
      let said = '';
      for (const [k, [value]] of all) if (H.logicalName(k) === own) said = value; else if (k !== plain && H.partsOf(k)?.includes(own)) said = H.partOf(k, value, own);
      if (said || !mine) return said;
      const each = mine.map(k => this.getPropertyValue(k));
      return each.includes('') || !/^(margin|padding|inset|overflow|gap|scroll|place|border-(width|style|color|radius))/.test(plain) ? '' : H.shortest(each);
    }
    getPropertyPriority(name) { const v = styles(this).get(name); return v ? v[1] : ''; }
    setProperty(name, value, hard = '') {
      const all = styles(this);
      name = name.startsWith('--') ? name : name.toLowerCase();
      value = value === null || value === undefined ? '' : String(value).trim();
      const had = all.get(name);
      const covered = H.partsOf(name);
      if (!value) {
        const gone = covered ? covered.filter(k => all.delete(k)).length : 0;
        if (!all.delete(name) && !gone) return;
      } else {
        if (had && had[0] === value && had[1] === (hard || '')) return;
        if (hard && !/^important$/i.test(hard) || !this[state].free && !N.isCss(name, value)) return;
        // What a shorter name says comes after what was said of its parts.
        if (covered) { for (const k of covered) all.delete(k); all.delete(name); }
        all.set(name, [value, hard ? 'important' : '']);
      }
      const s = this[state];
      s.text = writeStyle(all);
      s.set(s.text);
    }
    removeProperty(name) { const old = this.getPropertyValue(name); this.setProperty(name, ''); return old; }
    [Symbol.iterator]() { return styles(this).keys(); }
  }
