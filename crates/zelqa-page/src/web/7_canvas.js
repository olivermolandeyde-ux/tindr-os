  // SPDX-License-Identifier: Apache-2.0
  // What is drawn on a canvas (HTML 4.12.5). Paths are kept as numbers in the canvas's own
  // pixels: 0 moves, 1 is a line, 2 a curve and 3 closes.

  const unit = () => [1, 0, 0, 1, 0, 0];
  const times = ([a, b, c, d, e, f], [g, h, i, j, k, l]) => [a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f];
  const undone = ([a, b, c, d, e, f]) => { const w = a * d - b * c; return w ? [d / w, -b / w, -c / w, a / w, (c * f - d * e) / w, (b * e - a * f) / w] : null; };
  const sixOf = m => m === undefined || m === null ? unit() : [m.a ?? m.m11 ?? 1, m.b ?? m.m12 ?? 0, m.c ?? m.m21 ?? 0, m.d ?? m.m22 ?? 1, m.e ?? m.m41 ?? 0, m.f ?? m.m42 ?? 0].map(Number);
  const fine = (...all) => all.every(v => Number.isFinite(+v));

  // What builds a path, for a context and for a path by itself.
  const steps = {
    moveTo(x, y) { if (fine(x, y)) this[state].move(+x, +y); },
    lineTo(x, y) { if (fine(x, y)) this[state].line(+x, +y); },
    closePath() { const s = this[state]; if (s.path.length && s.path.at(-1) !== 3) { s.path.push(3); s.at = s.from; s.closed = true; } },
    bezierCurveTo(a, b, c, d, x, y) { if (fine(a, b, c, d, x, y)) { const s = this[state]; s.need(+a, +b); s.curve(+a, +b, +c, +d, +x, +y); } },
    quadraticCurveTo(a, b, x, y) {
      if (!fine(a, b, x, y)) return;
      const s = this[state];
      s.need(+a, +b);
      const [px, py] = s.at;
      s.curve(px + (a - px) * 2 / 3, py + (b - py) * 2 / 3, +x + (a - x) * 2 / 3, +y + (b - y) * 2 / 3, +x, +y);
    },
    rect(x, y, w, h) {
      if (!fine(x, y, w, h)) return;
      [x, y, w, h] = [+x, +y, +w, +h];
      const s = this[state];
      s.move(x, y); s.line(x + w, y); s.line(x + w, y + h); s.line(x, y + h); this.closePath(); s.move(x, y);
    },
    roundRect(x, y, w, h, r = 0) {
      if (!fine(x, y, w, h)) return;
      [x, y, w, h] = [+x, +y, +w, +h];
      const list = (Array.isArray(r) || r && typeof r === 'object' && Symbol.iterator in r ? [...r] : [r]).map(v => typeof v === 'object' ? [+v.x || 0, +v.y || 0] : [+v || 0, +v || 0]);
      if (!list.length || list.length > 4) throw new RangeError('There may be one to four corners.');
      if (list.some(([a, b]) => a < 0 || b < 0)) throw new RangeError('A corner cannot be less than nothing.');
      const [tl, tr = tl, br = tl, bl = tr] = list, k = Math.min(1, Math.abs(w) / Math.max(tl[0] + tr[0], bl[0] + br[0], 1e-9), Math.abs(h) / Math.max(tl[1] + bl[1], tr[1] + br[1], 1e-9));
      const [sx, sy] = [w < 0 ? -k : k, h < 0 ? -k : k], s = this[state], c = 0.44771525;
      const [A, B, C, D] = [tl, tr, br, bl].map(([a, b]) => [a * sx, b * sy]);
      s.move(x + A[0], y);
      s.line(x + w - B[0], y); s.curve(x + w - B[0] * c, y, x + w, y + B[1] * c, x + w, y + B[1]);
      s.line(x + w, y + h - C[1]); s.curve(x + w, y + h - C[1] * c, x + w - C[0] * c, y + h, x + w - C[0], y + h);
      s.line(x + D[0], y + h); s.curve(x + D[0] * c, y + h, x, y + h - D[1] * c, x, y + h - D[1]);
      s.line(x, y + A[1]); s.curve(x, y + A[1] * c, x + A[0] * c, y, x + A[0], y);
      this.closePath(); s.move(x, y);
    },
    arc(x, y, r, a, b, back = false) { steps.ellipse.call(this, x, y, r, r, 0, a, b, back); },
    ellipse(x, y, rx, ry, turn, a, b, back = false) {
      if (!fine(x, y, rx, ry, turn, a, b)) return;
      if (rx < 0 || ry < 0) throw new DOMException('A circle cannot be less than nothing.', 'IndexSizeError');
      const all = 2 * Math.PI, s = this[state];
      let far = b - a;
      if (back ? far <= -all : far >= all) far = back ? -all : all;
      else if (back) { far %= all; if (far > 0) far -= all; } else { far %= all; if (far < 0) far += all; }
      const [cos, sin] = [Math.cos(turn), Math.sin(turn)];
      const at = (c, d) => [x + rx * c * cos - ry * d * sin, y + rx * c * sin + ry * d * cos];
      const [px, py] = at(Math.cos(a), Math.sin(a));
      s.path.length ? s.line(px, py) : s.move(px, py);
      const n = Math.ceil(Math.abs(far) / (Math.PI / 2) - 1e-9), one = far / n, k = 4 / 3 * Math.tan(one / 4);
      for (let i = 0; i < n; i++) {
        const t = a + i * one, u = t + one, [c0, s0, c1, s1] = [Math.cos(t), Math.sin(t), Math.cos(u), Math.sin(u)];
        s.curve(...at(c0 - k * s0, s0 + k * c0), ...at(c1 + k * s1, s1 - k * c1), ...at(c1, s1));
      }
    },
    arcTo(x1, y1, x2, y2, r) {
      if (!fine(x1, y1, x2, y2, r)) return;
      if (r < 0) throw new DOMException('A circle cannot be less than nothing.', 'IndexSizeError');
      const s = this[state];
      s.need(+x1, +y1);
      const [x0, y0] = s.at, [ax, ay, bx, by] = [x0 - x1, y0 - y1, x2 - x1, y2 - y1];
      const [la, lb] = [Math.hypot(ax, ay), Math.hypot(bx, by)], cross = ax * by - ay * bx;
      if (!la || !lb || !r || Math.abs(cross) < 1e-9) return s.line(+x1, +y1);
      const half = Math.acos(Math.max(-1, Math.min(1, (ax * bx + ay * by) / la / lb))) / 2, far = r / Math.tan(half), out = r / Math.sin(half);
      const [mx, my] = [ax / la + bx / lb, ay / la + by / lb], lm = Math.hypot(mx, my), [cx, cy] = [x1 + mx / lm * out, y1 + my / lm * out];
      const [p, q] = [[x1 + ax / la * far, y1 + ay / la * far], [x1 + bx / lb * far, y1 + by / lb * far]];
      steps.arc.call(this, cx, cy, r, Math.atan2(p[1] - cy, p[0] - cx), Math.atan2(q[1] - cy, q[0] - cx), cross > 0);
    },
  };
  // A path being built, and how places are moved as they are taken in.
  const track = () => ({
    path: [], by: unit(), at: [0, 0], from: [0, 0], closed: false,
    to(x, y) { const [a, b, c, d, e, f] = this.by; return [a * x + c * y + e, b * x + d * y + f]; },
    move(x, y) { this.path.push(0, ...this.to(x, y)); this.at = this.from = [x, y]; this.closed = false; },
    need(x, y) { if (!this.path.length) this.move(x, y); else if (this.closed) this.move(...this.at); },
    line(x, y) { if (!this.path.length) return this.move(x, y); if (this.closed) this.move(...this.at); this.path.push(1, ...this.to(x, y)); this.at = [x, y]; },
    curve(a, b, c, d, x, y) { this.path.push(2, ...this.to(a, b), ...this.to(c, d), ...this.to(x, y)); this.at = [x, y]; },
  });
  const turnedPath = (path, by) => {
    const t = track(), out = [];
    t.by = by;
    for (let i = 0; i < path.length;) {
      const kind = path[i++];
      out.push(kind);
      for (let n = kind === 2 ? 3 : kind === 3 ? 0 : 1; n > 0; n--) { out.push(...t.to(path[i], path[i + 1])); i += 2; }
    }
    return out;
  };
  class Path2D {
    constructor(from) {
      this[state] = track();
      if (from instanceof Path2D) this[state].path = from[state].path.slice();
      else if (from !== undefined) this[state].path = N.outline(String(from));
    }
    addPath(p, m) { this[state].path.push(...turnedPath(p[state].path, sixOf(m))); }
  }
  hide(Path2D.prototype, steps);

  const inkOf = text => N.ink(String(text));
  const hexOf = ([r, g, b, a]) => {
    if (a === 255) return '#' + [r, g, b].map(v => v.toString(16).padStart(2, '0')).join('');
    const two = Math.round(a / 2.55) / 100;
    return `rgba(${r}, ${g}, ${b}, ${Math.round(two * 255) === a ? two : Math.round(a / 0.255) / 1000})`;
  };
  class CanvasGradient {
    addColorStop(at, text) {
      at = +at;
      if (!(at >= 0 && at <= 1)) throw new DOMException('A colour stands between 0 and 1.', 'IndexSizeError');
      const ink = inkOf(text);
      if (!ink) throw new DOMException('That is no colour.', 'SyntaxError');
      this[state].stops.push(at, ...ink);
    }
  }
  class CanvasPattern { setTransform(m) { this[state].by = sixOf(m); } }
  class TextMetrics { }
  const ImageData = function ImageData(a, b, c) {
    if (!new.target) throw new TypeError("Constructor ImageData requires 'new'");
    const [data, width, height] = typeof a === 'number' ? [new Uint8ClampedArray(a * b * 4), a, b] : [a, b, c ?? a.length / 4 / b];
    if (!(width > 0 && height > 0) || data.length !== width * height * 4) throw new DOMException('Its size does not fit.', 'IndexSizeError');
    return Object.assign(Object.create(new.target.prototype), { data, width, height, colorSpace: 'srgb' });
  };

  // The element whose pixels are drawn: a canvas, a picture, or what stands for one.
  const sourceOf = s => {
    if (s instanceof ImageBitmap || s instanceof OffscreenCanvas) return s[state].canvas;
    if (s && (s.localName === 'img' || s.localName === 'image' || s.localName === 'canvas' || s.localName === 'video')) return s;
    throw new TypeError('That is no picture to draw.');
  };
  const sizeOf = s => { const all = N.pixelSize(s); return all && s.localName === 'img' && s.naturalWidth ? [s.naturalWidth, s.naturalHeight, all] : all && [...all, all]; };

  const plain = () => ({
    by: unit(), fill: '#000000', stroke: '#000000', alpha: 1, mode: 'source-over', cut: -1, wide: 1, cap: 'butt', join: 'miter', miter: 10, dash: [], off: 0,
    shadeX: 0, shadeY: 0, blur: 0, shade: 'rgba(0, 0, 0, 0)', font: '10px sans-serif', align: 'start', base: 'alphabetic', way: 'ltr', spacing: '0px', wordSpacing: '0px', smooth: true, quality: 'low', filter: 'none',
  });
  class CanvasRenderingContext2D {
    constructor(canvas) {
      if (!canvas) throw new TypeError('Illegal constructor');
      this[state] = Object.assign(track(), { canvas, own: plain(), saved: [] });
    }
    get canvas() { return this[state].canvas[state]?.stands ?? this[state].canvas; }
    save() { const s = this[state]; if (s.saved.length < 10000) s.saved.push({ ...s.own }); }
    restore() { const s = this[state]; if (s.saved.length) { s.own = s.saved.pop(); s.by = s.own.by; } }
    reset() { const s = this[state]; Object.assign(s, track(), { own: plain(), saved: [] }); N.board(s.canvas, s.canvas.width, s.canvas.height); }
    isContextLost() { return false; }
    getContextAttributes() { return { alpha: true, desynchronized: false, colorSpace: 'srgb', willReadFrequently: false }; }

    transform(...m) { if (fine(...m)) this[state].by = this[state].own.by = times(this[state].by, m.map(Number)); }
    setTransform(...m) { if (m.length < 6) m = sixOf(m[0]); if (fine(...m)) this[state].by = this[state].own.by = m.map(Number); }
    resetTransform() { this[state].by = this[state].own.by = unit(); }
    getTransform() { const [a, b, c, d, e, f] = this[state].by; return new G.DOMMatrix([a, b, c, d, e, f]); }
    translate(x, y) { this.transform(1, 0, 0, 1, x, y); }
    scale(x, y) { this.transform(x, 0, 0, y, 0, 0); }
    rotate(a) { const [c, s] = [Math.cos(a), Math.sin(a)]; this.transform(c, s, -s, c, 0, 0); }

    beginPath() { Object.assign(this[state], { path: [], closed: false }); }
    fill(a, b) { const [path, rule] = pathOf(this, a, b); draw(this, rule === 'evenodd' ? 1 : 0, path, 'fill'); }
    stroke(a) { draw(this, 2, pathOf(this, a)[0], 'stroke'); }
    clip(a, b) { const s = this[state], [path, rule] = pathOf(this, a, b); s.own.cut = N.cut(s.canvas, path, rule === 'evenodd', s.own.cut); }
    isPointInPath(a, b, c, d) { const own = a instanceof Path2D, [path] = pathOf(this, own ? a : undefined), [x, y, rule] = own ? [b, c, d] : [a, b, c]; return fine(x, y) && N.inPath(path, x, y, rule === 'evenodd'); }
    isPointInStroke(a, b, c) {
      const own = a instanceof Path2D, [path] = pathOf(this, own ? a : undefined), [x, y] = own ? [b, c] : [a, b], half = this.lineWidth / 2 * Math.sqrt(Math.abs(this[state].by[0] * this[state].by[3] - this[state].by[1] * this[state].by[2]));
      let px = 0, py = 0, near = false;
      const to = (qx, qy) => { const [dx, dy] = [qx - px, qy - py], t = Math.max(0, Math.min(1, ((x - px) * dx + (y - py) * dy) / (dx * dx + dy * dy || 1))); near ||= Math.hypot(px + t * dx - x, py + t * dy - y) <= half; [px, py] = [qx, qy]; };
      for (let i = 0; i < path.length;) { const k = path[i++]; if (k === 0) [px, py] = [path[i], path[i + 1]]; else if (k === 1) to(path[i], path[i + 1]); else if (k === 2) to(path[i + 4], path[i + 5]); i += [2, 2, 6, 0][k]; }
      return near;
    }
    fillRect(x, y, w, h) { if (fine(x, y, w, h)) draw(this, 0, squared(this, x, y, w, h), 'fill'); }
    strokeRect(x, y, w, h) { if (fine(x, y, w, h)) draw(this, 2, squared(this, x, y, w, h), 'stroke'); }
    clearRect(x, y, w, h) { const s = this[state]; if (fine(x, y, w, h)) N.draw(s.canvas, 0, squared(this, x, y, w, h), [0, 0, 0, 0, 255], null, 'destination-out', [1, 0, 0, 0, 0, 0, 0, 0, s.own.cut], []); }

    createLinearGradient(x0, y0, x1, y1) { return gradient([1, x0, y0, x1, y1], x0 === x1 && y0 === y1); }
    createRadialGradient(x0, y0, r0, x1, y1, r1) { if (r0 < 0 || r1 < 0) throw new DOMException('A circle cannot be less than nothing.', 'IndexSizeError'); return gradient([2, x1, y1, r1, x0, y0, r0], x0 === x1 && y0 === y1 && r0 === r1); }
    createConicGradient(a, x, y) { return gradient([4, x, y, a / 2 / Math.PI], false); }
    createPattern(of, how) {
      if (!/^(repeat|repeat-x|repeat-y|no-repeat|)$/.test(how ?? '')) throw new DOMException('That is no way to repeat.', 'SyntaxError');
      const el = sourceOf(of), size = N.pixelSize(el);
      if (!size) return null;
      // As it is now, whatever is drawn on it later.
      const own = document.createElement('canvas');
      [own.width, own.height] = size;
      own.getContext('2d').drawImage(of, 0, 0, ...size);
      const p = Object.create(CanvasPattern.prototype);
      hide(p, { [state]: { own, over: [how !== 'repeat-y' && how !== 'no-repeat', how !== 'repeat-x' && how !== 'no-repeat'], by: unit() } });
      return p;
    }

    drawImage(of, ...n) {
      const el = sourceOf(of), size = sizeOf(el);
      if (!size || !fine(...n)) return;
      n = n.map(Number);
      const [w, h, real] = size;
      let [sx, sy, sw, sh, dx, dy, dw, dh] = n.length < 4 ? [0, 0, w, h, n[0], n[1], w, h] : n.length < 8 ? [0, 0, w, h, ...n] : n;
      if (sw < 0) [sx, sw] = [sx + sw, -sw];
      if (sh < 0) [sy, sh] = [sy + sh, -sh];
      // Only what of it there is.
      const [left, top, right, foot] = [Math.max(sx, 0), Math.max(sy, 0), Math.min(sx + sw, w), Math.min(sy + sh, h)];
      if (!(right > left && foot > top)) return;
      [dx, dy, dw, dh] = [dx + (left - sx) * dw / sw, dy + (top - sy) * dh / sh, dw * (right - left) / sw, dh * (foot - top) / sh];
      [sx, sy, sw, sh] = [left, top, right - left, foot - top];
      const s = this[state], [kx, ky] = [real[0] / w, real[1] / h], [px, py] = [dw / (sw * kx), dh / (sh * ky)];
      N.lay(s.canvas, el, [sx * kx, sy * ky, sw * kx, sh * ky], times(s.by, [px, 0, 0, py, dx - sx * kx * px, dy - sy * ky * py]), s.own.smooth, s.own.mode, manner(this));
    }

    fillText(text, x, y, most) { write(this, text, x, y, most, 'fill'); }
    strokeText(text, x, y, most) { write(this, text, x, y, most, 'stroke'); }
    measureText(text) {
      const s = this[state].own, [width, px] = N.wide(flat(text), s.font, parseFloat(s.spacing) || 0), m = Object.create(TextMetrics.prototype);
      const from = { start: 0, left: 0, end: width, right: width, center: width / 2 }[s.align] ?? 0, up = baseline(s.base, px);
      return Object.assign(m, { width, actualBoundingBoxLeft: from, actualBoundingBoxRight: width - from, fontBoundingBoxAscent: px * 0.97 - up, fontBoundingBoxDescent: px * 0.24 + up, actualBoundingBoxAscent: px * 0.73 - up, actualBoundingBoxDescent: px * 0.2 + up, emHeightAscent: px * 0.8 - up, emHeightDescent: px * 0.2 + up, hangingBaseline: px * 0.8 - up, alphabeticBaseline: -up || 0, ideographicBaseline: -px * 0.24 - up });
    }

    createImageData(a, b) { return typeof a === 'object' ? new ImageData(a.width, a.height) : new ImageData(Math.abs(a | 0), Math.abs(b | 0)); }
    getImageData(x, y, w, h) {
      [x, y, w, h] = [x | 0, y | 0, w | 0, h | 0];
      if (!w || !h) throw new DOMException('There is nothing of that size.', 'IndexSizeError');
      if (w < 0) [x, w] = [x + w, -w];
      if (h < 0) [y, h] = [y + h, -h];
      return new ImageData(new Uint8ClampedArray(N.readPixels(this[state].canvas, x, y, w, h).buffer), w, h);
    }
    putImageData(d, x, y, px = 0, py = 0, pw = d.width, ph = d.height) { N.putPixels(this[state].canvas, new Uint8Array(d.data.buffer, d.data.byteOffset, d.data.length), d.width, x | 0, y | 0, [px, py, pw, ph]); }
    setLineDash(all) { all = [...all].map(Number); if (all.every(v => v >= 0 && Number.isFinite(v))) this[state].own.dash = all.length % 2 ? [...all, ...all] : all; }
    getLineDash() { return this[state].own.dash.slice(); }
    drawFocusIfNeeded() { } scrollPathIntoView() { }
  }
  hide(CanvasRenderingContext2D.prototype, steps);
  const oneOf = (...all) => v => all.includes(v) ? v : undefined;
  const over0 = v => +v > 0 && Number.isFinite(+v) ? +v : undefined, some = v => Number.isFinite(+v) ? +v : undefined;
  const ways = {
    globalAlpha: ['alpha', v => +v >= 0 && +v <= 1 ? +v : undefined], lineWidth: ['wide', over0], miterLimit: ['miter', over0], lineDashOffset: ['off', some],
    lineCap: ['cap', oneOf('butt', 'round', 'square')], lineJoin: ['join', oneOf('miter', 'round', 'bevel')],
    globalCompositeOperation: ['mode', oneOf(...'source-over source-in source-out source-atop destination-over destination-in destination-out destination-atop lighter copy xor multiply screen overlay darken lighten color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity'.split(' '))],
    shadowOffsetX: ['shadeX', some], shadowOffsetY: ['shadeY', some], shadowBlur: ['blur', v => +v >= 0 && Number.isFinite(+v) ? +v : undefined],
    shadowColor: ['shade', v => { const i = inkOf(v); return i ? hexOf(i) : undefined; }],
    font: ['font', v => N.wide('', String(v), 0)[1] !== 10 || /\b10px/.test(v) ? String(v) : undefined],
    textAlign: ['align', oneOf('start', 'end', 'left', 'right', 'center')], textBaseline: ['base', oneOf('top', 'hanging', 'middle', 'alphabetic', 'ideographic', 'bottom')],
    direction: ['way', oneOf('ltr', 'rtl', 'inherit')], letterSpacing: ['spacing', v => String(v)], wordSpacing: ['wordSpacing', v => String(v)], imageSmoothingEnabled: ['smooth', v => !!v], imageSmoothingQuality: ['quality', oneOf('low', 'medium', 'high')],
    filter: ['filter', v => String(v)], fontKerning: ['kerning', v => String(v)], textRendering: ['rendering', v => String(v)],
  };
  for (const name in ways) {
    const [own, read] = ways[name];
    Object.defineProperty(CanvasRenderingContext2D.prototype, name, { get() { return this[state].own[own]; }, set(v) { v = read(v); if (v !== undefined) this[state].own[own] = v; }, enumerable: true, configurable: true });
  }
  for (const own of ['fill', 'stroke']) {
    Object.defineProperty(CanvasRenderingContext2D.prototype, own + 'Style', {
      get() { return this[state].own[own]; },
      set(v) {
        if (v instanceof CanvasGradient || v instanceof CanvasPattern) { this[state].own[own] = v; return; }
        const i = inkOf(v);
        if (i) this[state].own[own] = hexOf(i);
      }, enumerable: true, configurable: true,
    });
  }
  const gradient = (head, none) => { const g = Object.create(CanvasGradient.prototype); hide(g, { [state]: { head, none, stops: [] } }); return g; };
  const pathOf = (c, a, b) => a instanceof Path2D ? [turnedPath(a[state].path, c[state].by), b] : [c[state].path, a];
  const squared = (c, x, y, w, h) => { const t = track(); t.by = c[state].by; [x, y, w, h] = [+x, +y, +w, +h]; t.move(x, y); t.line(x + w, y); t.line(x + w, y + h); t.line(x, y + h); t.path.push(3); return t.path; };
  const manner = c => { const s = c[state].own; return [s.alpha, s.shadeX, s.shadeY, s.blur, ...inkOf(s.shade), s.cut]; };
  // What to fill with, and the picture that is of.
  const brushOf = (c, what) => {
    const s = c[state], own = s.own[what];
    if (typeof own === 'string') return [[0, ...inkOf(own)], null];
    const g = own[state];
    if (g.own) return [[3, +g.over[0], +g.over[1], ...times(s.by, g.by)], g.own];
    return g.none || !g.stops.length ? null : [[...g.head, ...s.by, ...g.stops], null];
  };
  const draw = (c, kind, path, what) => {
    const s = c[state], o = s.own, brush = brushOf(c, what);
    if (!brush || !path.length) return;
    const k = Math.sqrt(Math.abs(s.by[0] * s.by[3] - s.by[1] * s.by[2]));
    const pen = kind === 2 ? [o.wide * k, { butt: 0, round: 1, square: 2 }[o.cap], { miter: 0, round: 1, bevel: 2 }[o.join], o.miter, o.off * k, ...o.dash.map(d => d * k)] : [];
    N.draw(s.canvas, kind, path, brush[0], brush[1], o.mode, manner(c), pen);
  };
  const flat = text => String(text).replace(/[\t\n\f\r]/g, ' ');
  // How far under the line the words stand on the one they are placed by is.
  const baseline = (base, px) => ({ top: px * 0.8, hanging: px * 0.8, middle: px * 0.3, bottom: -px * 0.22, ideographic: -px * 0.22 })[base] ?? 0;
  const write = (c, text, x, y, most, what) => {
    if (!fine(x, y)) return;
    const s = c[state], o = s.own, brush = brushOf(c, what);
    text = flat(text);
    if (!brush || !text) return;
    const spacing = parseFloat(o.spacing) || 0, [wide, px] = N.wide(text, o.font, spacing);
    const k = most !== undefined && most < wide ? Math.max(most, 0) / wide : 1;
    const from = { left: 0, start: o.way === 'rtl' ? 1 : 0, end: o.way === 'rtl' ? 0 : 1, right: 1, center: 0.5 }[o.align];
    N.write(s.canvas, text, o.font, spacing, times(s.by, [k, 0, 0, 1, +x - from * wide * k, +y + baseline(o.base, px)]), ...brush, o.mode, manner(c));
  };

  // A canvas of a script's own, that stands on no page.
  class OffscreenCanvas extends EventTarget {
    constructor(w, h) { super(); const canvas = document.createElement('canvas'); [canvas.width, canvas.height] = [w, h]; hide(this, { [state]: { ...this[state], canvas } }); hold(canvas, 'stands', () => this); }
    get width() { return this[state].canvas.width; } set width(v) { this[state].canvas.width = v; }
    get height() { return this[state].canvas.height; } set height(v) { this[state].canvas.height = v; }
    getContext(kind, how) { return this[state].canvas.getContext(kind, how); }
    convertToBlob() { return new Promise(yes => this[state].canvas.toBlob(yes)); }
    transferToImageBitmap() { const { canvas } = this[state], b = bitmap(canvas.width, canvas.height); b[state].canvas.getContext('2d').drawImage(canvas, 0, 0); N.board(canvas, canvas.width, canvas.height); return b; }
  }
  class ImageBitmap {
    get width() { return this[state].canvas?.width ?? 0; }
    get height() { return this[state].canvas?.height ?? 0; }
    close() { this[state].canvas = null; }
  }
  const bitmap = (w, h) => { const canvas = document.createElement('canvas'), b = Object.create(ImageBitmap.prototype); [canvas.width, canvas.height] = [w, h]; hide(b, { [state]: { canvas } }); canvas.getContext('2d'); return b; };
  const createImageBitmap = async (of, ...n) => {
    let from = of;
    if (of instanceof Blob) {
      from = new Image();
      from.src = URL.createObjectURL(of);
      try { await from.decode(); } catch { throw new DOMException('The picture could not be read.', 'InvalidStateError'); }
    } else if (of instanceof ImageData) {
      from = bitmap(of.width, of.height);
      from[state].canvas.getContext('2d').putImageData(of, 0, 0);
    }
    const [w, h] = sizeOf(sourceOf(from)) ?? [0, 0];
    if (!w) throw new DOMException('There is no picture.', 'InvalidStateError');
    const how = n.find(v => typeof v === 'object') ?? {}, [sx = 0, sy = 0, sw = w, sh = h] = n.filter(v => typeof v === 'number');
    const [dw, dh] = [how.resizeWidth ?? (how.resizeHeight ? sw * how.resizeHeight / sh : sw), how.resizeHeight ?? (how.resizeWidth ? sh * how.resizeWidth / sw : sh)].map(Math.round);
    const out = bitmap(Math.abs(dw), Math.abs(dh)), c = out[state].canvas.getContext('2d');
    if (how.imageOrientation === 'flipY') { c.translate(0, dh); c.scale(1, -1); }
    c.drawImage(from, sx, sy, sw, sh, 0, 0, dw, dh);
    return out;
  };
  H.canvas = (el, kind) => {
    if (kind !== '2d') return null;
    return hold(el, 'context', () => { N.board(el, el.width, el.height); return new CanvasRenderingContext2D(el); });
  };
  // A new size is a new canvas.
  H.resized2 = el => { const c = mine(el).context; if (c) c.reset(); };
  H.toBlob = (el, f, type) => { const all = N.pixelSize(el) ? N.png(el) : null; setTimeout(() => f(all && new Blob([all], { type: 'image/png' }))); };
  H.toData = el => {
    if (!N.pixelSize(el)) N.board(el, el.width, el.height);
    const all = N.png(el);
    let s = '';
    for (let i = 0; i < all.length; i += 8190) s += btoa(String.fromCharCode(...all.subarray(i, i + 8190)));
    return 'data:image/png;base64,' + s;
  };
  give({ CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D: CanvasRenderingContext2D, CanvasGradient, CanvasPattern, TextMetrics, Path2D, OffscreenCanvas, ImageBitmap, ImageData, createImageBitmap });

