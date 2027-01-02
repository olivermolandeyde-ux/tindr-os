  // SPDX-License-Identifier: Apache-2.0
  // The second part: elements, each kind with its own, forms, and elements that a page
  // makes itself.

  class Element extends Node { }
  // What nodes could do from the first: pages put functions of their own in their place,
  // which call the old ones, and those must not end up in the new.
  const spaceOf = { html: 'http://www.w3.org/1999/xhtml', svg: 'http://www.w3.org/2000/svg', math: 'http://www.w3.org/1998/Math/MathML' };
  // Documents in XML, with how each says that it is one.
  const xmlPages = new WeakMap();
  let anyXml = false;
  const inXml = n => anyXml && xmlPages.has(N.root(n));
  const writeXml = (top, inner) => {
    const plain = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    const attr = a => ` ${a.name}="${plain(a.value).replace(/"/g, '&quot;').replace(/\t/g, '&#9;').replace(/\n/g, '&#10;').replace(/\r/g, '&#13;')}"`;
    const one = (n, around) => {
      if (n.nodeType === 3) return plain(n.data);
      if (n.nodeType === 8) return `<!--${n.data}-->`;
      if (n.nodeType !== 1) return [...n.childNodes].map(k => one(k, around)).join('');
      const html = n.namespaceURI === spaceOf.html, name = html ? n.localName : n.nodeName, space = n.namespaceURI ?? '';
      let out = '<' + name, own = made.getAttribute.call(n, 'xmlns') ?? around;
      // The namespace is said where it is another than that around.
      if (!name.includes(':') && own !== space && !made.hasAttribute.call(n, 'xmlns')) { out += ` xmlns="${space}"`; own = space; }
      const all = [...n.attributes], first = a => /^xmlns(:|$)/.test(a.name);
      out += all.filter(first).map(attr).join('') + all.filter(a => !first(a)).map(attr).join('');
      const kids = html && n.localName === 'template' ? [...n.content.childNodes] : [...n.childNodes];
      if (!kids.length) return out + (!html ? '/>' : /^(area|base|br|col|embed|hr|img|input|link|meta|source|track|wbr)$/.test(name) ? ' />' : `></${name}>`);
      return `${out}>${kids.map(k => one(k, own)).join('')}</${name}>`;
    };
    if (inner) return [...top.childNodes].map(k => one(k, top.namespaceURI ?? '')).join('');
    return (xmlPages.get(top) ?? '') + one(top, '');
  };
  const inSpace = (top, space, n) => live(() => [...top.querySelectorAll('*')].filter(e => (n === '*' || e.localName === n) && (space === '*' || (e.namespaceURI ?? '') === (space ?? ''))));
  const made = {};
  for (const name of ['matches', 'closest', 'getAttribute', 'setAttribute', 'removeAttribute', 'hasAttribute', 'getAttributeNames', 'insertBefore', 'appendChild', 'removeChild', 'replaceChild', 'cloneNode', 'contains', 'querySelector', 'querySelectorAll', 'compareDocumentPosition']) made[name] = Node.prototype[name];
  hide(Element.prototype, Parent);
  hide(Element.prototype, Child);
  const accessor = (proto, name, get, set) => Object.defineProperty(proto, name, { get, set, configurable: true, enumerable: true });
  const url = (el, name) => {
    const v = made.getAttribute.call(el, name);
    if (v === null) return '';
    try { return new URL(v, document.baseURI).href; } catch { return v; }
  };
  const place = el => N.place(el) || [0, 0, 0, 0];
  // Properties that are attributes: words, whether they are there, numbers, addresses.
  const text = (names, proto, attrs = {}) => {
    for (const name of names.split(' ')) {
      const attr = attrs[name] || name.toLowerCase();
      accessor(proto, name, function () { return made.getAttribute.call(this, attr) || ''; }, function (v) { made.setAttribute.call(this, attr, v); });
    }
  };
  const flag = (names, proto) => {
    for (const name of names.split(' ')) {
      const attr = name.toLowerCase();
      accessor(proto, name, function () { return made.hasAttribute.call(this, attr); }, function (v) { this.toggleAttribute(attr, !!v); });
    }
  };
  const whole = (names, proto, or = 0) => {
    for (const name of names.split(' ')) {
      const attr = name.toLowerCase();
      accessor(proto, name, function () { const v = parseInt(made.getAttribute.call(this, attr)); return isNaN(v) ? or : v; }, function (v) { made.setAttribute.call(this, attr, Math.trunc(v)); });
    }
  };
  const links = (names, proto) => {
    for (const name of names.split(' ')) accessor(proto, name, function () { return url(this, name.toLowerCase()); }, function (v) { made.setAttribute.call(this, name.toLowerCase(), v); });
  };
  const list = (proto, name, attr) => accessor(proto, name, function () { return hold(this, attr, () => new DOMTokenList(this, attr)); }, function (v) { made.setAttribute.call(this, attr, v); });

  text('id slot', Element.prototype);
  text('className', Element.prototype, { className: 'class' });
  list(Element.prototype, 'classList', 'class');
  list(Element.prototype, 'part', 'part');
  const edges = (el, side) => parseFloat(N.style(el, '', `border-${side}-width`)) || 0;
  const inlineBox = el => N.style(el, '', 'display') === 'inline' && !/^(img|svg|canvas|video|iframe|embed|object|input|textarea|select)$/.test(el.localName);
  // The box that `offsetLeft` and `offsetTop` are counted from.
  const offsetParent = el => {
    if (el === document.body || el === document.documentElement || !N.place(el) || N.style(el, '', 'position') === 'fixed') return null;
    const still = N.style(el, '', 'position') === 'static';
    for (let up = el.parentElement; up; up = up.parentElement) {
      if (up === document.body || N.style(up, '', 'position') !== 'static' || still && /^(td|th|table)$/.test(up.localName)) return up;
    }
    return null;
  };
  const offset = (el, at) => {
    const from = offsetParent(el), p = place(el);
    if (!from || from === document.body && N.style(from, '', 'position') === 'static') return Math.round(p[at]);
    return Math.round(p[at] - place(from)[at] - edges(from, at ? 'top' : 'left') + (N.rolled(from) || [0, 0])[at]);
  };
  // How far what is in it goes, from inside its edge: at least as far as it does itself.
  const reach = (el, at) => {
    const known = N.inside(el);
    if (known) return known[at];
    const own = at ? el.clientHeight : el.clientWidth, names = at ? ['top', 'bottom'] : ['left', 'right'];
    const far = (N.rolled(el) || [0, 0])[at] + N.reach(el)[at] - N.place(el)[at] - edges(el, names[0]);
    const pad = parseFloat(N.style(el, '', 'padding-' + names[1])) || 0;
    // What is scrolled has the same air after the last of it as before the first.
    const more = pad && far > own - pad && N.style(el, '', at ? 'overflow-y' : 'overflow-x') !== 'visible' ? pad : 0;
    return Math.max(own, Math.round(far + more));
  };
  // How large it is by itself, however it is turned.
  const size = el => N.size(el) || place(el).slice(2);
  // Scrolls what is in an element, as far as there is more to see.
  const roll = (el, x, y, by) => {
    if (typeof x === 'object' && x) [x, y] = [x.left, x.top];
    if (isTop(el) && !N.rolled(el)) { const top = N.view()[2]; if (y !== undefined) N.scroll((by ? top : 0) + (+y || 0)); return; }
    const from = N.rolled(el) || [0, 0];
    const to = [x, y].map((v, n) => {
      if (v === undefined) return from[n];
      const most = n ? el.scrollHeight - el.clientHeight : el.scrollWidth - el.clientWidth;
      return Math.max(0, Math.min(most, Math.trunc((by ? from[n] : 0) + (+v || 0))));
    });
    if (to[0] === from[0] && to[1] === from[1]) return;
    // One that shows all that sticks out of it has nothing to scroll.
    if (!N.rolled(el) && N.style(el, '', 'overflow-x') === 'visible' && N.style(el, '', 'overflow-y') === 'visible') return;
    N.roll(el, ...to);
    if (!el[rolling]) { el[rolling] = true; setTimeout(() => { el[rolling] = false; el.dispatchEvent(new Event('scroll')); }); }
  };
  const rolling = Symbol('rolling');
  const isTop = el => el === document.documentElement || el === document.body;
  hide(Element.prototype, {
    get tagName() { return this.nodeName; },
    get namespaceURI() {
      const said = N.space(this);
      return said !== undefined ? said || null : this instanceof SVGElement ? spaceOf.svg : made.closest.call(this, 'math') ? spaceOf.math : spaceOf.html;
    },
    get prefix() { const n = N.space(this) !== undefined && this.nodeName.split(':'); return n && n.length > 1 ? n[0] : null; },
    lookupNamespaceURI(prefix) {
      const name = prefix ? 'xmlns:' + prefix : 'xmlns';
      for (let e = this; e && e.nodeType === 1; e = e.parentNode) {
        const at = made.getAttribute.call(e, name);
        if (at !== null) return at || null;
        if ((e.prefix ?? '') === (prefix ?? '')) return e.namespaceURI;
      }
      return null;
    },
    get attributes() {
      const el = this;
      const all = made.getAttributeNames.call(this).map(name => ({
        name, localName: name, nodeName: name, nodeType: 2, ownerElement: el, specified: true, namespaceURI: null, prefix: null,
        get value() { return made.getAttribute.call(el, name) ?? ''; }, set value(v) { made.setAttribute.call(el, name, v); }, get nodeValue() { return this.value; },
      }));
      for (const a of all) if (!(a.name in all)) Object.defineProperty(all, a.name, { value: a, enumerable: false });
      return hide(all, { getNamedItem: n => all.find(a => a.name === n) ?? null, item: i => all[i] ?? null, removeNamedItem: n => made.removeAttribute.call(el, n), setNamedItem: a => made.setAttribute.call(el, a.name, a.value) });
    },
    getAttributeNode(n) { return this.attributes.getNamedItem(n); },
    setAttributeNode(a) { made.setAttribute.call(this, a.name, a.value); },
    hasAttributes() { return made.getAttributeNames.call(this).length > 0; },
    getAttributeNS(_, n) { return made.getAttribute.call(this, n); },
    setAttributeNS(_, n, v) { made.setAttribute.call(this, n, v); },
    removeAttributeNS(_, n) { made.removeAttribute.call(this, n); },
    hasAttributeNS(_, n) { return made.hasAttribute.call(this, n); },
    toggleAttribute(n, on) {
      const has = made.hasAttribute.call(this, n);
      if (on === undefined) on = !has;
      if (on && !has) made.setAttribute.call(this, n, '');
      if (!on && has) made.removeAttribute.call(this, n);
      return !!on;
    },
    get innerHTML() { return inXml(this) ? writeXml(this, true) : N.markup(this); },
    set innerHTML(v) {
      if (!inXml(this)) return N.setMarkup(this, v);
      const [doc, wrong] = N.readXml(`<a xmlns="${this.namespaceURI ?? ''}">${v}</a>`);
      if (wrong) throw new DOMException("Failed to set the 'innerHTML' property on 'Element': The provided markup is invalid XML, and therefore cannot be inserted into an XML document.", 'SyntaxError');
      this.replaceChildren(...doc.firstChild.childNodes);
    },
    get outerHTML() { return inXml(this) ? writeXml(this) : N.whole(this); },
    set outerHTML(v) { this.replaceWith(N.read(String(v), this.parentElement)); },
    getHTML() { return this.innerHTML; },
    setHTMLUnsafe(v) {
      N.shades(true);
      try { this.innerHTML = v; } finally { N.shades(false); }
      if (this.isConnected) shadesIn(this);
    },
    insertAdjacentHTML(where, v) { this.insertAdjacentElement(where, N.read(String(v), /^(beforebegin|afterend)$/i.test(where) ? this.parentElement : this)); },
    insertAdjacentText(where, v) { this.insertAdjacentElement(where, N.make(3, String(v))); },
    insertAdjacentElement(where, el) {
      switch (String(where).toLowerCase()) {
        case 'beforebegin': if (this.parentNode) this.parentNode.insertBefore(el, this); break;
        case 'afterbegin': this.insertBefore(el, this.firstChild); break;
        case 'beforeend': this.appendChild(el); break;
        case 'afterend': if (this.parentNode) this.parentNode.insertBefore(el, this.nextSibling); break;
        default: throw new DOMException(`The value provided ('${where}') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.`, 'SyntaxError');
      }
      return el;
    },
    getElementsByTagNameNS(space, n) { return inSpace(this, space, n); },
    webkitMatchesSelector(s) { return made.matches.call(this, s); },
    attachShadow(how) {
      const failed = "Failed to execute 'attachShadow' on 'Element': ";
      if (!how || how.mode !== 'open' && how.mode !== 'closed') throw new TypeError(how && how.mode !== undefined ? `${failed}Failed to read the 'mode' property from 'ShadowRootInit': The provided value '${how.mode}' is not a valid enum value of type ShadowRootMode.` : `${failed}${how ? "Failed to read the 'mode' property from 'ShadowRootInit': Required member is undefined." : '1 argument required, but only 0 present.'}`);
      if (!this.localName.includes('-') && !/^(article|aside|blockquote|body|div|footer|h[1-6]|header|main|nav|p|section|span)$/.test(this.localName)) throw new DOMException(failed + 'This element does not support attachShadow', 'NotSupportedError');
      const old = shadeOf(this);
      if (old) {
        // One that was written out in the page is taken over, once.
        if (!old[state].written || old[state].mode !== how.mode) throw new DOMException(failed + 'Shadow root cannot be created on a host which already hosts a shadow tree.', 'NotSupportedError');
        old.replaceChildren();
        old[state].written = false;
        return old;
      }
      const root = N.make(11, '');
      N.inner(this, root);
      N.customs();
      return shadeMade(root, how);
    },
    get shadowRoot() { const r = shadeOf(this); return r && r[state].mode === 'open' ? r : null; },
    get assignedSlot() { const s = slotOf(this); return s && N.root(s)[state].mode === 'open' ? s : null; },
    getBoundingClientRect() { const [x, y, w, h] = place(this); return new DOMRect(x, y - N.view()[2], w, h); },
    getClientRects() { const r = this.getBoundingClientRect(); return r.width || r.height ? [r] : []; },
    get clientWidth() { if (isTop(this) && (this === document.documentElement)) return N.view()[0]; return !N.place(this) || inlineBox(this) ? 0 : Math.round(size(this)[0] - edges(this, 'left') - edges(this, 'right')); },
    get clientHeight() { if (this === document.documentElement) return N.view()[1]; return !N.place(this) || inlineBox(this) ? 0 : Math.round(size(this)[1] - edges(this, 'top') - edges(this, 'bottom')); },
    get clientLeft() { return N.place(this) && !inlineBox(this) ? Math.round(edges(this, 'left')) : 0; },
    get clientTop() { return N.place(this) && !inlineBox(this) ? Math.round(edges(this, 'top')) : 0; },
    get scrollWidth() { const p = N.place(this); return isTop(this) ? N.view()[0] : !p || inlineBox(this) ? 0 : reach(this, 0); },
    get scrollHeight() { const p = N.place(this); return isTop(this) ? Math.max(N.view()[3], N.view()[1]) : !p || inlineBox(this) ? 0 : reach(this, 1); },
    get scrollTop() { const r = N.rolled(this); return r ? r[1] : this === document.documentElement ? N.view()[2] : 0; },
    set scrollTop(v) { roll(this, undefined, v); },
    get scrollLeft() { const r = N.rolled(this); return r ? r[0] : 0; },
    set scrollLeft(v) { roll(this, v); },
    scrollIntoView(how) {
      const { block = how === false ? 'end' : 'start', inline = 'nearest' } = typeof how === 'object' && how || {};
      // How far a stretch must move to be where it is wanted in another.
      const by = (from, long, at, room, where) => where === 'needed' ? from >= at && from + long <= at + room ? 0 : from + long / 2 - at - room / 2 : where === 'start' ? from - at : where === 'end' ? from + long - at - room
        : where === 'center' ? from + long / 2 - at - room / 2 : from >= at && from + long <= at + room || from <= at && from + long >= at + room ? 0
          : (from < at) === (long <= room) ? from - at : from + long - at - room;
      for (let up = this.parentElement; up; up = up.parentElement) {
        if (up !== document.documentElement && (N.rolled(up) || !isTop(up) && N.style(up, '', 'overflow-y') !== 'visible')) {
          const [x, y, w, h] = place(this), [X, Y] = place(up), W = up.clientWidth, H = up.clientHeight;
          roll(up, by(x, w, X + edges(up, 'left'), W, inline), by(y, h, Y + edges(up, 'top'), H, block), true);
        }
      }
      const [, y, , h] = place(this), v = N.view(), far = by(y, h, v[2], v[1], block);
      if (far && N.style(this, '', 'position') !== 'fixed') N.scroll(v[2] + far);
    },
    scrollIntoViewIfNeeded(center = true) { this.scrollIntoView(center ? { block: 'needed', inline: 'needed' } : { block: 'nearest', inline: 'nearest' }); },
    scrollTo(x, y) { roll(this, x, y); },
    scrollBy(x, y) { roll(this, x, y, true); },
    scroll(x, y) { this.scrollTo(x, y); },
    checkVisibility() { return !!N.place(this); },
    animate(frames, how) { return new Animation(this, frames, how); },
    getAnimations() { return []; },
    requestFullscreen() { return Promise.reject(new TypeError('Fullscreen is not available')); },
    setPointerCapture() { },
    releasePointerCapture() { },
    hasPointerCapture() { return false; },
    computedStyleMap() { const s = getComputedStyle(this); return { get: n => ({ toString: () => s.getPropertyValue(n), value: parseFloat(s.getPropertyValue(n)) }) }; },
  });
  const maybe = (proto, name, attr) => accessor(proto, name, function () { return made.getAttribute.call(this, attr); }, function (v) { if (v === null || v === undefined) made.removeAttribute.call(this, attr); else made.setAttribute.call(this, attr, v); });
  for (const name of 'Atomic AutoComplete Busy Checked Controls Current DescribedBy Description Disabled Expanded HasPopup Hidden Invalid Label LabelledBy Level Live Modal Multiline Orientation Placeholder Pressed ReadOnly Required RoleDescription Selected Sort ValueMax ValueMin ValueNow ValueText'.split(' ')) maybe(Element.prototype, 'aria' + name, 'aria-' + name.toLowerCase());
  maybe(Element.prototype, 'role', 'role');

  // ----- of the page -----

  const registry = new Map(), named = new Map(), waiting = new Map();
  let rising = null;
  const mine = el => { if (!el[state]) Object.defineProperty(el, state, { value: {}, writable: true }); return el[state]; };
  const HTMLElement = function HTMLElement() {
    if (rising) { const el = rising; rising = null; return el; }
    const name = new.target && named.get(new.target);
    if (!name) throw new TypeError('Illegal constructor');
    const el = N.make(1, name);
    Object.setPrototypeOf(el, new.target.prototype);
    mine(el).risen = true;
    return el;
  };
  HTMLElement.prototype = Object.create(Element.prototype, { constructor: { value: HTMLElement, writable: true, configurable: true } });
  Object.setPrototypeOf(HTMLElement, Element);
  const events = 'abort animationcancel animationend animationiteration animationstart auxclick beforeinput blur cancel canplay canplaythrough change click close contextmenu copy cut dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange emptied ended error focus input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup progress ratechange reset resize scroll scrollend seeked seeking select stalled submit suspend timeupdate toggle touchcancel touchend touchmove touchstart transitionend transitionrun transitionstart volumechange waiting wheel';
  handlers(HTMLElement.prototype, events);
  const dataName = k => 'data-' + k.replace(/[A-Z]/g, c => '-' + c.toLowerCase());
  const dataProxy = el => ({
    get: (_, k) => typeof k === 'string' ? made.getAttribute.call(el, dataName(k)) ?? undefined : undefined,
    set: (_, k, v) => (made.setAttribute.call(el, dataName(k), v), true),
    has: (_, k) => typeof k === 'string' && made.hasAttribute.call(el, dataName(k)),
    deleteProperty: (_, k) => (made.removeAttribute.call(el, dataName(k)), true),
    ownKeys: () => made.getAttributeNames.call(el).filter(n => n.startsWith('data-')).map(n => n.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())),
    getOwnPropertyDescriptor: (_, k) => typeof k === 'string' && made.hasAttribute.call(el, dataName(k)) ? { value: made.getAttribute.call(el, dataName(k)), enumerable: true, configurable: true, writable: true } : undefined,
  });
  // Common to elements of the page and of drawings.
  const shared = {
    get style() {
      return hold(this, 'style', () => new CSSStyleDeclaration(() => made.getAttribute.call(this, 'style') || '', v => {
        if (v) made.setAttribute.call(this, 'style', v); else made.removeAttribute.call(this, 'style');
      }));
    },
    set style(v) { this.style.cssText = v; },
    get dataset() { return hold(this, 'data', () => new Proxy({}, dataProxy(this))); },
    focus() {
      const r = anyShades && shadeOf(this);
      const to = r && r[state].focus ? [...r.querySelectorAll('*')].find(e => e.tabIndex >= 0 && !e.disabled) : this;
      if (to && N.focused() !== to) N.focus(to);
    },
    blur() { if (N.focused() === this || anyShades && N.focused() && seenFrom(N.focused(), this) === this) N.focus(null); },
    get tabIndex() { const v = parseInt(made.getAttribute.call(this, 'tabindex')); return !isNaN(v) ? v : /^(a|button|input|select|textarea)$/.test(this.localName) ? 0 : -1; },
    set tabIndex(v) { made.setAttribute.call(this, 'tabindex', v); },
    get nonce() { return made.getAttribute.call(this, 'nonce') || ''; },
    set nonce(v) { },
  };
  hide(HTMLElement.prototype, shared);
  text('title lang dir accessKey', HTMLElement.prototype);
  flag('hidden inert autofocus', HTMLElement.prototype);
  hide(HTMLElement.prototype, {
    get innerText() { return N.shown(this); },
    set innerText(v) {
      this.textContent = '';
      String(v).split('\n').forEach((p, i) => {
        if (i) this.appendChild(N.make(1, 'br'));
        if (p) this.appendChild(N.make(3, p));
      });
    },
    get outerText() { return this.innerText; },
    get draggable() { return made.getAttribute.call(this, 'draggable') === 'true'; },
    set draggable(v) { made.setAttribute.call(this, 'draggable', v); },
    get contentEditable() { return made.getAttribute.call(this, 'contenteditable') ?? 'inherit'; },
    set contentEditable(v) { made.setAttribute.call(this, 'contenteditable', v); },
    get isContentEditable() { return !!this.closest('[contenteditable]:not([contenteditable=false])'); },
    spellcheck: true,
    translate: true,
    get offsetWidth() { return Math.round(size(this)[0]); },
    get offsetHeight() { return Math.round(size(this)[1]); },
    get offsetTop() { return offset(this, 1); },
    get offsetLeft() { return offset(this, 0); },
    get offsetParent() { return offsetParent(this); },
    click() { if (!this.disabled) press(this, {}); },
    showPopover() { pop(this, true); }, hidePopover() { pop(this, false); }, togglePopover(on) { const to = on === undefined ? !popped.includes(this) : !!on; pop(this, to); return to; },
    attachInternals() { return { setFormValue() { }, setValidity() { }, states: new Set(), form: null, shadowRoot: this.shadowRoot }; },
  });

  // Makes a kind of element, for these tags, with these of its own.
  const dressed = {};
  const kind = (name, tags = '', all = {}) => {
    const C = {
      [name]: function () {
        if (rising || named.has(new.target)) return Reflect.construct(HTMLElement, [], new.target);
        throw new TypeError('Illegal constructor');
      }
    }[name];
    C.prototype = Object.create(HTMLElement.prototype, { constructor: { value: C, writable: true, configurable: true } });
    Object.setPrototypeOf(C, HTMLElement);
    hide(C.prototype, all);
    dressed[name] = C;
    for (const tag of tags.split(' ')) if (tag) N.proto(tag, C.prototype);
    return C.prototype;
  };
  const urlParts = {};
  for (const part of 'protocol host hostname port pathname search hash origin username password'.split(' ')) {
    accessor(urlParts, part, function () { try { return new URL(this.href)[part]; } catch { return ''; } }, function (v) { try { const u = new URL(this.href); u[part] = v; this.href = u.href; } catch { } });
  }
  const loaded = el => { setTimeout(() => el.dispatchEvent(new Event('load'))); };
  // A picture is fetched, and it is told when it has come or did not.
  const wants = el => {
    const m = mine(el);
    m.asked = true;
    m.busy = !!(made.getAttribute.call(el, 'src') || made.getAttribute.call(el, 'srcset'));
    if (m.busy) N.want(el);
  };
  // `first` is for those of the page as it was read: it is not all there before they are.
  H.pictures = first => {
    for (const el of document.images) {
      const m = mine(el);
      if (!m.asked) wants(el);
      if (first && m.busy && el.loading !== 'lazy') { m.held = true; N.holds(1); }
    }
  };
  H.pictured = (el, good) => {
    const m = mine(el), waits = m.waits ?? [];
    m.busy = false; m.good = good; m.waits = [];
    if (m.held) { m.held = false; N.holds(-1); }
    for (const [yes, no] of waits) good ? yes() : no(new DOMException('The picture could not be shown.', 'EncodingError'));
    el.dispatchEvent(new Event(good ? 'load' : 'error'));
  };
  const a = kind('HTMLAnchorElement', 'a', urlParts);
  links('href', a);
  text('target download rel hreflang type name', a);
  list(a, 'relList', 'rel');
  hide(a, { toString() { return this.href; }, get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
  links('href', kind('HTMLAreaElement', 'area', urlParts));
  const img = kind('HTMLImageElement', 'img', {
    // How large it is, when the page has it; until then as the page says.
    get naturalWidth() { return N.pixels(this)?.[0] ?? (mine(this).good ? parseInt(made.getAttribute.call(this, 'width')) || 1 : 0); },
    get naturalHeight() { return N.pixels(this)?.[1] ?? (mine(this).good ? parseInt(made.getAttribute.call(this, 'height')) || 1 : 0); },
    get complete() { const m = mine(this); return m.asked ? !m.busy : !made.getAttribute.call(this, 'src') && !made.hasAttribute.call(this, 'srcset'); },
    get width() { return parseInt(made.getAttribute.call(this, 'width')) || this.offsetWidth || this.naturalWidth; }, set width(v) { made.setAttribute.call(this, 'width', v); },
    get height() { return parseInt(made.getAttribute.call(this, 'height')) || this.offsetHeight || this.naturalHeight; }, set height(v) { made.setAttribute.call(this, 'height', v); },
    get currentSrc() { const one = N.chosen(this); try { return one ? new URL(one, document.baseURI).href : ''; } catch { return one; } },
    get src() { return url(this, 'src'); }, set src(v) { made.setAttribute.call(this, 'src', v); wants(this); },
    decode() { const m = mine(this); return m.busy ? new Promise((...both) => { (m.waits ??= []).push(both); }) : m.asked && !m.good ? Promise.reject(new DOMException('There is no picture.', 'EncodingError')) : Promise.resolve(); },
  });
  text('alt srcset sizes loading decoding crossOrigin referrerPolicy fetchPriority useMap', img);
  flag('isMap', img);
  const script = kind('HTMLScriptElement', 'script', {
    get text() { return this.textContent; }, set text(v) { this.textContent = v; },
    get async() { return made.hasAttribute.call(this, 'async'); }, set async(v) { this.toggleAttribute('async', !!v); mine(this).ordered = !v; },
  });
  links('src', script);
  text('type charset crossOrigin integrity referrerPolicy fetchPriority', script);
  flag('defer noModule', script);
  dressed.HTMLScriptElement.supports = t => t === 'classic' || t === 'module' || t === 'importmap';
  // A `<style>` that says something else has another sheet.
  const sheetOf = el => {
    const s = hold(el, 'sheet', () => new CSSStyleSheet(el)), { base } = s[state];
    return base === null || el.localName !== 'style' || base === el.textContent ? s : el[cached].sheet = new CSSStyleSheet(el);
  };
  const link = kind('HTMLLinkElement', 'link', { get sheet() { return this.rel === 'stylesheet' && this.isConnected ? sheetOf(this) : null; } });
  links('href', link);
  list(link, 'relList', 'rel');
  text('rel media type as crossOrigin integrity hreflang sizes imageSrcset imageSizes fetchPriority referrerPolicy', link);
  flag('disabled', link);
  text('media type', kind('HTMLStyleElement', 'style', { get sheet() { return this.isConnected ? sheetOf(this) : null; }, get disabled() { return this.sheet?.disabled ?? false; }, set disabled(v) { if (this.sheet) this.sheet.disabled = v; } }));
  text('name content httpEquiv charset media', kind('HTMLMetaElement', 'meta'), { httpEquiv: 'http-equiv' });
  links('href', kind('HTMLBaseElement', 'base'));
  kind('HTMLTitleElement', 'title', { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
  kind('HTMLTemplateElement', 'template', { get content() { return N.inner(this); } });
  text('name', kind('HTMLSlotElement', 'slot', {
    assignedNodes(how) {
      const host = N.hostOf(N.root(this)), name = this.name;
      let all = host && slotOf({ parentNode: host, nodeType: 1, getAttribute: () => name }) === this ? [...host.childNodes].filter(n => (n.nodeType === 1 || n.nodeType === 3) && (n.nodeType === 1 && n.getAttribute('slot') || '') === name) : [];
      if (how && how.flatten && host) {
        if (!all.length) all = [...this.childNodes].filter(n => n.nodeType === 1 || n.nodeType === 3);
        all = all.flatMap(n => n.localName === 'slot' && N.hostOf(N.root(n)) ? n.assignedNodes(how) : [n]);
      }
      return all;
    },
    assignedElements(how) { return this.assignedNodes(how).filter(n => n.nodeType === 1); },
  }));
  const media = kind('HTMLMediaElement', '', {
    play() { return Promise.reject(new DOMException('No video or sound can be played yet.', 'NotSupportedError')); },
    pause() { }, load() { }, canPlayType() { return ''; }, addTextTrack() { return {}; },
    paused: true, ended: false, currentTime: 0, volume: 1, muted: false, duration: NaN, readyState: 0, networkState: 0, playbackRate: 1, buffered: { length: 0 }, textTracks: [],
    get currentSrc() { return this.src; },
  });
  links('src poster', media);
  text('preload crossOrigin', media);
  flag('autoplay loop controls playsInline', media);
  for (const [name, tag] of [['HTMLVideoElement', 'video'], ['HTMLAudioElement', 'audio']]) {
    const p = Object.setPrototypeOf(kind(name, tag), media);
    whole('width height', p);
  }
  const source = kind('HTMLSourceElement', 'source');
  links('src', source);
  text('type media srcset sizes', source);
  const frame = kind('HTMLIFrameElement', 'iframe', {
    get contentWindow() { return this.isConnected ? H.blankOf(this)?.defaultView ?? H.windowOf(this) : null; },
    get contentDocument() { return this.isConnected ? H.blankOf(this) : null; }, getSVGDocument() { return null; },
  });
  links('src', frame);
  text('name srcdoc allow width height loading referrerPolicy', frame);
  flag('allowFullscreen', frame);
  list(frame, 'sandbox', 'sandbox');
  const canvas = kind('HTMLCanvasElement', 'canvas', { getContext(kind) { return H.canvas(this, String(kind)); }, toDataURL() { return H.toData(this); }, toBlob(f, type) { H.toBlob(this, f, type); }, transferControlToOffscreen() { const all = new OffscreenCanvas(1, 1); all[state].canvas = this; return all; } });
  for (const [name, or] of [['width', 300], ['height', 150]]) {
    accessor(canvas, name, function () { const v = parseInt(made.getAttribute.call(this, name)); return v >= 0 ? v : or; }, function (v) { made.setAttribute.call(this, name, Math.max(0, Math.trunc(v) || 0)); H.resized2(this); });
  }
  let openDialogs = [], popped = [];
  // Escape closes what was opened last.
  H.escape = () => {
    const last = popped.at(-1) ?? openDialogs.at(-1);
    if (!last) return false;
    last.requestClose ? last.requestClose() : last.hidePopover();
    return true;
  };
  const pop = (el, on) => {
    if (el.getAttribute('popover') === null) throw new DOMException('It is no popover.', 'NotSupportedError');
    if (popped.includes(el) === on) return;
    const how = { oldState: on ? 'closed' : 'open', newState: on ? 'open' : 'closed' };
    if (!el.dispatchEvent(new eventKinds.ToggleEvent('beforetoggle', { ...how, cancelable: on })) && on) return;
    if (on && el.getAttribute('popover') !== 'manual') for (const other of popped) if (!other.contains(el) && other.getAttribute('popover') !== 'manual') pop(other, false);
    popped = popped.filter(p => p !== el && (on || !el.contains(p)));
    if (on) popped.push(el);
    N.modal(el, on ? 2 : 0);
    setTimeout(() => el.dispatchEvent(new eventKinds.ToggleEvent('toggle', how)));
  };
  // A press outside closes those that are not to be closed by hand.
  H.pressedOutside = el => { for (const p of [...popped]) if (p.getAttribute('popover') !== 'manual' && !p.contains(el) && !(el.closest && el.closest('[popovertarget]'))) pop(p, false); };
  flag('open', kind('HTMLDialogElement', 'dialog', {
    returnValue: '', show() { this.open = true; },
    showModal() {
      if (this.open) throw new DOMException('The dialog is open already.', 'InvalidStateError');
      this.open = true;
      N.modal(this, 1);
      openDialogs.push(this);
    },
    requestClose(v) { if (this.open && this.dispatchEvent(new Event('cancel', { cancelable: true }))) this.close(v); },
    close(v) {
      if (!this.open) return;
      this.open = false;
      N.modal(this, 0);
      openDialogs = openDialogs.filter(d => d !== this);
      if (v !== undefined) this.returnValue = String(v);
      setTimeout(() => this.dispatchEvent(new Event('close')));
    },
  }));
  flag('open', kind('HTMLDetailsElement', 'details'));
  text('cite', kind('HTMLQuoteElement', 'q blockquote'));
  text('dateTime', kind('HTMLTimeElement', 'time'));
  whole('colSpan rowSpan', kind('HTMLTableCellElement', 'td th', { get cellIndex() { return [...this.parentNode.children].indexOf(this); } }), 1);
  const put = (at, all, tag, i) => { const el = N.make(1, tag); at.insertBefore(el, i < 0 ? null : all[i] ?? null); return el; };
  kind('HTMLTableRowElement', 'tr', { get cells() { return this.children; }, get rowIndex() { const t = this.closest('table'); return t ? t.rows.indexOf(this) : -1; }, insertCell(i = -1) { return put(this, this.children, 'td', i); }, deleteCell(i) { this.children[i].remove(); } });
  const only = (el, tag) => el.children.filter(r => r.localName === tag);
  kind('HTMLTableSectionElement', 'tbody thead tfoot', { get rows() { return only(this, 'tr'); }, insertRow(i = -1) { return put(this, this.rows, 'tr', i); }, deleteRow(i) { this.rows[i].remove(); } });
  kind('HTMLTableElement', 'table', {
    get rows() { return this.querySelectorAll('tr').filter(r => r.closest('table') === this); }, get tBodies() { return only(this, 'tbody'); },
    get tHead() { return only(this, 'thead')[0] ?? null; }, get tFoot() { return only(this, 'tfoot')[0] ?? null; },
    insertRow(i = -1) { return (this.tBodies[0] || this.appendChild(N.make(1, 'tbody'))).insertRow(i); },
  });
  for (const [name, tags] of Object.entries({
    HTMLDivElement: 'div', HTMLSpanElement: 'span', HTMLParagraphElement: 'p', HTMLHeadingElement: 'h1 h2 h3 h4 h5 h6', HTMLUListElement: 'ul', HTMLOListElement: 'ol', HTMLLIElement: 'li',
    HTMLBRElement: 'br', HTMLHRElement: 'hr', HTMLPreElement: 'pre', HTMLHtmlElement: 'html', HTMLHeadElement: 'head', HTMLBodyElement: 'body', HTMLPictureElement: 'picture',
    HTMLFieldSetElement: 'fieldset', HTMLLegendElement: 'legend', HTMLOptGroupElement: 'optgroup', HTMLDataListElement: 'datalist', HTMLProgressElement: 'progress', HTMLMeterElement: 'meter',
    HTMLMenuElement: 'menu', HTMLMapElement: 'map', HTMLObjectElement: 'object', HTMLEmbedElement: 'embed', HTMLParamElement: 'param', HTMLTrackElement: 'track', HTMLDListElement: 'dl',
    HTMLModElement: 'ins del', HTMLDataElement: 'data', HTMLTableColElement: 'col colgroup', HTMLTableCaptionElement: 'caption', HTMLUnknownElement: '',
  })) kind(name, tags);

  // ----- forms -----

  const formOf = el => { const id = made.getAttribute.call(el, 'form'); return id ? document.getElementById(id) : el.closest('form'); };
  // What is wrong with what is written in a field: the rules for it are in the machine.
  class ValidityState { constructor(el) { Object.defineProperty(this, state, { value: el }); } }
  const wrongs = { valueMissing: 1, typeMismatch: 2, patternMismatch: 4, tooLong: 8, tooShort: 16, rangeUnderflow: 32, rangeOverflow: 64, stepMismatch: 128, badInput: 256, customError: 512 };
  const wrongIn = el => N.faults(el)?.[0] ?? 0;
  for (const [name, bit] of Object.entries(wrongs)) Object.defineProperty(ValidityState.prototype, name, { get() { return !!(wrongIn(this[state]) & bit); }, enumerable: true, configurable: true });
  Object.defineProperty(ValidityState.prototype, 'valid', { get() { return !wrongIn(this[state]); }, enumerable: true, configurable: true });
  H.ValidityState = ValidityState;
  const blame = el => { el.focus(); N.tell(el, el.validationMessage); };
  const field = {
    get form() { return formOf(this); },
    get labels() { return document.querySelectorAll('label').filter(l => l.control === this); },
    get validity() { return hold(this, 'validity', () => new ValidityState(this)); },
    get validationMessage() { const f = N.faults(this); return !f || !f[0] ? '' : f[0] & 512 ? mine(this).blamed : f[1]; }, get willValidate() { return !!N.faults(this); },
    checkValidity() { return !N.faults(this)?.[0] || (this.dispatchEvent(new Event('invalid', { cancelable: true })), false); },
    reportValidity() {
      if (!N.faults(this)?.[0]) return true;
      if (this.dispatchEvent(new Event('invalid', { cancelable: true }))) blame(this);
      return false;
    },
    setCustomValidity(v) { v = String(v); mine(this).blamed = v; N.blame(this, v); },
  };
  const isTick = el => el.type === 'checkbox' || el.type === 'radio';
  // What is marked in a field: at the end of what a script wrote, or at the start of what the page says.
  const isWritten = el => el.localName === 'textarea' || /^(text|search|url|tel|password)$/.test(el.type);
  const spot = el => { const most = el.value.length, at = N.caret(el); return at ? at.map(v => Math.min(v, most)) : N.value(el) === null ? [0, 0] : [most, most]; };
  const typed = {
    get defaultValue() { return this.localName === 'textarea' ? this.textContent : made.getAttribute.call(this, 'value') || ''; },
    set defaultValue(v) { if (this.localName === 'textarea') this.textContent = v; else made.setAttribute.call(this, 'value', v); },
    get value() { return N.value(this) ?? (isTick(this) ? made.getAttribute.call(this, 'value') ?? 'on' : this.defaultValue); },
    set value(v) {
      if (/^(checkbox|radio|hidden|submit|button|reset)$/.test(this.type)) made.setAttribute.call(this, 'value', v);
      else N.setValue(this, v === null ? '' : String(v));
    },
    select() { if (isWritten(this)) N.setCaret(this, 0, this.value.length); this.dispatchEvent(new Event('select', { bubbles: true })); },
    setSelectionRange(from, to, way) {
      if (!isWritten(this)) throw new DOMException(`Failed to execute 'setSelectionRange' on 'HTMLInputElement': The input element's type ('${this.type}') does not support selection.`, 'InvalidStateError');
      const most = this.value.length;
      to = Math.min(to >>> 0, most);
      from = Math.min(from >>> 0, to);
      mine(this).way = way === 'backward' && from < to ? way : 'forward';
      N.setCaret(this, from, to);
    },
    setRangeText(v, from = this.selectionStart, to = this.selectionEnd, how = 'preserve') {
      v = String(v);
      const old = this.value, [a, b] = spot(this);
      if (from > to) throw new DOMException("Failed to execute 'setRangeText': The start index is larger than the end index.", 'IndexSizeError');
      from = Math.min(from, old.length); to = Math.min(to, old.length);
      this.value = old.slice(0, from) + v + old.slice(to);
      const end = from + v.length, more = v.length - (to - from), moved = (at, close) => at > to ? at + more : at > from ? close : at;
      this.setSelectionRange(...({ select: [from, end], start: [from, from], end: [end, end] }[how] ?? [moved(a, from), moved(b, end)]));
    },
    get selectionStart() { return isWritten(this) ? spot(this)[0] : null; }, set selectionStart(v) { this.setSelectionRange(v, Math.max(v, this.selectionEnd)); },
    get selectionEnd() { return isWritten(this) ? spot(this)[1] : null; }, set selectionEnd(v) { this.setSelectionRange(Math.min(this.selectionStart, v), v); },
    get selectionDirection() { return isWritten(this) ? mine(this).way ?? 'forward' : null; }, set selectionDirection(v) { this.setSelectionRange(this.selectionStart, this.selectionEnd, v); },
    get textLength() { return this.value.length; },
  };
  const input = kind('HTMLInputElement', 'input', {
    get type() { return (made.getAttribute.call(this, 'type') || 'text').toLowerCase(); }, set type(v) { made.setAttribute.call(this, 'type', v); },
    get checked() { return N.ticked(this) ?? made.hasAttribute.call(this, 'checked'); },
    set checked(v) {
      N.setTicked(this, !!v);
      if (v && this.type === 'radio' && this.name) {
        for (const o of (this.form || document).querySelectorAll('input')) if (o !== this && o.type === 'radio' && o.name === this.name) N.setTicked(o, false);
      }
    },
    get defaultChecked() { return made.hasAttribute.call(this, 'checked'); }, set defaultChecked(v) { this.toggleAttribute('checked', !!v); },
    get valueAsNumber() { return this.value === '' ? NaN : +this.value; }, set valueAsNumber(v) { this.value = v; },
    get files() { return this.type === 'file' ? [] : null; }, get list() { return document.getElementById(made.getAttribute.call(this, 'list')); },
    stepUp(n = 1) { this.value = +this.value + n * (+this.step || 1); }, stepDown(n = 1) { this.stepUp(-n); }, showPicker() { }, indeterminate: false,
  });
  hide(input, field);
  hide(input, typed);
  text('name placeholder accept autocomplete min max step pattern inputMode alt formAction formMethod enterKeyHint', input);
  flag('disabled required readOnly multiple', input);
  links('src', input);
  whole('maxLength minLength', input, -1);
  whole('size', input, 20);
  const box = kind('HTMLTextAreaElement', 'textarea', { get type() { return 'textarea'; } });
  hide(box, field);
  hide(box, typed);
  text('name placeholder autocomplete wrap', box);
  flag('disabled required readOnly', box);
  whole('rows', box, 2);
  whole('cols', box, 20);
  whole('maxLength', box, -1);
  const button = kind('HTMLButtonElement', 'button', { get type() { return (made.getAttribute.call(this, 'type') || 'submit').toLowerCase(); }, set type(v) { made.setAttribute.call(this, 'type', v); } });
  hide(button, field);
  text('name value formAction formMethod', button);
  flag('disabled', button);
  const option = kind('HTMLOptionElement', 'option', {
    get value() { return made.getAttribute.call(this, 'value') ?? this.text; }, set value(v) { made.setAttribute.call(this, 'value', v); },
    get text() { return this.textContent.trim().replace(/\s+/g, ' '); }, set text(v) { this.textContent = v; },
    get label() { return made.getAttribute.call(this, 'label') ?? this.text; }, set label(v) { made.setAttribute.call(this, 'label', v); },
    get selected() {
      const s = this.closest('select');
      if (!s) return made.hasAttribute.call(this, 'selected');
      return s.multiple ? N.ticked(this) ?? made.hasAttribute.call(this, 'selected') : s.options[s.selectedIndex] === this;
    },
    set selected(v) { const s = this.closest('select'); if (!s || s.multiple) N.setTicked(this, !!v); else if (v) s.selectedIndex = this.index; },
    get defaultSelected() { return made.hasAttribute.call(this, 'selected'); }, set defaultSelected(v) { this.toggleAttribute('selected', !!v); },
    get index() { const s = this.closest('select'); return s ? s.options.indexOf(this) : 0; }, get form() { return formOf(this); },
  });
  flag('disabled', option);
  // One of the choices is put in the place of another by its number, or taken away.
  const counts = new WeakMap();
  const countOf = el => {
    const held = counts.get(el), v = N.version();
    if (held && held.v === v) return held.n;
    const n = el.querySelectorAll('option').length;
    counts.set(el, { v, n });
    return n;
  };
  const putLast = (el, o) => {
    const n = countOf(el);
    el.append(o);
    if (o.localName === 'option') counts.set(el, { v: N.version(), n: n + 1 });
  };

  // One that has been chosen before it is put there is chosen there.
  const chosenAt = (el, o) => { if (o && o.localName === 'option' && !el.multiple && N.ticked(o)) el.selectedIndex = o.index; };
  const putOption = (el, k, v) => {
    if (k === 'selectedIndex') el.selectedIndex = v;
    if (/^\d+$/.test(k) && v && +k === countOf(el)) {
      putLast(el, v);
      return chosenAt(el, v);
    }
    const all = [...el.querySelectorAll('option')];
    const blank = n => { for (; n > 0; n--) el.append(document.createElement('option')); };
    if (k === 'length') {
      all.slice(+v).forEach(o => o.remove());
      blank(Math.min(+v, 100000) - all.length);
    } else if (/^\d+$/.test(k)) {
      if (v === null || v === undefined) return all[k]?.remove();
      if (all[k]) {
        all[k].replaceWith(v);
        return chosenAt(el, v);
      }
      blank(Math.min(+k, 100000) - all.length);
      el.append(v);
      chosenAt(el, v);
    }
  };
  const select = kind('HTMLSelectElement', 'select', {
    get type() { return this.multiple ? 'select-multiple' : 'select-one'; },
    get options() {
      const self = this;
      return hold(this, 'options', () => live(() => [...this.querySelectorAll('option')], {
        get length() { return countOf(self); }, get selectedIndex() { return self.selectedIndex; },
        add: (o, at) => this.add(o, at), remove: i => this.remove(i), put: (k, v) => putOption(this, k, v),
      }, HTMLOptionsCollection));
    }, get length() { return this.options.length; }, set length(v) { putOption(this, 'length', v); },
    get selectedIndex() {
      const v = N.value(this), all = this.options;
      if (this.multiple) return all.findIndex(o => o.selected);
      const first = () => { const at = all.findIndex(o => !o.disabled); return all.length && !(this.size > 1) ? at : -1; };
      if (v === null) {
        const at = all.findLastIndex(o => o.hasAttribute('selected'));
        return at >= 0 ? at : first();
      }
      // The one that is chosen stays so wherever the others go; with it gone it is the first.
      const s = mine(this), held = s.chosen, count = all.length;
      if (!held || held.v !== v) {
        s.chosen = { v, o: all[v] ?? null, count };
        return all[v] ? +v : -1;
      }
      if (held.count === count && (all[v] ?? null) === held.o) return held.o ? +v : -1;
      const at = held.o ? all.indexOf(held.o) : -1, now = at >= 0 ? at : first();
      this.selectedIndex = now;
      return now;
    },
    set selectedIndex(v) {
      if (this.multiple) this.options.forEach((o, n) => N.setTicked(o, n === +v));
      else {
        const all = this.options, o = all[v] ?? null, at = o ? String(+v) : '-1';
        N.setValue(this, at);
        mine(this).chosen = { v: at, o, count: all.length };
      }
    },
    get selectedOptions() { return this.options.filter(o => o.selected); },
    get value() { const o = this.options[this.selectedIndex]; return o ? o.value : ''; }, set value(v) { this.selectedIndex = this.options.findIndex(o => o.value === String(v)); },
    add(o, before) { this.insertBefore(o, typeof before === 'number' ? this.options[before] ?? null : before || null); chosenAt(this, o); }, item(i) { return this.options[i] ?? null; },
    remove(i) { if (i === undefined) Element.prototype.remove.call(this); else this.options[i]?.remove(); }, [Symbol.iterator]() { return this.options[Symbol.iterator](); },
  });
  hide(select, field);
  // They are found by their numbers in the list itself too.
  Object.setPrototypeOf(select, new Proxy(Object.create(HTMLElement.prototype), {
    get: (t, k, me) => typeof k === 'string' && /^\d+$/.test(k) ? me.options[k] : Reflect.get(t, k, me),
    set: (t, k, v, me) => { if (typeof k !== 'string' || !/^\d+$/.test(k)) return Reflect.set(t, k, v, me); putOption(me, k, v); return true; },
  }));
  text('name autocomplete', select);
  whole('size', select, 0);
  flag('disabled required multiple', select);
  text('htmlFor', kind('HTMLLabelElement', 'label', { get control() { const id = made.getAttribute.call(this, 'for'); return id !== null ? document.getElementById(id) : this.querySelector('input,select,textarea,button'); }, get form() { return this.control ? this.control.form : null; } }), { htmlFor: 'for' });
  kind('HTMLOutputElement', 'output', { get value() { return this.textContent; }, set value(v) { this.textContent = v; } });
  // The field that goes by a name, or a list of them when they are several.
  const byThisName = (all, n) => {
    const own = all.filter(e => e.id === n || made.getAttribute.call(e, 'name') === n);
    if (own.length < 2) return own[0];
    return Object.defineProperty(Object.setPrototypeOf(own, NodeList.prototype), 'value', {
      get: () => own.find(e => e.type === 'radio' && e.checked)?.value ?? '',
      set: v => { const e = own.find(e => e.type === 'radio' && e.value === String(v)); if (e) e.checked = true; },
    });
  };
  const form = kind('HTMLFormElement', 'form', {
    get elements() {
      const all = Object.setPrototypeOf(document.querySelectorAll('input,select,textarea,button,fieldset,output').filter(e => formOf(e) === this), HTMLCollection.prototype);
      for (const e of all) {
        for (const n of [e.id, made.getAttribute.call(e, 'name')]) if (n && !(n in all)) Object.defineProperty(all, n, { value: byThisName(all, n), enumerable: false });
      }
      return all;
    },
    get length() { return this.elements.length; }, [Symbol.iterator]() { return this.elements[Symbol.iterator](); },
    get method() { return (made.getAttribute.call(this, 'method') || 'get').toLowerCase(); }, set method(v) { made.setAttribute.call(this, 'method', v); },
    get action() { return url(this, 'action') || location.href; }, set action(v) { made.setAttribute.call(this, 'action', v); },
    submit() { N.send(this); }, requestSubmit(by = null) { submit(this, by); },
    reset() {
      if (!this.dispatchEvent(new Event('reset', { bubbles: true, cancelable: true }))) return;
      for (const e of this.elements) {
        N.setValue(e, null);
        N.setTicked(e, null);
      }
    },
    checkValidity() { return this.elements.filter(e => e.checkValidity && !e.checkValidity()).length === 0; },
    reportValidity() {
      // All are told, and the reader of the first.
      const wrong = this.elements.filter(e => e.checkValidity && N.faults(e)?.[0]), open = wrong.filter(e => e.dispatchEvent(new Event('invalid', { cancelable: true })));
      if (open.length) blame(open[0]);
      return !wrong.length;
    },
  });
  text('name target enctype autocomplete acceptCharset', form);
  flag('noValidate', form);
  // Its fields are found on it by their names.
  Object.setPrototypeOf(form, new Proxy(Object.create(HTMLElement.prototype), {
    get(t, k, me) {
      if (k in t || typeof k !== 'string' || !(me instanceof Node) || me.localName !== 'form') return Reflect.get(t, k, me);
      const all = me.elements;
      return Object.hasOwn(all, k) ? all[k] : undefined;
    },
  }));
  const submit = (form, by) => {
    if (!form || !form.noValidate && !by?.hasAttribute('formnovalidate') && !form.reportValidity()) return;
    if (form.dispatchEvent(new eventKinds.SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: by }))) N.send(form, by);
  };

  // A press, as the user or a script makes it: what the element does by itself follows
  // unless a script says no.
  const press = (el, how) => {
    const field = el.closest ? el.closest('input,button,a[href],label,summary,select,option') : null;
    let undo = null;
    if (field && field.localName === 'input' && !field.disabled && isTick(field)) {
      const was = field.checked;
      field.checked = field.type === 'radio' || !was;
      undo = () => { field.checked = was; };
    }
    const event = new PointerEvent('click', { bubbles: true, cancelable: true, composed: true, view: G, detail: 1, ...how });
    event[state].trusted = !!how.trusted;
    if (!el.dispatchEvent(event)) {
      if (undo) undo();
      return;
    }
    // What can be opened and says no name for it is opened by the line we gave it.
    if (!field && el.localName === 'details' && !el.querySelector(':scope > summary') && event.clientY - el.getBoundingClientRect().top < parseFloat(N.style(el, '', 'font-size')) * 1.5) {
      el.open = !el.open;
      el.dispatchEvent(new Event('toggle'));
    }
    if (!field || field.disabled) return;
    if (field.localName === 'option') {
      const s = field.closest('select');
      if (!s || s.disabled || !(s.multiple || s.size > 1) || field.closest('optgroup[disabled]')) return;
      if (s.multiple) field.selected = !field.selected;
      else if (field.selected) return;
      else field.selected = true;
      s.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
      s.dispatchEvent(new Event('change', { bubbles: true }));
      return;
    }
    if (undo) {
      field.dispatchEvent(new Event('input', { bubbles: true }));
      field.dispatchEvent(new Event('change', { bubbles: true }));
    } else if (field.localName === 'a') follow(field);
    else if (field.localName === 'label') {
      const c = field.control;
      if (!c || how.fromLabel || el.closest('input,select,textarea,button') === c) return;
      c.focus();
      if (isTick(c)) press(c, { ...how, fromLabel: true });
    } else if (field.localName === 'summary') {
      const d = field.parentNode;
      if (d.localName !== 'details') return;
      d.open = !d.open;
      d.dispatchEvent(new Event('toggle'));
    } else if (field.getAttribute('popovertarget') !== null) {
      const to = field.getRootNode().getElementById(field.getAttribute('popovertarget')), how = field.getAttribute('popovertargetaction');
      if (to && to.getAttribute('popover') !== null) how === 'show' ? to.showPopover() : how === 'hide' ? to.hidePopover() : to.togglePopover();
    } else if (field.getAttribute('commandfor') !== null) {
      const to = field.getRootNode().getElementById(field.getAttribute('commandfor')), what = field.getAttribute('command');
      const does = { 'show-modal': 'showModal', close: 'close', 'request-close': 'requestClose', 'show-popover': 'showPopover', 'hide-popover': 'hidePopover', 'toggle-popover': 'togglePopover' }[what];
      if (to && does && typeof to[does] === 'function') to[does]();
    } else if (/^(submit|image)$/.test(field.type)) {
      const form = formOf(field), how = field.getAttribute('formmethod') ?? form?.getAttribute('method');
      if (form && /^dialog$/i.test(how ?? '')) { if (form.noValidate || field.hasAttribute('formnovalidate') || form.reportValidity()) form.closest('dialog')?.close(field.value || undefined); } else submit(form, field);
    }
    else if (field.type === 'reset') formOf(field)?.reset();
  };
  const follow = a => {
    const to = a.getAttribute('href').trim();
    if (/^javascript:/i.test(to)) guard(() => (0, eval)(decodeURIComponent(to.slice(11))));
    else if (to.startsWith('#')) {
      location.hash = to;
      N.go(to, false);
    } else N.go(leadingOut(a) + a.href, false);
  };
  // What stands before the address of a link that is not to be opened where it stands.
  const leadingOut = a => {
    const base = document.querySelector('base[target]');
    const where = (a.getAttribute('target') || (base && base.getAttribute('target')) || '').toLowerCase();
    if (!/^https?:/.test(a.href)) return '';
    return where === '_blank' ? 'ny-fane:' : (where === '_top' || where === '_parent') && G.parent !== G ? 'rundt:' : '';
  };

  // ----- drawings, shadows, fragments -----

  class SVGElement extends Element { }
  hide(SVGElement.prototype, shared);
  handlers(SVGElement.prototype, events);
  hide(SVGElement.prototype, {
    get className() { const el = this; return { get baseVal() { return made.getAttribute.call(el, 'class') || ''; }, set baseVal(v) { made.setAttribute.call(el, 'class', v); }, toString() { return this.baseVal; } }; },
    get ownerSVGElement() { return this.parentElement ? this.parentElement.closest('svg') : null; }, get viewportElement() { return this.ownerSVGElement; },
    getBBox() { const [x, y, width, height] = place(this); return { x, y, width, height }; }, getTotalLength() { return 0; }, getScreenCTM() { return null; },
  });
  class SVGSVGElement extends SVGElement { createSVGRect() { return new DOMRect(); } }
  const DocumentFragment = function DocumentFragment() { return N.make(11, ''); };
  DocumentFragment.prototype = Object.create(Node.prototype, { constructor: { value: DocumentFragment, writable: true, configurable: true } });
  Object.setPrototypeOf(DocumentFragment, Node);
  hide(DocumentFragment.prototype, Parent);
  hide(DocumentFragment.prototype, { getElementById(id) { return N.byId(String(id), this); } });
  class ShadowRoot extends DocumentFragment { }
  handlers(ShadowRoot.prototype, events);
  const shades = new Set();
  const shadeMade = (root, how, written = false) => {
    anyShades = true;
    shades.add(new WeakRef(root));
    Object.setPrototypeOf(root, ShadowRoot.prototype);
    Object.defineProperty(root, state, { value: { mode: how.mode, focus: !!how.delegatesFocus, clone: !!how.clonable, written } });
    return root;
  };
  // The shadow of an element, also one that is written out in the page.
  const shadeOf = el => {
    const root = el.localName === 'template' ? null : N.inner(el);
    return !root || root[state] ? root : shadeMade(root, { mode: 'open' }, true);
  };
  const shadesIn = top => {
    for (const el of top.querySelectorAll('*')) {
      const root = shadeOf(el);
      if (!root) continue;
      N.customs();
      shadesIn(root);
    }
  };
  // Places in shadows are told when what is put in them changes.
  const unsettled = new Set();
  const refill = H.refill = host => {
    if (!anyShades || !host || host.nodeType !== 1 || !shadeOf(host)) return;
    if (!unsettled.size) queueMicrotask(() => {
      const all = [...unsettled];
      unsettled.clear();
      for (const host of all) for (const slot of shadeOf(host).querySelectorAll('slot')) {
        const now = slot.assignedNodes(), s = mine(slot), old = s.put || [];
        if (now.length === old.length && now.every((n, i) => n === old[i])) continue;
        s.put = now;
        slot.dispatchEvent(new Event('slotchange', { bubbles: true }));
      }
    });
    unsettled.add(host);
  };
  hide(ShadowRoot.prototype, {
    get host() { return N.hostOf(this); }, get mode() { return this[state].mode; },
    get delegatesFocus() { return this[state].focus; }, get slotAssignment() { return 'named'; }, get clonable() { return this[state].clone; }, get serializable() { return false; },
    get activeElement() {
      const f = N.focused(), at = f && seenFrom(f, this);
      return at && N.root(at) === this ? at : null;
    },
    get styleSheets() { return this.querySelectorAll('style,link[rel~=stylesheet]').map(sheetOf); },
    elementFromPoint(x, y) { const e = N.under(x, y + N.view()[2]), at = e && seenFrom(e, this); return at || null; },
    elementsFromPoint(x, y) { const e = this.elementFromPoint(x, y); return e ? [e] : []; },
    getSelection() { return G.getSelection(); }, getAnimations() { return []; },
    get innerHTML() { return N.markup(this); }, set innerHTML(v) { N.setMarkup(this, v); }, getHTML() { return N.markup(this); }, setHTMLUnsafe(v) { N.setMarkup(this, v); },
  });
  // ----- elements of the page's own -----

  const seenBy = new WeakMap();
  const upgrade = el => {
    const C = registry.get(el.localName);
    if (!C || mine(el).risen) return;
    mine(el).risen = true;
    Object.setPrototypeOf(el, C.prototype);
    rising = el;
    try { new C(); } catch (e) { report(e); return; } finally { rising = null; }
    if (el.attributeChangedCallback) for (const name of seenBy.get(C)) if (made.hasAttribute.call(el, name)) guard(el.attributeChangedCallback, el, name, null, made.getAttribute.call(el, name), null);
  };
  const joined = el => {
    const s = mine(el);
    if (!s.risen || s.in || !el.isConnected) return;
    s.in = true;
    if (el.connectedCallback) guard(el.connectedCallback, el);
  };
  const each = (top, f) => {
    if (top.nodeType === 1) f(top);
    if (top.querySelectorAll) for (const el of top.querySelectorAll('*')) f(el);
  };
  const upgradeAll = top => { if (registry.size) each(top, upgrade); return top; };
  const customElements = {
    define(name, C) {
      if (registry.has(name)) throw new DOMException(`Failed to execute 'define' on 'CustomElementRegistry': the name "${name}" has already been used with this registry`, 'NotSupportedError');
      if (typeof C !== 'function') throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': parameter 2 is not of type 'Function'.");
      if (!/^[a-z][^A-Z\s\/>]*-[^A-Z\s\/>]*$/.test(name = String(name))) throw new DOMException(`Failed to execute 'define' on 'CustomElementRegistry': "${name}" is not a valid custom element name`, 'SyntaxError');
      if (named.has(C)) throw new DOMException("Failed to execute 'define' on 'CustomElementRegistry': this constructor has already been used with this registry", 'NotSupportedError');
      // Asked for once, now: many make themselves ready by it.
      const does = C.prototype;
      const watches = does.attributeChangedCallback ? C.observedAttributes : null;
      seenBy.set(C, new Set(watches ? [...watches].map(String) : []));
      registry.set(name, C);
      named.set(C, name);
      N.customs(name);
      const rise = top => {
        for (const el of top.querySelectorAll(name)) {
          upgrade(el);
          joined(el);
        }
      };
      rise(document);
      // Those that stand in shadows are the page's too.
      for (const held of [...shades]) {
        const root = held.deref();
        if (!root) shades.delete(held); else if (N.hostOf(root)?.isConnected) rise(root);
      }
      if (waiting.has(name)) waiting.get(name).resolve(C);
    },
    get: name => registry.get(name), getName: C => named.get(C) ?? null, upgrade: upgradeAll,
    whenDefined(name) {
      if (registry.has(name)) return Promise.resolve(registry.get(name));
      if (!waiting.has(name)) waiting.set(name, Promise.withResolvers());
      return waiting.get(name).promise;
    },
  };
  H.entered = top => {
    if (anyShades) refill(N.hostOf(N.root(top)));
    const all = [];
    each(top, el => all.push(el));
    for (const el of all) {
      const tag = el.localName;
      if (tag.includes('-')) {
        upgrade(el);
        joined(el);
      } else if (tag === 'script') {
        if (anyFrames && pageOf(el) !== document) H.runIn(pageOf(el), el);
        else if (!N.isQuiet()) N.script(el, !!mine(el).ordered);
      } else if (tag === 'iframe') {
        // One with nothing in it is there at once.
        if (!N.isQuiet() && H.blankOf(el)) el.dispatchEvent(new Event('load'));
      } else if (tag === 'style' || tag === 'link' && /stylesheet|preload/.test(el.rel)) loaded(el);
      else if (tag === 'img' && made.hasAttribute.call(el, 'src') && !mine(el).asked) wants(el);
      const shade = tag === 'template' ? null : N.inner(el);
      if (shade) H.entered(shade);
    }
  };
  H.left = top => each(top, el => {
    if (anyFrames && el.localName === 'iframe') H.forget(el);
    const s = el[state];
    if (!s || !s.in || el.isConnected) return;
    s.in = false;
    if (el.disconnectedCallback) guard(el.disconnectedCallback, el);
  });
  H.written = (el, name, old, now) => {
    if (name === 'slot') refill(el.parentNode);
    const C = registry.get(el.localName);
    if (C && el[state] && el[state].risen && el.attributeChangedCallback && seenBy.get(C).has(name)) guard(el.attributeChangedCallback, el, name, old, now, null);
    record(el, 'attributes', { attributeName: name, oldValue: old }, name);
  };
