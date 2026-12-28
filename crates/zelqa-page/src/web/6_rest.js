  // SPDX-License-Identifier: Apache-2.0
  // The very last part: the kinds that pages know things by. What there is of them is made
  // elsewhere; here each gets its name, so that a script that asks for the kind finds it.
  // Kinds of what cannot be done here are left out: pages look for them to know that.

  {
  const known = (name, parent = Object, make) => {
    const C = { [name]: function (...a) { if (make) return make.apply(this, a); throw new TypeError('Illegal constructor'); } }[name];
    C.prototype = Object.create(parent.prototype, { constructor: { value: C, writable: true, configurable: true }, [Symbol.toStringTag]: { value: name, configurable: true } });
    if (parent !== Object) Object.setPrototypeOf(C, parent);
    G[name] = C;
    Object.defineProperty(G, name, { enumerable: false });
    return C;
  };
  // Makes `one` the only one of its kind: what it has is had by the kind.
  const only = (one, name, parent) => {
    const C = known(name, parent);
    for (const k of Reflect.ownKeys(one)) {
      const how = Object.getOwnPropertyDescriptor(one, k);
      if (!how.configurable || typeof k === 'symbol') continue;
      Object.defineProperty(C.prototype, k, { ...how, enumerable: true });
      delete one[k];
    }
    Object.setPrototypeOf(one, C.prototype);
    return C;
  };
  const constants = (C, all) => { for (const k in all) for (const to of [C, C.prototype]) Object.defineProperty(to, k, { value: all[k], enumerable: true }); };

  // Each thing a node can do stands with the kinds that can do it, where pages look.
  const parents = 'children firstElementChild lastElementChild childElementCount querySelector querySelectorAll', beside = 'previousElementSibling nextElementSibling remove', byKind = 'getElementsByClassName getElementsByTagName';
  const moved = new Set();
  for (const [C, names] of [
    [Element, `localName closest getAttribute getAttributeNames hasAttribute matches removeAttribute setAttribute ${parents} ${beside} ${byKind}`], [CharacterData, beside], [DocumentFragment, parents], [Document, `${parents} ${byKind}`],
  ]) for (const name of names.split(' ')) {
    const how = Object.getOwnPropertyDescriptor(Node.prototype, name);
    if (!how) continue;
    moved.add(name);
    if (!Object.hasOwn(C.prototype, name)) Object.defineProperty(C.prototype, name, how);
  }
  // Pages apart from this one are held together by a fragment, which has these too.
  for (const name of byKind.split(' ')) apart[name] = Object.getOwnPropertyDescriptor(Node.prototype, name).value;
  for (const name of moved) delete Node.prototype[name];

  // ----- nodes -----

  known('CDATASection', Text);
  hide(known('ProcessingInstruction', CharacterData).prototype, { target: '', sheet: null });
  const DocumentType = known('DocumentType', Node);
  const doctype = Object.create(DocumentType.prototype);
  const [typeName, publicId, systemId] = (N.doctype() ?? 'html\n\n').split('\n');
  hide(doctype, { name: typeName, nodeName: typeName, nodeType: 10, publicId, systemId, parentNode: document, ownerDocument: document, childNodes: none, firstChild: null, nextSibling: null, remove() { } });
  hide(Document.prototype, { get doctype() { return this === document && N.doctype() !== null ? doctype : null; } });
  hide(DocumentType.prototype, { name: '', publicId: '', systemId: '' });
  const Attr = known('Attr', Node);
  hide(Attr.prototype, {
    nodeType: 2, namespaceURI: null, prefix: null, specified: true, get localName() { return this.name; }, get nodeName() { return this.name; },
    get value() { const s = this[state]; return s.el ? made.getAttribute.call(s.el, s.name) ?? s.value : s.value; }, set value(v) { const s = this[state]; s.value = String(v); if (s.el) made.setAttribute.call(s.el, s.name, s.value); },
    get nodeValue() { return this.value; }, set nodeValue(v) { this.value = v; }, get textContent() { return this.value; }, set textContent(v) { this.value = v; },
    get name() { return this[state].name; }, get ownerElement() { return this[state].el; },
  });
  const attribute = (name, el = null, value = '') => { const a = Object.create(Attr.prototype); Object.defineProperty(a, state, { value: { name, el, value } }); return a; };
  const NamedNodeMap = known('NamedNodeMap');
  hide(NamedNodeMap.prototype, {
    get length() { return made.getAttributeNames.call(this[state]).length; }, item(i) { const n = made.getAttributeNames.call(this[state])[i]; return n === undefined ? null : attributeOf(this[state], n); },
    getNamedItem(n) { return this[state].getAttributeNode(n); }, getNamedItemNS(_, n) { return this.getNamedItem(n); }, setNamedItem(a) { return this[state].setAttributeNode(a); }, setNamedItemNS(a) { return this.setNamedItem(a); },
    removeNamedItem(n) { const a = this.getNamedItem(n); if (!a) throw new DOMException(`No item with name '${n}' was found.`, 'NotFoundError'); return this[state].removeAttributeNode(a); }, removeNamedItemNS(_, n) { return this.removeNamedItem(n); },
    [Symbol.iterator]: function* () { for (let i = 0; i < this.length; i++) yield this.item(i); },
  });
  const attributeOf = (el, n) => { const all = hold(el, 'attributes of', () => new Map()); let a = all.get(n); if (!a) all.set(n, a = attribute(n, el)); return a; };
  const attributesOf = el => hold(el, 'attribute map', () => {
    const map = Object.create(NamedNodeMap.prototype);
    Object.defineProperty(map, state, { value: el });
    return new Proxy(map, {
      get: (t, k) => k in t ? Reflect.get(t, k, t) : typeof k !== 'string' ? undefined : /^\d+$/.test(k) ? t.item(+k) ?? undefined : t.getNamedItem(k) ?? undefined,
      has: (t, k) => k in t || typeof k === 'string' && (/^\d+$/.test(k) ? +k < t.length : made.hasAttribute.call(el, k)),
      ownKeys: t => [...Array(t.length).keys()].map(String), getOwnPropertyDescriptor: (t, k) => /^\d+$/.test(String(k)) && +k < t.length ? { value: t.item(+k), enumerable: true, configurable: true } : undefined,
    });
  });
  hide(Element.prototype, {
    get attributes() { return attributesOf(this); },
    getAttributeNode(n) { n = String(n); if (!made.hasAttribute.call(this, n)) return null; return attributeOf(this, made.getAttributeNames.call(this).includes(n) ? n : n.toLowerCase()); }, getAttributeNodeNS(_, n) { return this.getAttributeNode(n); },
    setAttributeNode(a) {
      const s = a[state], value = a.value;
      if (s.el && s.el !== this) throw new DOMException('The node provided is an attribute node that is already an attribute of another Element; attribute nodes must be explicitly cloned.', 'InUseAttributeError');
      const old = this.getAttributeNode(a.name);
      if (old === a) return a;
      if (old) { old[state].value = old.value; old[state].el = null; }
      made.setAttribute.call(this, a.name, value); s.el = this; hold(this, 'attributes of', () => new Map()).set(a.name, a);
      return old;
    },
    setAttributeNodeNS(a) { return this.setAttributeNode(a); },
    removeAttributeNode(a) { const s = a[state]; if (s.el !== this) throw new DOMException('The node provided is owned by another element.', 'NotFoundError'); s.value = a.value; s.el = null; hold(this, 'attributes of', () => new Map()).delete(a.name); made.removeAttribute.call(this, a.name); return a; },
    scrollIntoViewIfNeeded() { this.scrollIntoView(); }, webkitRequestFullscreen() { return this.requestFullscreen(); }, currentCSSZoom: 1, moveBefore(n, before) { this.insertBefore(n, before); },
  });
  for (const name of 'BrailleLabel BrailleRoleDescription ColCount ColIndex ColIndexText ColSpan KeyShortcuts MultiLine MultiSelectable PosInSet Relevant RowCount RowIndex RowIndexText RowSpan SetSize'.split(' ')) maybe(Element.prototype, 'aria' + name, 'aria-' + name.toLowerCase());
  hide(Document.prototype, { createAttribute: name => attribute(String(name).toLowerCase()), createAttributeNS: (_, name) => attribute(String(name)), createCDATASection() { throw new DOMException('This operation is not supported for HTML documents.', 'NotSupportedError'); } });
  const DOMImplementation = known('DOMImplementation'), implementation = Object.create(DOMImplementation.prototype);
  const older = document.implementation;
  hide(DOMImplementation.prototype, { hasFeature: () => true, createHTMLDocument: t => older.createHTMLDocument(t), createDocument: (...a) => older.createDocument(...a), createDocumentType: (name, publicId, systemId) => hide(Object.create(DocumentType.prototype), { name, nodeName: name, nodeType: 10, publicId, systemId, parentNode: null, ownerDocument: document }) });
  hide(Document.prototype, { get implementation() { return implementation; } });
  known('NodeIterator');
  known('RadioNodeList', NodeList);
  known('HTMLAllCollection');
  known('XMLDocument', Document);
  const AbstractRange = known('AbstractRange');
  Object.setPrototypeOf(Range.prototype, AbstractRange.prototype);
  known('StaticRange', AbstractRange, function (o) { return Object.assign(Object.create(G.StaticRange.prototype), o); });
  constants(Range, { START_TO_START: 0, START_TO_END: 1, END_TO_END: 2, END_TO_START: 3 });
  constants(Node, { ENTITY_REFERENCE_NODE: 5, ENTITY_NODE: 6, NOTATION_NODE: 12 });
  // Which of two places in the page comes first.
  const orderOf = (a, i, b, j) => {
    if (a === b) return Math.sign(i - j);
    const how = a.compareDocumentPosition(b);
    if (how & 16) { let c = b; while (c.parentNode !== a) c = c.parentNode; return placeOf(c) < i ? 1 : -1; }
    if (how & 8) { let c = a; while (c.parentNode !== b) c = c.parentNode; return placeOf(c) < j ? -1 : 1; }
    return how & 4 ? -1 : 1;
  };
  hide(Range.prototype, {
    compareBoundaryPoints(how, from) {
      const [a, i] = how === 0 || how === 3 ? [this.startContainer, this.startOffset] : [this.endContainer, this.endOffset];
      const [b, j] = how === 0 || how === 1 ? [from.startContainer, from.startOffset] : [from.endContainer, from.endOffset];
      return orderOf(a, i, b, j);
    },
    comparePoint(n, o) { return orderOf(n, o, this.startContainer, this.startOffset) < 0 ? -1 : orderOf(n, o, this.endContainer, this.endOffset) > 0 ? 1 : 0; },
    isPointInRange(n, o) { return this.comparePoint(n, o) === 0; },
    intersectsNode(n) { const p = n.parentNode; if (!p) return true; const at = placeOf(n); return orderOf(p, at, this.endContainer, this.endOffset) < 0 && orderOf(p, at + 1, this.startContainer, this.startOffset) > 0; },
    surroundContents(el) { const inside = this.extractContents(); el.replaceChildren(); this.insertNode(el); el.appendChild(inside); this.selectNode(el); },
  });

  // ----- elements -----

  for (const [name, tags] of Object.entries({ HTMLFontElement: 'font', HTMLMarqueeElement: 'marquee', HTMLFrameElement: 'frame', HTMLFrameSetElement: 'frameset', HTMLDirectoryElement: 'dir' })) if (!dressed[name]) G[name] = (kind(name, tags), dressed[name]);
  known('MathMLElement', Element);
  const reflect = {
    HTMLElement: ['autocapitalize enterKeyHint inputMode writingSuggestions popover'], HTMLAnchorElement: ['ping referrerPolicy coords charset rev shape'], HTMLAreaElement: ['alt coords download shape ping rel referrerPolicy target'], HTMLBaseElement: ['target'], HTMLBRElement: ['clear'],
    HTMLBodyElement: ['text link vLink aLink bgColor background'], HTMLDivElement: ['align'], HTMLParagraphElement: ['align'], HTMLHeadingElement: ['align'], HTMLHRElement: ['align color size width', 'noShade'], HTMLPreElement: ['', '', 'width'],
    HTMLButtonElement: ['formEnctype formTarget popoverTargetAction command', 'formNoValidate'], HTMLInputElement: ['dirName formEnctype formTarget align useMap popoverTargetAction', 'formNoValidate webkitdirectory incremental', 'width height'], HTMLTextAreaElement: ['dirName', '', 'minLength'], HTMLSelectElement: ['', '', 'size'],
    HTMLDataElement: ['value'], HTMLDetailsElement: ['name'], HTMLDialogElement: ['closedBy'], HTMLDListElement: ['', 'compact'], HTMLMenuElement: ['', 'compact'], HTMLUListElement: ['type', 'compact'], HTMLOListElement: ['type', 'reversed compact'], HTMLLIElement: ['type', '', 'value'],
    HTMLEmbedElement: ['type width height align name', '', '', 'src'], HTMLFieldSetElement: ['name', 'disabled'], HTMLFontElement: ['color face size'], HTMLFormElement: ['rel'], HTMLIFrameElement: ['csp align scrolling frameBorder marginHeight marginWidth', '', '', 'longDesc'],
    HTMLImageElement: ['name align border lowsrc', '', 'hspace vspace', 'longDesc'], HTMLLegendElement: ['align'], HTMLLinkElement: ['charset rev target'], HTMLMapElement: ['name'], HTMLMetaElement: ['scheme'], HTMLModElement: ['dateTime', '', '', 'cite'],
    HTMLObjectElement: ['type name useMap width height align archive code standby codeType border', 'declare', 'hspace vspace', 'data codeBase'], HTMLOptGroupElement: ['label', 'disabled'], HTMLOutputElement: ['name'], HTMLParamElement: ['name value type valueType'], HTMLScriptElement: ['event'],
    HTMLSourceElement: ['', '', 'width height'], HTMLTableCaptionElement: ['align'], HTMLTableCellElement: ['headers align axis height width ch chOff vAlign bgColor abbr scope', 'noWrap'], HTMLTableColElement: ['align ch chOff vAlign width'], HTMLTableElement: ['align border frame rules summary width bgColor cellPadding cellSpacing'],
    HTMLTableRowElement: ['align ch chOff vAlign bgColor'], HTMLTableSectionElement: ['align ch chOff vAlign'], HTMLTrackElement: ['kind srclang label', 'default', '', 'src'], HTMLVideoElement: ['', 'disablePictureInPicture'],
  };
  for (const name in reflect) {
    const proto = G[name] && G[name].prototype, [a, b, c, d] = reflect[name];
    if (!proto) continue;
    const left = all => (all || '').split(' ').filter(n => n && !Object.hasOwn(proto, n)).join(' ');
    for (const [how, all] of [[text, left(a)], [flag, left(b)], [whole, left(c)], [links, left(d)]]) if (all) how(all, proto);
  }
  const spanned = G.HTMLTableColElement; if (spanned) whole('span', spanned.prototype, 1);
  if (G.HTMLOListElement) whole('start', G.HTMLOListElement.prototype, 1);
  const numbers = (C, all) => { for (const k in all) accessor(C.prototype, k, function () { const v = parseFloat(made.getAttribute.call(this, k)); return isNaN(v) ? all[k] : v; }, function (v) { made.setAttribute.call(this, k, +v); }); };
  if (G.HTMLProgressElement) {
    numbers(G.HTMLProgressElement, { value: 0, max: 1 });
    hide(G.HTMLProgressElement.prototype, { get position() { return made.hasAttribute.call(this, 'value') ? this.value / this.max : -1; }, get labels() { return document.querySelectorAll(`label[for="${CSS.escape(this.id)}"]`); } });
  }
  if (G.HTMLMeterElement) numbers(G.HTMLMeterElement, { value: 0, min: 0, max: 1, low: 0, high: 1, optimum: 0.5 });
  if (G.HTMLDataListElement) hide(G.HTMLDataListElement.prototype, { get options() { return live(() => [...this.querySelectorAll('option')]); } });
  if (G.HTMLMapElement) hide(G.HTMLMapElement.prototype, { get areas() { return live(() => [...this.querySelectorAll('area')]); } });
  if (G.HTMLFieldSetElement) hide(G.HTMLFieldSetElement.prototype, { type: 'fieldset', get form() { return this.closest('form'); }, get elements() { return live(() => [...this.querySelectorAll('input,select,textarea,button,fieldset,output,object')]); }, willValidate: false, validationMessage: '', checkValidity: () => true, reportValidity: () => true, setCustomValidity() { } });
  hide(G.HTMLImageElement.prototype, { get x() { return Math.round(place(this)[0]); }, get y() { return Math.round(place(this)[1]); } });
  const tablePart = (tag, after) => ({
    make() { let el = this.children.find(c => c.localName === tag); if (!el) { el = document.createElement(tag); this.insertBefore(el, after(this)); } return el; },
    drop() { this.children.find(c => c.localName === tag)?.remove(); },
  });
  const inTable = {}, notHead = t => t.children.find(c => !/^(caption|colgroup|thead)$/.test(c.localName)) ?? null;
  for (const [tag, N2, after] of [['caption', 'Caption', t => t.firstChild], ['thead', 'THead', t => t.children.find(c => !/^(caption|colgroup)$/.test(c.localName)) ?? null], ['tfoot', 'TFoot', () => null]]) {
    const { make, drop } = tablePart(tag, after);
    inTable['create' + N2] = make; inTable['delete' + N2] = drop;
  }
  hide(G.HTMLTableElement.prototype, {
    ...inTable, get caption() { return this.children.find(c => c.localName === 'caption') ?? null; }, set caption(el) { this.deleteCaption(); if (el) this.prepend(el); },
    createTBody() { const el = document.createElement('tbody'), last = this.children.filter(c => c.localName === 'tbody').pop(); this.insertBefore(el, last ? last.nextSibling : notHead(this)); return el; },
    deleteRow(i) { const all = this.rows, at = i === -1 ? all.length - 1 : i; if (i < -1 || i >= all.length) throw new DOMException('The index provided is outside the range.', 'IndexSizeError'); all[at]?.remove(); },
  });
  hide(G.HTMLTableRowElement.prototype, { get sectionRowIndex() { const p = this.parentNode; return p ? p.children.filter(c => c.localName === 'tr').indexOf(this) : -1; } });
  constants(G.HTMLMediaElement, { NETWORK_EMPTY: 0, NETWORK_IDLE: 1, NETWORK_LOADING: 2, NETWORK_NO_SOURCE: 3, HAVE_NOTHING: 0, HAVE_METADATA: 1, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, HAVE_ENOUGH_DATA: 4 });
  known('TimeRanges'); known('TextTrackList', EventTarget); known('TextTrack', EventTarget); known('MediaError');
  const noTimes = Object.create(G.TimeRanges.prototype, { length: { value: 0 } });
  hide(G.HTMLMediaElement.prototype, { error: null, seeking: false, defaultPlaybackRate: 1, get played() { return noTimes; }, get seekable() { return noTimes; }, preservesPitch: true, srcObject: null });
  hide(G.HTMLVideoElement.prototype, { videoWidth: 0, videoHeight: 0 });

  // Those of drawings, each by its tag.
  const drawnKind = (name, tag, parent) => { const C = known('SVG' + name + 'Element', parent); for (const t of new Set([tag, tag.toLowerCase()])) if (t) N.proto('svg:' + t, C.prototype); return C; };
  const graphics = known('SVGGraphicsElement', SVGElement);
  Object.setPrototypeOf(SVGSVGElement.prototype, graphics.prototype);
  N.proto('svg:svg', SVGSVGElement.prototype);
  hide(graphics.prototype, { getCTM() { return new G.DOMMatrix(); }, getScreenCTM() { const m = new G.DOMMatrix(), r = this.getBoundingClientRect(); m.e = r.x; m.f = r.y; return m; }, getBBox() { const r = this.getBoundingClientRect(); return new DOMRect(0, 0, r.width, r.height); }, get nearestViewportElement() { return this.parentElement?.closest('svg') ?? null; }, get farthestViewportElement() { return this.closest('svg'); } });
  const geometry = drawnKind('Geometry', '', graphics), content = drawnKind('TextContent', '', graphics), positioned = drawnKind('TextPositioning', '', content), gradient = drawnKind('Gradient', '', SVGElement), moving = drawnKind('Animation', '', SVGElement);
  for (const [parent, all] of [
    [geometry, 'Path:path Rect:rect Circle:circle Ellipse:ellipse Line:line Polyline:polyline Polygon:polygon'], [graphics, 'G:g Defs:defs Use:use Image:image Switch:switch A:a ForeignObject:foreignObject'], [positioned, 'Text:text TSpan:tspan'], [content, 'TextPath:textPath'],
    [gradient, 'LinearGradient:linearGradient RadialGradient:radialGradient'], [moving, 'Animate:animate AnimateMotion:animateMotion AnimateTransform:animateTransform Set:set'],
    [SVGElement, 'Symbol:symbol ClipPath:clipPath Mask:mask Marker:marker Pattern:pattern Stop:stop Style:style Script:script Title:title Desc:desc Metadata:metadata View:view MPath:mpath Filter:filter ' + 'Blend ColorMatrix ComponentTransfer Composite ConvolveMatrix DiffuseLighting DisplacementMap DistantLight DropShadow Flood FuncA FuncB FuncG FuncR GaussianBlur Image Merge MergeNode Morphology Offset PointLight SpecularLighting SpotLight Tile Turbulence'.split(' ').map(n => `FE${n}:fe${n}`).join(' ')],
  ]) for (const one of all.split(' ')) drawnKind(...one.split(':'), parent);
  // What an attribute of a drawing says, as an object that follows it.
  const animated = (name, read, write) => {
    const C = known(name, Object);
    return (el, attr) => {
      const own = Object.create(C.prototype);
      const base = () => read(el, attr);
      Object.defineProperty(own, 'baseVal', { get: base, set: v => write && write(el, attr, v), configurable: true, enumerable: true });
      Object.defineProperty(own, 'animVal', { get: base, configurable: true, enumerable: true });
      return own;
    };
  };
  const SVGLength = known('SVGLength', Object);
  const units = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc'], long = { px: 1, '': 1, cm: 96 / 2.54, mm: 9.6 / 2.54, in: 96, pt: 4 / 3, pc: 16, em: 16, ex: 8 };
  const lengthOf = (el, attr) => {
    const l = Object.create(SVGLength.prototype), said = () => { const m = /^\s*([-+.\deE]+?)(%|[a-z]{2})?\s*$/.exec(el.getAttribute(attr) ?? (el.localName === 'svg' && /width|height/.test(attr) ? '100%' : '0')); return m ? [parseFloat(m[1]) || 0, m[2] ?? ''] : [0, '']; };
    const box = () => { const v = (el.ownerSVGElement ?? el).viewBox?.baseVal, r = !v?.width && (el.ownerSVGElement ?? el).getBoundingClientRect(); return [v?.width || r.width || 0, v?.height || r.height || 0]; };
    const whole = () => { const [w, h] = el.localName === 'svg' && !el.ownerSVGElement ? (r => [r.width, r.height])(el.getBoundingClientRect()) : box(); return /^(x|cx|x1|x2|width|rx)$/.test(attr) ? w : /^(y|cy|y1|y2|height|ry)$/.test(attr) ? h : Math.hypot(w, h) / Math.SQRT2; };
    const of = { value: [() => { const [n, u] = said(); return u === '%' ? (el.localName === 'svg' && !el.ownerSVGElement ? n / 100 * whole() / (n / 100 || 1) : n * whole() / 100) : n * (long[u] ?? 1); }, v => el.setAttribute(attr, String(+v))], valueInSpecifiedUnits: [() => said()[0], v => el.setAttribute(attr, v + said()[1])], valueAsString: [() => said().join(''), v => el.setAttribute(attr, v)], unitType: [() => { const u = said()[1]; return u ? units.indexOf(u) : 1; }] };
    for (const k in of) Object.defineProperty(l, k, { get: of[k][0], set: of[k][1], configurable: true, enumerable: true });
    return hide(l, { newValueSpecifiedUnits(u, v) { el.setAttribute(attr, v + units[u]); }, convertToSpecifiedUnits() { } });
  };
  units.slice(1).forEach((u, n) => { Object.defineProperty(SVGLength, 'SVG_LENGTHTYPE_' + ['NUMBER', 'PERCENTAGE', 'EMS', 'EXS', 'PX', 'CM', 'MM', 'IN', 'PT', 'PC'][n], { value: n + 1 }); });
  const asLength = animated('SVGAnimatedLength', lengthOf), asString = animated('SVGAnimatedString', (el, a) => el.getAttribute(a) ?? (a === 'href' ? el.getAttribute('xlink:href') : null) ?? '', (el, a, v) => el.setAttribute(a, v));
  const asNumber = animated('SVGAnimatedNumber', (el, a) => parseFloat(el.getAttribute(a)) || 0, (el, a, v) => el.setAttribute(a, v)), asWord = animated('SVGAnimatedEnumeration', () => 1);
  const asRect = animated('SVGAnimatedRect', (el, a) => { const v = (el.getAttribute(a) ?? '').trim().split(/[\s,]+/).map(Number); return v.length === 4 && !v.some(isNaN) ? new DOMRect(...v) : new DOMRect(); });
  const asPicture = animated('SVGAnimatedPreserveAspectRatio', (el, a) => ({ align: 6, meetOrSlice: / slice/.test(el.getAttribute(a) ?? '') ? 2 : 1 }));
  const follow = (names, make, attrs) => {
    for (const name of names.split(' ')) for (const attr of attrs.split(' ')) {
      const held = new WeakMap();
      Object.defineProperty(G['SVG' + name + 'Element'].prototype, attr, { get() { if (!held.has(this)) held.set(this, make(this, attr)); return held.get(this); }, configurable: true, enumerable: true });
    }
  };
  follow('SVG Rect Image Use ForeignObject', asLength, 'x y width height'); follow('Rect Ellipse', asLength, 'rx ry'); follow('Circle Ellipse', asLength, 'cx cy'); follow('Circle', asLength, 'r'); follow('Line', asLength, 'x1 y1 x2 y2');
  follow('SVG Symbol Marker Pattern', asRect, 'viewBox'); follow('SVG Image Symbol', asPicture, 'preserveAspectRatio'); follow('Use A Image LinearGradient RadialGradient', asString, 'href'); follow('A', asString, 'target'); follow('Stop', asNumber, 'offset'); follow('ClipPath', asWord, 'clipPathUnits');
  {
    const held = new WeakMap(), all = Object.getOwnPropertyDescriptor(Element.prototype, 'className') ?? {};
    Object.defineProperty(SVGElement.prototype, 'className', { get() { if (!held.has(this)) held.set(this, asString(this, 'class')); return held.get(this); }, set() { }, configurable: true, enumerable: all.enumerable ?? true });
  }
  known('SVGPoint', Object, () => new G.DOMPoint());
  hide(SVGSVGElement.prototype, { createSVGPoint: () => new G.DOMPoint(), createSVGMatrix: () => new G.DOMMatrix(), createSVGRect: () => new DOMRect(), getElementById(id) { return this.querySelector('#' + CSS.escape(id)); }, pauseAnimations() { }, unpauseAnimations() { }, animationsPaused: () => false, getCurrentTime: () => 0, setCurrentTime() { } });

  // ----- sheets -----

  const StyleSheet = known('StyleSheet');
  Object.setPrototypeOf(CSSStyleSheet.prototype, StyleSheet.prototype);
  const list = (name, item) => { const C = known(name); Object.setPrototypeOf(C.prototype, Array.prototype); hide(C.prototype, { item(i) { return this[i] ?? null; }, ...item }); return C; };
  const StyleSheetList = list('StyleSheetList'), CSSRuleList = list('CSSRuleList'), MediaList = known('MediaList');
  const sheetsNow = Object.getOwnPropertyDescriptor(Document.prototype, 'styleSheets').get;
  hide(Document.prototype, { get styleSheets() { return Object.setPrototypeOf(sheetsNow.call(this).filter(Boolean), StyleSheetList.prototype); } });
  const CSSRule = known('CSSRule'), Grouping = known('CSSGroupingRule', CSSRule), Condition = known('CSSConditionRule', Grouping);
  constants(CSSRule, { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, MARGIN_RULE: 9, NAMESPACE_RULE: 10, COUNTER_STYLE_RULE: 11, SUPPORTS_RULE: 12, FONT_FEATURE_VALUES_RULE: 14 });
  const ruleKinds = { '': [known('CSSStyleRule', CSSRule), 1], '@media': [known('CSSMediaRule', Condition), 4], '@supports': [known('CSSSupportsRule', Condition), 12], '@container': [known('CSSContainerRule', Condition), 0], '@layer': [known('CSSLayerBlockRule', Grouping), 0], '@import': [known('CSSImportRule', CSSRule), 3], '@font-face': [known('CSSFontFaceRule', CSSRule), 5], '@page': [known('CSSPageRule', Grouping), 6], '@keyframes': [known('CSSKeyframesRule', CSSRule), 7], '@namespace': [known('CSSNamespaceRule', CSSRule), 10], '@property': [known('CSSPropertyRule', CSSRule), 0], '@scope': [known('CSSScopeRule', Grouping), 0], '@starting-style': [known('CSSStartingStyleRule', Grouping), 0], '@counter-style': [known('CSSCounterStyleRule', CSSRule), 11] };
  known('CSSKeyframeRule', CSSRule); known('CSSLayerStatementRule', CSSRule);
  const dressRule = (rule, sheet, parent = null) => {
    if (rule instanceof CSSRule) return rule;
    const [C, type] = ruleKinds[(/^@[\w-]+/.exec(rule.cssText) || [''])[0].replace('-webkit-', '').toLowerCase()] || [CSSRule, 0];
    Object.setPrototypeOf(rule, C.prototype);
    Object.assign(rule, { type, parentStyleSheet: sheet, parentRule: parent });
    if (type === 4) rule.media = Object.assign(Object.create(MediaList.prototype), { mediaText: rule.conditionText, length: rule.conditionText.split(',').length });
    if (type === 7) rule.name = rule.conditionText;
    if (type === 5) rule.style = new CSSStyleDeclaration(() => rule.cssText.slice(rule.cssText.indexOf('{') + 1, rule.cssText.lastIndexOf('}')), () => { }, true);
    if (rule.cssRules) { rule.cssRules.forEach(r => dressRule(r, sheet, rule)); Object.setPrototypeOf(rule.cssRules, CSSRuleList.prototype); }
    return rule;
  };
  const rulesNow = Object.getOwnPropertyDescriptor(CSSStyleSheet.prototype, 'cssRules').get;
  hide(CSSStyleSheet.prototype, { get cssRules() { const all = rulesNow.call(this); for (const r of all) dressRule(r, this); return Object.setPrototypeOf(all, CSSRuleList.prototype); }, ownerRule: null });

  // ----- the window -----

  only(history, 'History'); only(screen, 'Screen', EventTarget); only(selection, 'Selection'); only(G.visualViewport, 'VisualViewport', EventTarget); only(fonts, 'FontFaceSet', EventTarget);
  only(crypto, 'Crypto'); only(crypto.subtle, 'SubtleCrypto'); only(performance, 'Performance', EventTarget);
  const { PerformanceEntry } = { PerformanceEntry: known('PerformanceEntry') };
  for (const n of ['Mark', 'Measure', 'ResourceTiming', 'PaintTiming', 'ObserverEntryList']) known('Performance' + n, n === 'ObserverEntryList' ? Object : PerformanceEntry);
  known('PerformanceNavigationTiming', G.PerformanceResourceTiming); known('PerformanceTiming'); known('PerformanceNavigation');
  known('MutationRecord'); known('ResizeObserverEntry'); known('ResizeObserverSize'); known('DOMStringMap'); known('DOMStringList'); known('IdleDeadline');
  known('ValidityState'); known('ElementInternals'); known('CustomStateSet', Set); known('FileList'); known('PluginArray'); known('MimeTypeArray'); known('Permissions'); known('PermissionStatus', EventTarget); known('Geolocation'); known('MediaDevices', EventTarget); known('Clipboard', EventTarget); known('StorageManager'); known('LockManager');
  known('FontFace', Object, function (family, source, how) { return Object.assign(Object.create(G.FontFace.prototype), { family, style: 'normal', weight: 'normal', stretch: 'normal', unicodeRange: 'U+0-10FFFF', display: 'auto', ...how, status: 'loaded', load() { return Promise.resolve(this); }, get loaded() { return Promise.resolve(this); } }); });
  Object.setPrototypeOf(G.DOMMatrix.prototype, Object.prototype);
  known('DOMRectList', Array); known('DOMPointReadOnly', G.DOMPoint, (...a) => new G.DOMPoint(...a)); hide(G.DOMPoint, { fromPoint: p => new G.DOMPoint(p.x, p.y, p.z, p.w) });
  const ReaderKinds = ['ReadableStreamDefaultReader', 'ReadableStreamDefaultController', 'WritableStreamDefaultWriter', 'WritableStreamDefaultController', 'TransformStreamDefaultController'];
  for (const n of ReaderKinds) if (!(n in G)) known(n);
  known('CountQueuingStrategy', Object, function ({ highWaterMark }) { return Object.assign(Object.create(G.CountQueuingStrategy.prototype), { highWaterMark, size: () => 1 }); });
  known('ByteLengthQueuingStrategy', Object, function ({ highWaterMark }) { return Object.assign(Object.create(G.ByteLengthQueuingStrategy.prototype), { highWaterMark, size: v => v.byteLength }); });
  // Work that is to be done some time, by how much it matters.
  const later = { 'user-blocking': 0, 'user-visible': 1, background: 5 };
  give({
    scheduler: {
      postTask: (f, { priority = 'user-visible', delay = 0, signal } = {}) => new Promise((yes, no) => {
        if (signal && signal.aborted) return no(signal.reason);
        const t = setTimeout(() => { try { yes(f()); } catch (e) { no(e); } }, delay + (later[priority] ?? 1));
        if (signal) signal.addEventListener('abort', () => { clearTimeout(t); no(signal.reason); });
      }),
      yield: () => new Promise(yes => setTimeout(yes)),
    },
    clientInformation: navigator, event: undefined, offscreenBuffering: true, originAgentCluster: false, captureEvents() { }, releaseEvents() { }, moveBy() { }, resizeBy() { }, find: () => false,
    webkitRequestAnimationFrame: requestAnimationFrame, webkitCancelAnimationFrame: cancelAnimationFrame,
  });
  only(G.scheduler, 'Scheduler');
  for (const name of ['locationbar', 'menubar', 'personalbar', 'scrollbars', 'statusbar', 'toolbar']) G[name] = { visible: true };
  const newer = 'beforematch beforetoggle command contentvisibilityautostatechange contextlost contextrestored cuechange formdata gotpointercapture lostpointercapture mousewheel search securitypolicyviolation selectionchange selectstart slotchange transitioncancel webkitanimationend webkitanimationiteration webkitanimationstart webkittransitionend';
  for (const C of [HTMLElement, SVGElement, Document, Window]) handlers(C.prototype, newer.split(' ').filter(n => !(('on' + n) in C.prototype)).join(' '));
  handlers(Element.prototype, 'beforecopy beforecut beforepaste fullscreenchange fullscreenerror');
  handlers(Document.prototype, 'fullscreenchange fullscreenerror freeze resume pointerlockchange pointerlockerror');
  hide(G.DOMException.prototype, { get code() { return Object.hasOwn(codes, this.name) ? codes[this.name] : 0; } });
  }
})
