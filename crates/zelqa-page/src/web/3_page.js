  // SPDX-License-Identifier: Apache-2.0
  // The third part: those who watch the page, the document itself, and its sheets.

  const watchers = new Set();
  let telling = false;
  const record = (at, type, what, name) => {
    if (!watchers.size) return;
    for (const w of watchers) {
      for (const [target, how] of w[state].at) {
        if (target !== at && !(how.subtree && target.contains(at)) || !how[type]) continue;
        if (name && how.attributeFilter && !how.attributeFilter.includes(name)) continue;
        w[state].got.push({ type, target: at, addedNodes: none, removedNodes: none, previousSibling: null, nextSibling: null, attributeName: null, attributeNamespace: null, oldValue: null, ...what });
        break;
      }
    }
    if (telling) return;
    telling = true;
    queueMicrotask(() => {
      telling = false;
      for (const w of [...watchers]) {
        const got = w.takeRecords();
        if (got.length) guard(w[state].f, w, got, w);
      }
    });
  };
  const asList = all => Object.setPrototypeOf(all, NodeList.prototype);
  H.added = (to, all, before, next) => record(to, 'childList', { addedNodes: asList(all), previousSibling: before, nextSibling: next });
  H.removed = (from, one, before, next) => record(from, 'childList', { removedNodes: asList([one]), previousSibling: before, nextSibling: next });
  H.said = (at, old) => record(at, 'characterData', { oldValue: old });
  H.parsed = (one, observed, own) => {
    if (own && !mine(one).risen) {
      upgrade(one);
      joined(one);
    }
    if (observed) record(one.parentNode, 'childList', { addedNodes: asList([one]), previousSibling: one.previousSibling });
  };
  class MutationObserver {
    constructor(f) { Object.defineProperty(this, state, { value: { f, at: new Map(), got: [] } }); }
    observe(at, how = {}) {
      if (!(at instanceof Node)) throw new TypeError("Failed to execute 'observe' on 'MutationObserver': parameter 1 is not of type 'Node'.");
      how = { ...how };
      if (how.attributes === undefined && (how.attributeFilter || how.attributeOldValue)) how.attributes = true;
      if (how.characterData === undefined && how.characterDataOldValue) how.characterData = true;
      this[state].at.set(at, how);
      watchers.add(this);
      N.observed(true);
    }
    disconnect() {
      this[state].at.clear();
      this[state].got = [];
      watchers.delete(this);
      N.observed(watchers.size > 0);
    }
    takeRecords() { const got = this[state].got; this[state].got = []; return got; }
  }
  const lookers = new Set(), sizers = new Set();
  const margin = (text, i, of) => {
    const all = String(text || '0px').trim().split(/\s+/);
    const v = all[i] ?? all[i % 2] ?? all[0];
    return v.endsWith('%') ? parseFloat(v) * of / 100 : parseFloat(v) || 0;
  };
  class IntersectionObserver {
    constructor(f, how) {
      how = how || {};
      Object.defineProperty(this, state, { value: { f, at: new Map() } });
      this.root = how.root ?? null;
      this.rootMargin = how.rootMargin || '0px';
      this.thresholds = [].concat(how.threshold ?? 0);
    }
    observe(el) { if (!this[state].at.has(el)) this[state].at.set(el, null); lookers.add(this); N.wake(0); }
    unobserve(el) { this[state].at.delete(el); }
    disconnect() { this[state].at.clear(); lookers.delete(this); }
    takeRecords() { return []; }
  }
  class ResizeObserver {
    constructor(f) { Object.defineProperty(this, state, { value: { f, at: new Map() } }); }
    observe(el) { if (!this[state].at.has(el)) this[state].at.set(el, null); sizers.add(this); N.wake(0); }
    unobserve(el) { this[state].at.delete(el); }
    disconnect() { this[state].at.clear(); sizers.delete(this); }
  }
  // What is seen of the page, told to those who asked of it: when it has been laid out,
  // and when it is scrolled.
  H.look = () => {
    if (!N.isLaid()) return;
    const [w, h, down] = N.view();
    for (const o of [...lookers]) {
      const got = [];
      const top = -margin(o.rootMargin, 0, h), right = w + margin(o.rootMargin, 1, w), bottom = h + margin(o.rootMargin, 2, h), left = -margin(o.rootMargin, 3, w);
      for (const [el, was] of o[state].at) {
        const p = el.isConnected ? N.place(el) : null;
        const r = p ? new DOMRect(p[0], p[1] - down, p[2], p[3]) : new DOMRect();
        const x = Math.max(left, r.left), y = Math.max(top, r.top), x2 = Math.min(right, r.right), y2 = Math.min(bottom, r.bottom);
        const inside = !!p && x2 >= x && y2 >= y;
        const part = !inside ? 0 : r.width * r.height ? (x2 - x) * (y2 - y) / (r.width * r.height) : 1;
        const step = inside ? o.thresholds.filter(t => part >= t).length : -1;
        if (step === was) continue;
        o[state].at.set(el, step);
        got.push({
          target: el, isIntersecting: step > 0, intersectionRatio: part, boundingClientRect: r, time: performance.now(),
          intersectionRect: inside ? new DOMRect(x, y, x2 - x, y2 - y) : new DOMRect(), rootBounds: new DOMRect(left, top, right - left, bottom - top),
        });
      }
      if (got.length) guard(o[state].f, o, got, o);
    }
    for (const o of [...sizers]) {
      const got = [];
      for (const [el, was] of o[state].at) {
        const [, , width, height] = place(el), now = width + 'x' + height;
        if (now === was) continue;
        o[state].at.set(el, now);
        const size = [{ inlineSize: width, blockSize: height }];
        got.push({ target: el, contentRect: new DOMRect(0, 0, width, height), borderBoxSize: size, contentBoxSize: size, devicePixelContentBoxSize: size });
      }
      if (got.length) guard(o[state].f, o, got, o);
    }
  };

  // ----- the document -----

  class Document extends Node { }
  hide(Document.prototype, Parent);
  const jar = new Map();
  const takeCookie = v => {
    const [pair, ...rest] = String(v).split(';');
    const at = pair.indexOf('='), name = at < 0 ? '' : pair.slice(0, at).trim();
    const how = Object.fromEntries(rest.map(r => { const [a, b = ''] = r.split('='); return [a.trim().toLowerCase(), b.trim()]; }));
    const over = 'max-age' in how ? +how['max-age'] <= 0 : 'expires' in how && Date.parse(how.expires) < Date.now();
    if (over) jar.delete(name); else jar.set(name, pair.slice(at + 1).trim());
  };
  const oldNames = { Events: 'Event', HTMLEvents: 'Event', MouseEvents: 'MouseEvent', UIEvents: 'UIEvent' };
  let ready = 'loading', current = null;
  hide(Document.prototype, {
    createElement(tag) {
      tag = String(tag);
      if (!/^[A-Za-z_:][^\s>\/]*$/.test(tag)) throw new DOMException(`Failed to execute 'createElement' on 'Document': The tag name provided ('${tag}') is not a valid name.`, 'InvalidCharacterError');
      const el = N.make(1, tag.toLowerCase());
      if (registry.size) upgrade(el);
      return el;
    },
    createElementNS(space, tag) {
      space = space === null || space === undefined ? '' : String(space);
      if (space === spaceOf.html) return this.createElement(tag);
      const el = N.make(1, String(tag), true);
      if (space !== spaceOf.svg) {
        N.space(el, space);
        Object.setPrototypeOf(el, Element.prototype);
      }
      return el;
    },
    createTextNode(s) { return N.make(3, String(s)); },
    createComment(s) { return N.make(8, String(s)); },
    createDocumentFragment() { return N.make(11, ''); },
    createEvent(name) { return new (eventKinds[name] || eventKinds[oldNames[name]] || Event)(''); },
    createAttribute(name) { return { name, value: '' }; },
    createRange() { return new Range(); },
    createTreeWalker(root, what = -1, filter = null) { return new TreeWalker(root, what, filter); },
    createNodeIterator(root, what = -1, filter = null) {
      const w = new TreeWalker(root, what, filter);
      let first = true;
      return {
        root, detach() { },
        nextNode() {
          const begins = first;
          first = false;
          return begins && w.fits(root) === 1 ? root : w.nextNode();
        },
      };
    },
    importNode(n, deep) { return n.cloneNode(deep); },
    adoptNode(n) { n.remove(); return n; },
    getElementById(id) { return N.byId(String(id)); },
    getElementsByName(name) { return this.querySelectorAll(`[name="${CSS.escape(name)}"]`); },
    get documentElement() { return this.children.find(e => e.localName === 'html') ?? this.firstElementChild; },
    get head() { return this.querySelector('head'); },
    get body() { return this.querySelector('body'); },
    set body(v) { this.body.replaceWith(v); },
    get title() { const t = this.querySelector('title'); return t ? t.textContent.trim().replace(/\s+/g, ' ') : ''; },
    set title(v) {
      let t = this.querySelector('title');
      if (!t && this.head) t = this.head.appendChild(N.make(1, 'title'));
      if (t) t.textContent = v;
    },
    get forms() { return this.querySelectorAll('form'); },
    get images() { return this.querySelectorAll('img'); },
    get links() { return this.querySelectorAll('a[href],area[href]'); },
    get scripts() { return this.querySelectorAll('script'); },
    get embeds() { return none; },
    get anchors() { return this.querySelectorAll('a[name]'); },
    get all() { return this.querySelectorAll('*'); },
    get styleSheets() { return this.querySelectorAll('style,link[rel~=stylesheet]').map(sheetOf); },
    get readyState() { return ready; },
    get currentScript() { return current; },
    get defaultView() { return G; },
    get location() { return location; },
    set location(v) { location.href = v; },
    get URL() { return location.href; },
    get documentURI() { return location.href; },
    get baseURI() {
      const b = this.querySelector('base[href]');
      try { return b ? new URL(b.getAttribute('href'), location.href).href : location.href; } catch { return location.href; }
    },
    get domain() { return location.hostname; },
    set domain(v) { },
    referrer: '', characterSet: 'UTF-8', charset: 'UTF-8', inputEncoding: 'UTF-8', contentType: 'text/html', get compatMode() { return this === document && N.isOld() ? 'BackCompat' : 'CSS1Compat'; },
    doctype: { name: 'html', nodeType: 10, publicId: '', systemId: '' }, hidden: false, visibilityState: 'visible', designMode: 'off',
    fullscreenElement: null, fullscreenEnabled: false, pictureInPictureEnabled: false, prerendering: false,
    hasFocus() { return true; },
    get activeElement() { const f = N.focused(); return f ? seenFrom(f, this) : this.body; },
    get scrollingElement() { return this.documentElement; },
    get dir() { return this.documentElement.dir; },
    get cookie() { const kept = N.cookies(); if (kept !== null) return kept; return [...jar].map(([k, v]) => k ? k + '=' + v : v).join('; '); },
    set cookie(v) { if (!N.takeCookie(String(v))) takeCookie(v); },
    write(...all) {
      const made = N.read(all.join(''), current?.isConnected ? current.parentNode : this.body), scripts = made.querySelectorAll('script');
      if (current && current.isConnected) current.parentNode.insertBefore(made, current.nextSibling);
      else if (this.body) this.body.appendChild(made);
      // Those written this way run in their turn, unlike what `innerHTML` brings.
      for (const s of scripts) N.script(s, true);
    },
    writeln(...all) { this.write(...all, '\n'); },
    open() { return this; },
    close() { },
    elementFromPoint(x, y) { const e = N.under(x, y + N.view()[2]); return e && seenFrom(e, this); },
    elementsFromPoint(x, y) { const all = []; for (let e = this.elementFromPoint(x, y); e; e = e.parentElement) all.push(e); return all; },
    execCommand() { return false; },
    queryCommandSupported() { return false; },
    getSelection() { return G.getSelection(); },
    exitFullscreen() { return Promise.resolve(); },
    startViewTransition(f) { const done = Promise.resolve().then(typeof f === 'function' ? f : f?.update); return { finished: done, ready: done, updateCallbackDone: done, skipTransition() { } }; },
    getAnimations() { return []; },
    get implementation() { return { hasFeature: () => true, createHTMLDocument: (t = '') => detached(`<title>${t}</title><body></body>`), createDocument: (space, name, type) => { const doc = detachedXml('<a/>', space === spaceOf.html ? 'application/xhtml+xml' : space === spaceOf.svg ? 'image/svg+xml' : 'application/xml'); doc.firstChild.remove(); if (name) doc.appendChild(document.createElementNS(space, name)); return doc; } }; },
    get fonts() { return fonts; },
    get timeline() { return { currentTime: performance.now() }; },
    get adoptedStyleSheets() { return mine(this).sheets || (mine(this).sheets = []); },
    set adoptedStyleSheets(all) { mine(this).sheets = all; adopt(this, all); },
  });
  handlers(Document.prototype, events + ' readystatechange visibilitychange selectionchange DOMContentLoaded');
  const fonts = hide(new EventTarget(), {
    status: 'loaded', size: 0, check: () => true, load: () => Promise.resolve([]), add() { return this; }, delete() { return false; }, clear() { }, has() { return false; }, forEach() { },
    get ready() { return Promise.resolve(fonts); }, [Symbol.iterator]: () => [][Symbol.iterator](),
  });
  const apart = {};
  // A page of its own, that is not shown: a fragment that does what a document does.
  const detached = markup => {
    const doc = N.readPage(markup), top = doc.querySelector('html');
    const all = {};
    for (const name of ['createElement', 'createElementNS', 'createTextNode', 'createComment', 'createDocumentFragment', 'createRange', 'createTreeWalker', 'createNodeIterator', 'importNode', 'adoptNode']) all[name] = (...a) => document[name](...a);
    return hide(doc, {
      ...apart, ...all, get documentElement() { return top; }, get head() { return top.querySelector('head'); }, get body() { return top.querySelector('body'); },
      get title() { return (top.querySelector('title')?.textContent ?? '').trim().replace(/\s+/g, ' '); },
      set title(v) { let t = top.querySelector('title'); if (!t) (this.head ?? top).append(t = this.createElement('title')); t.textContent = v; }, get implementation() { return document.implementation; }, get baseURI() { return document.baseURI; }, defaultView: null, nodeType: 9, nodeName: '#document', contentType: 'text/html', getElementsByTagNameNS(space, n) { return inSpace(doc, space, n); },
    });
  };

  H.detached = detached;
  // One written as XML: names keep their letters, and nothing is filled in.
  const detachedXml = (text, type) => {
    let [doc, wrong] = N.readXml(text);
    const said = wrong => `<parsererror xmlns="${spaceOf.html}" style="display: block; white-space: pre; border: 2px solid #c77; padding: 0 1em 0 1em; margin: 1em; background-color: #fdd; color: black"><h3>This page contains the following errors:</h3><div style="font-family:monospace;font-size:12px">error on line ${wrong[0]} at column ${wrong[1]}: ${wrong[2].replace(/&/g, '&amp;').replace(/</g, '&lt;')}\n</div><h3>Below is a rendering of the page up to the first error.</h3></parsererror>`;
    const top = () => { for (let n = doc.firstChild; n; n = n.nextSibling) if (n.nodeType === 1) return n; return null; };
    if (wrong) {
      if (top()) { const [f] = N.readXml(said(wrong)); top().insertBefore(f.firstChild, top().firstChild); }
      else [doc] = N.readXml(`<html xmlns="${spaceOf.html}"><body>${said(wrong)}</body></html>`);
    }
    const all = {};
    for (const name of ['createElementNS', 'createTextNode', 'createComment', 'createDocumentFragment', 'createRange', 'createTreeWalker', 'createNodeIterator', 'importNode', 'adoptNode', 'evaluate', 'createExpression', 'createNSResolver', 'createAttribute', 'createEvent']) all[name] = (...a) => document[name](...a);
    const inside = name => { const t = top(); return t && t.namespaceURI === spaceOf.html ? t.querySelector(name) : null; };
    hide(doc, {
      ...apart, ...all, createElement: n => document.createElementNS(type === 'application/xhtml+xml' ? spaceOf.html : '', n), createCDATASection: t => document.createTextNode(t),
      createProcessingInstruction: (a, b) => document.createComment(`?${a} ${b}?`),
      get documentElement() { return top(); }, get head() { return inside('head'); }, get body() { return inside('body'); }, contentType: type, title: '', compatMode: 'CSS1Compat', characterSet: 'UTF-8',
      get implementation() { return document.implementation; }, get baseURI() { return document.baseURI; }, get URL() { return document.URL; }, defaultView: null, nodeType: 9, nodeName: '#document', getElementsByTagNameNS(space, n) { return inSpace(doc, space, n); }, get textContent() { return null; },
    });
    anyXml = true;
    xmlPages.set(doc, (/^\ufeff?<\?xml[^>]*\?>/.exec(text) ?? [''])[0]);
    return wrong ? Object.assign(doc, { [unread]: true }) : doc;
  };
  const unread = Symbol();

  // Going through a tree. `fits` says 1 for what is wanted, 2 for what is passed by with
  // all that is in it, and 3 for what is passed by itself.
  class TreeWalker {
    constructor(root, what, filter) { this.root = this.currentNode = root; this.whatToShow = what; this.filter = filter; }
    fits(n) {
      if (!(this.whatToShow >>> 0 & 1 << n.nodeType - 1)) return 3;
      const f = this.filter;
      return !f ? 1 : typeof f === 'function' ? f(n) : f.acceptNode(n);
    }
    nextNode() {
      let at = this.currentNode, how = 1;
      for (; ;) {
        let next = how === 2 ? null : at.firstChild;
        while (!next) {
          if (!at || at === this.root) return null;
          next = at.nextSibling;
          if (!next) at = at.parentNode;
        }
        at = next;
        how = this.fits(at);
        if (how === 1) return this.currentNode = at;
      }
    }
    previousNode() {
      let at = this.currentNode;
      while (at && at !== this.root) {
        let before = at.previousSibling;
        while (before && before.lastChild) before = before.lastChild;
        at = before || at.parentNode;
        if (at && this.fits(at) === 1) return this.currentNode = at;
      }
      return null;
    }
    parentNode() {
      for (let at = this.currentNode; at && at !== this.root;) {
        at = at.parentNode;
        if (at && this.fits(at) === 1) return this.currentNode = at;
      }
      return null;
    }
    #on(at, step) {
      for (; at; at = at[step]) if (this.fits(at) === 1) return this.currentNode = at;
      return null;
    }
    firstChild() { return this.#on(this.currentNode.firstChild, 'nextSibling'); }
    lastChild() { return this.#on(this.currentNode.lastChild, 'previousSibling'); }
    nextSibling() { return this.#on(this.currentNode.nextSibling, 'nextSibling'); }
    previousSibling() { return this.#on(this.currentNode.previousSibling, 'previousSibling'); }
  }
  const placeOf = n => [...n.parentNode.childNodes].indexOf(n);
  class Range {
    constructor() { this.startContainer = this.endContainer = this.commonAncestorContainer = document; this.startOffset = this.endOffset = 0; }
    get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
    setStart(n, o) { this.startContainer = this.commonAncestorContainer = n; this.startOffset = o; }
    setEnd(n, o) { this.endContainer = n; this.endOffset = o; }
    setStartBefore(n) { this.setStart(n.parentNode, placeOf(n)); }
    setStartAfter(n) { this.setStart(n.parentNode, placeOf(n) + 1); }
    setEndBefore(n) { this.setEnd(n.parentNode, placeOf(n)); }
    setEndAfter(n) { this.setEnd(n.parentNode, placeOf(n) + 1); }
    selectNode(n) { this.setStartBefore(n); this.setEndAfter(n); }
    selectNodeContents(n) { this.setStart(n, 0); this.setEnd(n, n.childNodes.length); }
    collapse(start) { if (start) this.setEnd(this.startContainer, this.startOffset); else this.setStart(this.endContainer, this.endOffset); }
    cloneRange() { return Object.assign(new Range(), this); }
    createContextualFragment(s) { const n = this.startContainer, el = n.nodeType === 1 ? n : n.parentElement; return N.read(String(s), el?.localName === 'html' ? null : el); }
    #inside() { return this.startContainer === this.endContainer && this.startContainer.nodeType !== 3 ? [...this.startContainer.childNodes].slice(this.startOffset, this.endOffset) : []; }
    deleteContents() {
      const n = this.startContainer;
      if (n === this.endContainer && n.nodeType === 3) n.data = n.data.slice(0, this.startOffset) + n.data.slice(this.endOffset);
      for (const c of this.#inside()) c.remove();
      this.endOffset = this.startOffset;
    }
    extractContents() { const f = N.make(11, ''); f.append(...this.#inside()); this.endOffset = this.startOffset; return f; }
    cloneContents() { const f = N.make(11, ''); f.append(...this.#inside().map(n => n.cloneNode(true))); return f; }
    insertNode(n) {
      const at = this.startContainer;
      if (at.nodeType === 3) at.parentNode.insertBefore(n, at.splitText(this.startOffset));
      else at.insertBefore(n, at.childNodes[this.startOffset] ?? null);
    }
    getBoundingClientRect() { const e = this.startContainer; return (e.nodeType === 1 ? e : e.parentElement || document.body).getBoundingClientRect(); }
    getClientRects() { return [this.getBoundingClientRect()]; }
    toString() { const n = this.startContainer; return n !== this.endContainer ? '' : n.nodeType === 3 ? n.data.slice(this.startOffset, this.endOffset) : this.#inside().map(n => n.textContent).join(''); }
    detach() { }
  }

  // ----- sheets -----

  const splitRules = text => {
    const out = [];
    let deep = 0, from = 0;
    text = text.replace(/\/\*[^]*?\*\//g, '');
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (c === '{') deep++;
      else if (c === '}' && --deep <= 0 || c === ';' && deep === 0) {
        const one = text.slice(from, i + 1).trim();
        if (one) out.push(one);
        from = i + 1;
        deep = 0;
      }
    }
    return out;
  };
  const ruled = text => {
    text = String(text);
    const at = text.indexOf('{'), head = text.slice(0, at).trim();
    let body = text.slice(at + 1, text.lastIndexOf('}'));
    const rule = { cssText: text, type: head.startsWith('@media') ? 4 : head.startsWith('@') ? 7 : 1, parentStyleSheet: null };
    if (rule.type === 1) {
      rule.selectorText = head;
      rule.style = new CSSStyleDeclaration(() => body, v => { body = v; rule.cssText = head + '{' + v + '}'; });
    } else {
      rule.conditionText = head.replace(/^@\S+\s*/, '');
      rule.cssRules = at > 0 ? splitRules(body).map(ruled) : [];
    }
    return rule;
  };
  const redress = sheet => {
    const s = sheet[state];
    if (s.also) s.also();
    if (s.el && s.el.localName === 'style') N.rules(s.el, s.rules.map(r => r.cssText).join('\n'));
  };
  class CSSStyleSheet {
    constructor(el) { Object.defineProperty(this, state, { value: { el: el instanceof Element ? el : null, rules: [], base: null, also: null } }); this.disabled = false; }
    get ownerNode() { return this[state].el; }
    get href() { const el = this[state].el; return el && el.href || null; }
    get type() { return 'text/css'; }
    get media() { return { mediaText: '', length: 0 }; }
    get cssRules() {
      const s = this[state], text = s.el && s.el.localName === 'style' ? s.el.textContent : '';
      if (text && text !== s.base) {
        s.base = text;
        s.rules = splitRules(text).map(ruled);
      }
      return s.rules;
    }
    get rules() { return this.cssRules; }
    insertRule(text, at = 0) { this.cssRules.splice(at, 0, ruled(text)); redress(this); return at; }
    deleteRule(at) { this.cssRules.splice(at, 1); redress(this); }
    addRule(a, b) { this.insertRule(a + '{' + b + '}', this.cssRules.length); return -1; }
    removeRule(at) { this.deleteRule(at); }
    replaceSync(text) { this[state].rules = splitRules(String(text)).map(ruled); redress(this); }
    replace(text) { this.replaceSync(text); return Promise.resolve(this); }
  }

  // ----- shapes -----

  class DOMRect {
    constructor(x = 0, y = 0, width = 0, height = 0) { this.x = x; this.y = y; this.width = width; this.height = height; }
    get left() { return this.x; }
    get top() { return this.y; }
    get right() { return this.x + this.width; }
    get bottom() { return this.y + this.height; }
    toJSON() { const { x, y, width, height, left, top, right, bottom } = this; return { x, y, width, height, left, top, right, bottom }; }
    static fromRect(r) { return new DOMRect(r.x, r.y, r.width, r.height); }
  }
  class DOMPoint { constructor(x = 0, y = 0, z = 0, w = 1) { Object.assign(this, { x, y, z, w }); } matrixTransform(m) { return DOMMatrix.fromMatrix(m).transformPoint(this); } toJSON() { const { x, y, z, w } = this; return { x, y, z, w }; } }
  // Only what lies flat: a place goes to ax + cy + e and bx + dy + f.
  class DOMMatrix {
    constructor(init) {
      let m = [1, 0, 0, 1, 0, 0];
      if (typeof init === 'string') { const n = init.match(/^\s*matrix(3d)?\(([^)]*)\)/); if (n) init = n[2].split(',').map(Number); }
      if (init && typeof init === 'object') { init = Array.from(init, Number); m = init.length === 16 ? [init[0], init[1], init[4], init[5], init[12], init[13]] : init.length >= 6 ? init.slice(0, 6) : m; }
      this.#set(m);
    }
    #set([a, b, c, d, e, f]) { Object.assign(this, { a, b, c, d, e, f }); return this; }
    get #all() { return [this.a, this.b, this.c, this.d, this.e, this.f]; }
    get m11() { return this.a; } set m11(v) { this.a = v; } get m12() { return this.b; } set m12(v) { this.b = v; } get m21() { return this.c; } set m21(v) { this.c = v; }
    get m22() { return this.d; } set m22(v) { this.d = v; } get m41() { return this.e; } set m41(v) { this.e = v; } get m42() { return this.f; } set m42(v) { this.f = v; }
    get m13() { return 0; } get m14() { return 0; } get m23() { return 0; } get m24() { return 0; } get m31() { return 0; } get m32() { return 0; } get m33() { return 1; } get m34() { return 0; } get m43() { return 0; } get m44() { return 1; }
    get is2D() { return true; }
    get isIdentity() { return this.#all.every((v, i) => v === (i === 0 || i === 3 ? 1 : 0)); }
    multiplySelf(o = {}) { const [a, b, c, d, e, f] = this.#all, { a: g = 1, b: h = 0, c: i = 0, d: j = 1, e: k = 0, f: l = 0 } = o; return this.#set([a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f]); }
    preMultiplySelf(o) { return this.#set(new DOMMatrix([o.a ?? 1, o.b ?? 0, o.c ?? 0, o.d ?? 1, o.e ?? 0, o.f ?? 0]).multiplySelf(this).#all); }
    translateSelf(x = 0, y = 0) { return this.multiplySelf({ e: x, f: y }); }
    scaleSelf(x = 1, y = x, z = 1, ox = 0, oy = 0) { return this.translateSelf(ox, oy).multiplySelf({ a: x, d: y }).translateSelf(-ox, -oy); }
    rotateSelf(x = 0, y, z) { const t = (y === undefined && z === undefined ? x : z ?? 0) * Math.PI / 180, [c, s] = [Math.cos(t), Math.sin(t)]; return this.multiplySelf({ a: c, b: s, c: -s, d: c }); }
    skewXSelf(x = 0) { return this.multiplySelf({ c: Math.tan(x * Math.PI / 180) }); }
    skewYSelf(y = 0) { return this.multiplySelf({ b: Math.tan(y * Math.PI / 180) }); }
    invertSelf() { const [a, b, c, d, e, f] = this.#all, w = a * d - b * c; return this.#set(w ? [d / w, -b / w, -c / w, a / w, (c * f - d * e) / w, (b * e - a * f) / w] : [NaN, NaN, NaN, NaN, NaN, NaN]); }
    multiply(o) { return new DOMMatrix(this.#all).multiplySelf(o); } translate(...n) { return new DOMMatrix(this.#all).translateSelf(...n); } scale(...n) { return new DOMMatrix(this.#all).scaleSelf(...n); }
    rotate(...n) { return new DOMMatrix(this.#all).rotateSelf(...n); } skewX(v) { return new DOMMatrix(this.#all).skewXSelf(v); } skewY(v) { return new DOMMatrix(this.#all).skewYSelf(v); }
    inverse() { return new DOMMatrix(this.#all).invertSelf(); } flipX() { return this.multiply({ a: -1 }); } flipY() { return this.multiply({ d: -1 }); }
    transformPoint({ x = 0, y = 0, z = 0, w = 1 } = {}) { return new DOMPoint(this.a * x + this.c * y + this.e * w, this.b * x + this.d * y + this.f * w, z, w); }
    toFloat32Array() { return new Float32Array(this.#wide); } toFloat64Array() { return new Float64Array(this.#wide); }
    get #wide() { const [a, b, c, d, e, f] = this.#all; return [a, b, 0, 0, c, d, 0, 0, 0, 0, 1, 0, e, f, 0, 1]; }
    toString() { return `matrix(${this.#all.join(', ')})`; }
    toJSON() { return Object.fromEntries('a b c d e f m11 m12 m13 m14 m21 m22 m23 m24 m31 m32 m33 m34 m41 m42 m43 m44 is2D isIdentity'.split(' ').map(k => [k, this[k]])); }
    static fromMatrix(o = {}) { return new DOMMatrix([o.a ?? o.m11 ?? 1, o.b ?? o.m12 ?? 0, o.c ?? o.m21 ?? 0, o.d ?? o.m22 ?? 1, o.e ?? o.m41 ?? 0, o.f ?? o.m42 ?? 0]); }
    static fromFloat32Array(a) { return new DOMMatrix(a); } static fromFloat64Array(a) { return new DOMMatrix(a); }
  }
  // Nothing moves yet: what is to move is at its end at once.
  class Animation extends EventTarget {
    constructor(el, frames, how) {
      super();
      const last = Array.isArray(frames) ? frames[frames.length - 1] : null, fill = how && how.fill;
      if (el && last && (fill === 'forwards' || fill === 'both')) for (const k in last) if (!/^(offset|easing|composite)$/.test(k)) el.style[k] = last[k];
      this.effect = { target: el, getComputedTiming: () => ({}), getKeyframes: () => frames };
      this.playState = 'finished';
      this.currentTime = 0;
      this.finished = this.ready = Promise.resolve(this);
      this.onfinish = null;
      setTimeout(() => {
        const event = new Event('finish');
        if (this.onfinish) guard(this.onfinish, this, event);
        this.dispatchEvent(event);
      });
    }
    play() { } pause() { } cancel() { } finish() { } reverse() { } commitStyles() { } persist() { } updatePlaybackRate() { }
  }
