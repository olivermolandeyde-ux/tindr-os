// SPDX-License-Identifier: Apache-2.0
// Makes `words.txt`: how languages write numbers, dates and lists, as the Unicode locale data
// (CLDR) says, asked through the standard `Intl` of a browser. Run: node gen.cjs OUT
const { chromium } = require('playwright'); const fs = require('fs');
const LOCALES = ('en en-GB en-AU en-CA en-IN en-IE en-NZ en-ZA es es-419 es-MX es-US es-AR pt pt-PT fr fr-CA fr-CH de de-AT de-CH ' +
  'it it-CH nl nl-BE no nn sv da fi is fo se et lv lt pl cs sk sl hr sr sr-Latn bs mk bg ro hu el ru uk be tr az ka hy kk uz ky mn ' +
  'he ar ar-EG ar-SA fa ur ps hi bn pa gu ta te kn ml mr ne si th lo my km vi id ms fil zh zh-TW zh-HK ja ko sw am so zu af sq ca eu gl cy ga lb').split(' ');
function gen(loc, ZONES) {
  const nuOwn = new Intl.NumberFormat(loc).resolvedOptions().numberingSystem;
  const th = new Intl.DateTimeFormat(loc).resolvedOptions().calendar === 'buddhist';
  const L = loc + '-u-nu-latn', fa = loc === 'fa', C = loc + (th || fa ? '-u-nu-latn' : '-u-ca-gregory-nu-latn');
  const N = (v, o, l = L) => new Intl.NumberFormat(l, o).formatToParts(v);
  const isNum = t => ['integer', 'group', 'decimal', 'fraction', 'infinity', 'nan', 'exponentSeparator', 'exponentInteger', 'exponentMinusSign'].includes(t);
  const P5 = (v, o) => pat(N(v, o, loc)); const pat = (parts, keep = {}) => { let o = '', last = false; for (const p of parts) { if (isNum(p.type)) { if (!last) o += '{n}'; last = true; continue; } last = false;
    o += p.type === 'currency' ? '{c}' : p.type === 'minusSign' ? '{-}' : p.type === 'plusSign' ? '{+}' : p.type === 'percentSign' ? '{%}' : p.value; } return o; };
  const out = {}, D = out.n = {};
  if (nuOwn !== 'latn') { D.nu = nuOwn; D.dig = new Intl.NumberFormat(loc, { useGrouping: false }).format(9876543210).split('').reverse().join(''); D.dig = [...new Intl.NumberFormat(loc, { useGrouping: false }).format(1234567890)]; D.dig = D.dig[9] + D.dig.slice(0, 9).join(''); }
  const get = (parts, t) => (parts.find(p => p.type === t) || {}).value;
  const big = N(-12345678.9, {}, loc), ints = big.filter(p => p.type === 'integer').map(p => p.value.length);
  const bigL = N(-12345678.9, {});
  D.s = [get(big, 'decimal'), get(big, 'group') || '', get(big, 'minusSign'), get(N(5, { signDisplay: 'always' }, loc), 'plusSign'), get(N(.5, { style: 'percent' }, loc), 'percentSign'), get(N(NaN, {}), 'nan'), get(N(Infinity, {}), 'infinity')];
  if (nuOwn !== 'latn') D.sl = [get(bigL, 'decimal'), get(bigL, 'group') || '', get(bigL, 'minusSign'), get(N(5, { signDisplay: 'always' }), 'plusSign'), get(N(.5, { style: 'percent' }), 'percentSign'), D.s[5], D.s[6]];
  D.g = [ints.at(-1), ints.at(-2) < ints.at(-1) && ints.length > 2 ? ints.at(-2) : ints.at(-1), N(1234).some(p => p.type === 'group') ? 1 : 2];
  D.p = [P5(.5, { style: 'percent' }), P5(-.5, { style: 'percent' })]; const sg = P5(-5, {}); if (sg !== '{-}{n}') D.m = sg;
  const cur = (v, o) => P5(v, { style: 'currency', currency: 'USD', ...o });
  const money = N(-12345678.9, { style: 'currency', currency: 'EUR' }, loc), md = get(money, 'decimal'), mg = get(money, 'group') || ''; if (md !== D.s[0] || mg !== D.s[1]) D.sc = [md, mg];
  D.c = [cur(5, { currencyDisplay: 'narrowSymbol' }), cur(-5, { currencyDisplay: 'narrowSymbol' }), cur(5, { currencyDisplay: 'code' }), cur(-5, { currencyDisplay: 'code' }),
    cur(-5, { currencyDisplay: 'narrowSymbol', currencySign: 'accounting' }), cur(-5, { currencyDisplay: 'code', currencySign: 'accounting' }), pat(N(5, { style: 'currency', currency: 'USD', currencyDisplay: 'name' })),
    cur(5, { currencyDisplay: 'narrowSymbol', currencySign: 'accounting' }), cur(5, { currencyDisplay: 'code', currencySign: 'accounting' })];
  const ex = get(N(5, { notation: 'scientific' }, loc), 'exponentSeparator'); if (ex !== 'E') D.x = ex;
  const range = o => { const p = new Intl.NumberFormat(L, o).formatRangeToParts(1, 9); return p.filter(x => x.source === 'shared' && x.type === 'literal').map(x => x.value)[0]; };
  D.r = range({});
  // Plurals: one letter for each of 0 to 199, and more where hundreds do not come round alike.
  const letter = { zero: 'z', one: 'o', two: 't', few: 'f', many: 'm', other: 'x' };
  const P = out.pl = {};
  for (const [k, type] of [['c', 'cardinal'], ['o', 'ordinal']]) {
    const r = new Intl.PluralRules(loc, { type }), at = n => letter[r.select(n)];
    let s = ''; for (let n = 0; n < 200; n++) s += at(n);
    const odd = {}; for (let n = 200; n < 1100; n++) if (at(n) !== s[n % 100 + 100]) odd[n] = at(n);
    for (const n of [1e6, 2e6, 1e7]) if (at(n) !== s[100]) odd.M = at(n);
    while (s.length > 1 && /^(.)\1*$/.test(s)) s = s[0];
    P[k] = Object.keys(odd).length ? [s, odd] : s;
    P[k + 's'] = r.resolvedOptions().pluralCategories;
  }
  const fr = new Intl.PluralRules(loc, { minimumFractionDigits: 1 }); let s = ''; for (let i = 0; i < 30; i++) for (let f = 0; f < 10; f++) s += letter[fr.select(i + f / 10)];
  P.d = /^(.)\1*$/.test(s) ? s[0] : s;
  // One number of each kind that plurals are of.
  const card = new Intl.PluralRules(loc), reps = {}; for (let n = 0; n < 1000; n++) { const c = letter[card.select(n)]; if (!(c in reps) && n) reps[c] = n; } if (!reps.x) reps.x = 1.5;
  const kinds = f => { const o = {}; for (const c in reps) o[c] = f(reps[c]); const v = Object.values(o); return v.every(x => x === v[0]) ? v[0] : o; };
  D.cn = kinds(n => pat(N(n, { style: 'currency', currency: 'USD', currencyDisplay: 'name', minimumFractionDigits: 0, maximumFractionDigits: n % 1 ? 1 : 0 })));
  D.k = {}; for (const cd of ['short', 'long']) { D.k[cd] = []; for (let e = 3; e < 15; e++) {
    const p1 = N(10 ** e, { notation: 'compact', compactDisplay: cd }); const shown = p1.filter(p => p.type === 'integer').map(p => p.value).join('');
    const cut = e - ((shown.length || 1) - 1); const one = pat(p1);
    const way = {}; for (const c in reps) if (reps[c] < 10 || 1) { const v = reps[c] * 10 ** cut; const q = N(v, { notation: 'compact', compactDisplay: cd }); const sh = q.filter(p => p.type === 'integer').map(p => p.value).join(''); if (sh === String(Math.trunc(reps[c]))) way[c] = pat(q); }
    if (!one.includes('{n}')) { way._1 = one; way.o = pat(N(1.5 * 10 ** cut, { notation: 'compact', compactDisplay: cd })); }
    const all = Object.values(way); D.k[cd].push([cut, all.length && !all.every(x => x === all[0]) ? way : one]); } }
  // Units.
  const U = out.u = {}; const units = Intl.supportedValuesOf('unit').concat(['kilometer-per-hour', 'mile-per-hour', 'meter-per-second', 'mile-per-gallon', 'liter-per-kilometer', 'megabyte-per-second', 'kilobyte-per-second', 'gigabyte-per-second', 'megabit-per-second', 'gigabit-per-second', 'kilogram-per-meter']);
  ['short', 'long', 'narrow'].forEach((d, n) => { const t = U['sln'[n]] = {}; for (const u of units) { const v = kinds(k => pat(N(k, { style: 'unit', unit: u, unitDisplay: d }))); t[u] = v; } });
  for (const k of ['l', 'n']) for (const u in U[k]) if (JSON.stringify(U[k][u]) === JSON.stringify(U.s[u])) delete U[k][u];
  // Dates.
  const T = out.d = {}; const utc = { timeZone: 'UTC' };
  const fm = (o, t) => new Intl.DateTimeFormat(C, { ...utc, ...o }).formatToParts(t);
  const day = (m, d = 7, y = 2019) => fa ? Date.UTC(y, 2, 20 + d + (m < 6 ? 31 * m : 30 * m + 6), 9, 5, 3) : Date.UTC(y, m, d, 9, 5, 3);
  const months = o => [...Array(12).keys()].map(m => get(fm(o, day(m)), 'month'));
  const names = { A: months({ month: 'long', day: 'numeric' }), a: months({ month: 'short', day: 'numeric' }), B: months({ month: 'long' }), b: months({ month: 'short' }), c: months({ month: 'narrow' }) };
  const weeks = o => [...Array(7).keys()].map(d => get(fm(o, Date.UTC(2019, 8, 1 + d)), 'weekday'));
  Object.assign(names, { E: weeks({ weekday: 'long' }), e: weeks({ weekday: 'short' }), f: weeks({ weekday: 'narrow' }) });
  const Ef = weeks({ weekday: 'long', month: 'long', day: 'numeric' }), ef = weeks({ weekday: 'short', month: 'short', day: 'numeric' });
  if (JSON.stringify(Ef) !== JSON.stringify(names.E)) names.F = Ef; if (JSON.stringify(ef) !== JSON.stringify(names.e)) names.g = ef;
  const putNames = () => { T.w = {}; for (const k in names) { const same = { b: 'a', B: 'A', a: 'A' }[k]; T.w[k] = same && JSON.stringify(names[same]) === JSON.stringify(names[k]) ? 0 : names[k]; } };
  const hours = [...Array(24).keys()].map(h => get(fm({ timeStyle: 'short' }, Date.UTC(2019, 0, 1, h)), 'dayPeriod')); if (hours[0] && new Set(hours).size > 2) T.af = hours;
  T.ap = [0, 12].map(h => get(fm({ hour: 'numeric', hour12: true }, Date.UTC(2019, 0, 1, h + 3)), 'dayPeriod') || (h ? 'PM' : 'AM'));
  // A day whose names tell apart as many of the ways of writing them as can be, at 09:05:03.
  let best = -1, pm = 2, pd = 7; for (let m = 0; m < 8; m++) for (let d = 1; d < 10; d++) { if (d === m + 1) continue; const w = new Date(day(m, d)).getUTCDay();
    const n = new Set('AaBbc'.split('').map(k => names[k][m])).size * 10 + new Set([...'EFegf'].map(k => names[k] && names[k][w])).size; if (n > best) { best = n; pm = m; pd = d; } }
  // Which lists the names come from that are written now; a word that is in none of them is a fault here.
  let here = { month: null, weekday: null }; const lost = v => { (out.bad ??= []).push(v); return v; };
  const nameOf = (type, v, n) => { const all = type === 'month' ? 'AaBbcGIJKL' : 'EFegfOPQR', fits = k => names[k] && (n === undefined ? names[k].includes(v) : names[k][n] === v); return here[type] && fits(here[type]) ? here[type] : [...all].find(fits); };
  const probe = day(pm, pd), wd = new Date(probe).getUTCDay(), pds = String(pd), pms = String(pm + 1); const token = p => { const v = p.value;
    switch (p.type) { case 'day': return v === pds ? '{d}' : v === '0' + pds ? '{D}' : v;
      case 'month': if (v === pms) return '{m}'; if (v === '0' + pms) return '{M}'; { const k = nameOf('month', v, pm); return k ? `{${k}}` : /\p{L}/u.test(v) ? lost(v) : v; }
      case 'weekday': { const k = nameOf('weekday', v, wd); return k ? `{${k}}` : lost(v); }
      case 'year': case 'relatedYear': return /^\d\d$/.test(v) ? '{Y}' : '{y}'; case 'hour': return v === '9' ? '{h}' : v === '09' ? '{H}' : v;
      case 'minute': return v === '5' ? '{j}' : '{i}'; case 'second': return v === '3' ? '{t}' : '{s}'; case 'dayPeriod': return '{p}'; case 'timeZoneName': return '{z}'; case 'era': return '{r}'; case 'fractionalSecond': return '{S}'; default: return v; } };
  // Which of the lists of names a way of writing takes them from: told by all twelve months.
  const lists = new Map(); const listOf = o => { const key = JSON.stringify(o); let k = lists.get(key); if (k) return k; const v = [...Array(12).keys()].map(m => get(fm(o, day(m, pd)), 'month')); const same = k => names[k] && names[k].every((n, i) => n === v[i]);
    k = [...'aAbBcGIJKL'].find(same); if (!k) { k = [...'GIJKL'].find(k => !names[k]); names[k] = v; } lists.set(key, k); return k; };
  const weekLists = new Map(); const weekOf = o => { const key = JSON.stringify(o); let k = weekLists.get(key); if (k) return k; const v = [...Array(7).keys()].map(n => get(fm(o, day(pm, pd) + ((n - wd + 7) % 7) * 864e5), 'weekday')); const same = k => names[k] && names[k].every((n, i) => n === v[i]);
    k = [...'EeFgfOPQR'].find(same); if (!k) { k = [...'OPQR'].find(k => !names[k]) ?? lost(v); names[k] = v; } weekLists.set(key, k); return k; };
  const said = (o, p) => { const m = get(p, 'month'); here = { month: m && !/^\d/.test(m) ? listOf(o) : null, weekday: get(p, 'weekday') ? weekOf(o) : null }; };
  const dp = (o, t = probe) => { const p = fm(o, t); said(o, p); return p.map(token).join(''); };
  const K = T.k = {}, W = { '-': null, s: 'short', l: 'long' }, Y = { '-': null, n: 'numeric', 2: '2-digit' }, M = { '-': null, n: 'numeric', 2: '2-digit', s: 'short', l: 'long' };
  const opt = (w, y, m, d) => { const o = {}; if (W[w]) o.weekday = W[w]; if (Y[y]) o.year = Y[y]; if (M[m]) o.month = M[m]; if (Y[d]) o.day = Y[d]; return o; };
  for (const w in W) for (const y in Y) for (const m in M) for (const d in Y) { const o = opt(w, y, m, d); if (!Object.keys(o).length) continue; K[w + y + m + d] = dp(o); }
  T.t = {}; for (const c of [0, 1]) for (const h of ['n', '2']) for (const x of ['', 'm', 'ms']) { const o = { hour: Y[h], hour12: !!c }; if (x) o.minute = 'numeric'; if (x === 'ms') o.second = 'numeric'; T.t[c + h + x] = dp(o); }
  T.t.ms = dp({ minute: 'numeric', second: 'numeric' }); T.t.m = dp({ minute: 'numeric' }); T.t.s = dp({ second: 'numeric' });
  T.hz = dp({ hour: 'numeric', timeZoneName: 'short' }); T.gw = dp({ weekday: 'long', hour: 'numeric', minute: 'numeric' }).replace(dp({ hour: 'numeric', minute: 'numeric' }), '{T}'); T.gh = dp({ weekday: 'long', hour: 'numeric' }).replace(dp({ hour: 'numeric' }), '{T}');
  for (const c of [0, 1]) for (const x of ['M', 'Ms']) { const v = dp({ hour: 'numeric', minute: '2-digit', ...(x === 'Ms' ? { second: '2-digit' } : {}), hour12: !!c }); if (v !== T.t[c + 'n' + x.toLowerCase()]) T.t[c + 'n' + x] = v; }
  T.tz = dp({ hour: 'numeric', minute: 'numeric', second: 'numeric', timeZoneName: 'short' }).replace(dp({ hour: 'numeric', minute: 'numeric', second: 'numeric' }), '{T}');
  T.dz = dp({ year: 'numeric', month: 'numeric', day: 'numeric', timeZoneName: 'short' }).replace(dp({ year: 'numeric', month: 'numeric', day: 'numeric' }), '{T}');
  T.er = dp({ year: 'numeric', era: 'short' }); T.en = [-1e14, 0].map(t => get(fm({ year: 'numeric', era: 'short' }, t), 'era') || '');
  T.fs = dp({ second: 'numeric', fractionalSecondDigits: 3 });
  T.hc = new Intl.DateTimeFormat(C, { hour: 'numeric' }).resolvedOptions().hourCycle; T.h12 = new Intl.DateTimeFormat(C, { hour: 'numeric', hour12: true }).resolvedOptions().hourCycle; T.h24 = new Intl.DateTimeFormat(C, { hour: 'numeric', hour12: false }).resolvedOptions().hourCycle;
  const ST = ['full', 'long', 'medium', 'short']; T.ds = ST.map(s => dp({ dateStyle: s })); T.ts = ST.map(s => dp({ timeStyle: s }));
  T.gs = ST.map((s, n) => dp({ dateStyle: s, timeStyle: 'short' }).replace(T.ds[n], '{D}').replace(T.ts[3], '{T}'));
  const hm = dp({ hour: 'numeric', minute: 'numeric' }); T.gk = ['lnln', '-nln', '-nsn', '-nnn'].map(k => dp({ ...opt(...k), hour: 'numeric', minute: 'numeric' }).replace(K[k], '{D}').replace(hm, '{T}'));
  T.r = {}; const rp = (o, a, b) => { said(o, fm(o, a)); return new Intl.DateTimeFormat(C, { ...utc, ...o }).formatRangeToParts(a, b); };
  const t2 = (parts, key) => { const a = Date.UTC(2019, 2, 7, 9, 5); let o = ''; for (const p of parts) { const named = p.type === 'month' || p.type === 'weekday', late = p.type !== 'literal' && (p.source === 'endRange' || p.type === 'month' && !/^\d/.test(p.value) && !nameOf('month', p.value, pm)); let t = late && named ? '' : token(p); if (late) {
      const other = { day: ['12', '12'], month: null, year: null }[p.type]; t = p.type === 'day' ? '{d}' : p.type === 'month' ? (/^\d+$/.test(p.value) ? (p.value.length > 1 ? '{M}' : '{m}') : `{${nameOf('month', p.value) ?? lost(p.value)}}`) : p.type === 'year' ? (p.value.length === 2 ? '{Y}' : '{y}') : p.type === 'weekday' ? `{${nameOf('weekday', p.value) ?? lost(p.value)}}` : p.type === 'hour' ? '{h}' : p.type === 'minute' ? '{i}' : p.type === 'dayPeriod' ? '{p}' : t;
      t = t.replace('{', '{>'); } o += t; } return o; };
  const ends = { d: day(pm, 12), M: day(pm + 2, 12), y: day(pm + 2, 12, 2021) };
  for (const key of ['-nnn', '--sn', '-nsn', '--ln', '--l-', '-nln', 's-sn', 'snsn', 'l-ln', 'lnln', '--s-', '-ns-', '-nl-', '-n--', '--nn', '---n']) for (const d in ends) { const full = key === '-nnn' || 1; const r = t2(rp(opt(...key), probe, ends[d])); T.r[key + d] = r; }
  for (const c of [0, 1]) { const o = { hour: 'numeric', minute: 'numeric', hour12: !!c }; T.r['t' + c] = t2(rp(o, probe, probe + 36e5)); T.r['t' + c + 'p'] = t2(rp(o, probe, probe + 6 * 36e5)); }
  T.rs = (rp({ dateStyle: 'short', timeStyle: 'short' }, probe, ends.y).find(p => p.source === 'shared' && p.type === 'literal') || { value: ' – ' }).value;
  putNames();
  // Near times, lists.
  const R = out.r = {}; ['long', 'short', 'narrow'].forEach((style, n) => { const f = new Intl.RelativeTimeFormat(L, { style }), g = new Intl.RelativeTimeFormat(L, { style, numeric: 'auto' });
    for (const u of ['second', 'minute', 'hour', 'day', 'week', 'month', 'quarter', 'year']) { const put = v => f.formatToParts(v, u).map(p => p.type === 'literal' ? p.value : '{n}').join('').replace(/\{n\}(\{n\})+/g, '{n}');
      const e = [kinds(k => put(-k)), kinds(k => put(k))]; const auto = {}; for (const v of [-2, -1, 0, 1, 2]) { const p = g.formatToParts(v, u); if (p.every(x => x.type === 'literal')) auto[v] = p[0].value; } e.push(auto); R['lsn'[n] + u] = e; } });
  for (const k in R) if (k[0] !== 'l' && JSON.stringify(R[k]) === JSON.stringify(R['l' + k.slice(1)])) delete R[k];
  const Q = out.l = {}; for (const type of ['conjunction', 'disjunction', 'unit']) for (const style of ['long', 'short', 'narrow']) { const f = new Intl.ListFormat(loc, { type, style }); const j = a => f.formatToParts(a).filter(p => p.type === 'literal').map(p => p.value);
    const four = j(['1', '2', '3', '4']), two = j(['1', '2']); Q[type[0] + style[0]] = [two[0], four[0], four[1], four[2]]; }
  // Zones by name.
  const Z = out.z = {}; const sum = Date.UTC(2023, 6, 1), win = Date.UTC(2023, 0, 1); const zn = (z, t, s) => get(new Intl.DateTimeFormat(C, { timeZone: z, timeZoneName: s }).formatToParts(t), 'timeZoneName');
  Z.g = [zn('UTC', win, 'short'), zn('Etc/GMT-1', win, 'short'), zn('Asia/Kolkata', win, 'shortOffset'), zn('Etc/GMT-1', win, 'longOffset'), zn('UTC', win, 'longOffset'), zn('UTC', win, 'long')];
  // As they are called when it is not summer there, and when it is.
  const ahead = (z, t) => { const m = /([-+])(\d+):?(\d*)/.exec(new Intl.DateTimeFormat('en', { timeZone: z, timeZoneName: 'longOffset' }).formatToParts(t).find(p => p.type === 'timeZoneName').value); return m ? (m[1] + 1) * (m[2] * 60 + +m[3]) : 0; };
  for (const z of ZONES) { const usual = ahead(z, win) <= ahead(z, sum) ? win : sum, other = usual === win ? sum : win; Z[z] = [zn(z, usual, 'long'), zn(z, other, 'long'), zn(z, usual, 'short'), zn(z, other, 'short')].map((v, n, a) => n % 2 && v === a[n - 1] ? 0 : v); }
  return out;
}
function genNames(loc) { // what countries, languages and currencies are called
  const o = {}; const cs = Intl.supportedValuesOf('currency'); const codes = []; for (let a = 65; a < 91; a++) for (let b = 65; b < 91; b++) codes.push(String.fromCharCode(a, b));
  const dn = type => { const f = new Intl.DisplayNames(loc, { type, fallback: 'none' }); return c => { try { return f.of(c); } catch { return undefined; } }; };
  const r = dn('region'), l = dn('language'), s = dn('script'); o.r = {}; o.l = {}; o.s = {}; o.c = {}; o.y = {}; o.w = {};
  for (const c of [...codes, '001', '150', '419']) { const v = r(c); if (v) o.r[c] = v; const w = c.length < 3 && l(c.toLowerCase()); if (w) o.l[c.toLowerCase()] = w; }
  for (const c of ['en-GB', 'en-US', 'en-AU', 'en-CA', 'es-419', 'es-ES', 'es-MX', 'fr-CA', 'fr-CH', 'de-AT', 'de-CH', 'pt-BR', 'pt-PT', 'zh-Hans', 'zh-Hant', 'nl-BE', 'fil', 'haw', 'yue', 'nds', 'gsw', 'chr', 'hsb', 'dsb', 'smn', 'sma', 'sms', 'smj', 'ckb', 'mul', 'und']) { const v = l(c); if (v) o.l[c] = v; }
  for (const c of 'Latn Cyrl Arab Hans Hant Hebr Grek Deva Jpan Kore Thai Beng Tamil Telu Geor Armn Hang Hira Kana Ethi Khmr Laoo Mymr Sinh Gujr Guru Knda Mlym Orya Tibt Mong Zyyy Zsye Zsym'.split(' ')) { if (c.length === 4) { const v = s(c); if (v) o.s[c] = v; } }
  o.p = (l('fr-BE') || '{0} ({1})').replace(l('fr'), '{0}').replace(r('BE'), '{1}');
  const letter = { zero: 'z', one: 'o', two: 't', few: 'f', many: 'm', other: 'x' }, card = new Intl.PluralRules(loc), reps = {}; for (const n of [1.5, ...Array(120).keys()]) { const k = letter[card.select(n)]; if (!(k in reps) && n) reps[k] = n; }
  for (const c of cs) { const p = (v, d) => new Intl.NumberFormat(loc, { style: 'currency', currency: c, currencyDisplay: d, maximumFractionDigits: 0 }).formatToParts(v).find(x => x.type === 'currency').value;
    const y = p(5, 'symbol'), w = p(5, 'narrowSymbol'), one = p(1, 'name'), all = p(5, 'name'); const nm = dn('currency')(c); if (y !== c) o.y[c] = y; if (w !== y) o.w[c] = w; const kinds = {}; for (const k in reps) kinds[k] = new Intl.NumberFormat(loc, { style: 'currency', currency: c, currencyDisplay: 'name', minimumFractionDigits: 0, maximumFractionDigits: reps[k] % 1 ? 1 : 0 }).formatToParts(reps[k]).find(x => x.type === 'currency').value;
    const most = Object.values(kinds); o.c[c] = most.every(v => v === (nm || all)) ? nm || all : most.every(v => v === most[0]) ? [nm || all, most[0]] : [nm || all, kinds]; }
  return o;
}
(async () => { const b = await chromium.launch(); const p = await b.newPage(); const all = {};
  // One zone for each way clocks are called; the best known first.
  const KNOWN = ['Europe/Oslo', 'Europe/London', 'Europe/Helsinki', 'America/New_York', 'America/Chicago', 'America/Denver', 'America/Phoenix', 'America/Los_Angeles', 'Asia/Kolkata', 'Asia/Shanghai', 'Australia/Sydney', 'Australia/Brisbane'];
  const ZONES = await p.evaluate(known => { const n = (z, t) => new Intl.DateTimeFormat('en', { timeZone: z, timeZoneName: 'long' }).formatToParts(t).find(x => x.type === 'timeZoneName').value; const seen = new Set(), out = []; for (const z of [...known, ...Intl.supportedValuesOf('timeZone')]) { const s = n(z, Date.UTC(2023, 0, 1)) + '|' + n(z, Date.UTC(2023, 6, 1)); if (/^GMT[-+].*\|GMT[-+]/.test(s) || seen.has(s)) continue; seen.add(s); out.push(z); } return out; }, KNOWN);
  const parent = l => l === 'en-GB' ? 'en' : /^en-(AU|IE|NZ|ZA|IN)$/.test(l) ? 'en-GB' : /^es-(MX|US|AR)$/.test(l) ? 'es-419' : l === 'zh-HK' ? 'zh-TW' : l.includes('-') ? l.split('-')[0] : '';
  const less = (v, up) => { const o = {}; for (const k in up) if (!(k in v)) o[k] = null; for (const k in v) { if (JSON.stringify(v[k]) === JSON.stringify(up[k])) continue; o[k] = v[k] && typeof v[k] === 'object' && !Array.isArray(v[k]) && up[k] && typeof up[k] === 'object' && !Array.isArray(up[k]) ? less(v[k], up[k]) : v[k]; } return o; };
  for (const l of LOCALES) { // What the browser has left out to be smaller, Node has.
    const here = await p.evaluate(l => Intl.NumberFormat.supportedLocalesOf(l).length, l); if (!here) console.log('node', l);
    all[l] = here ? await p.evaluate(`(${gen})(${JSON.stringify(l)}, ${JSON.stringify(ZONES)})`) : gen(l, ZONES); all[l + '/n'] = here ? await p.evaluate(`(${genNames})(${JSON.stringify(l)})`) : genNames(l); }
  const digits = await p.evaluate(() => Object.fromEntries(Intl.supportedValuesOf('currency').map(c => [c, new Intl.NumberFormat('en', { style: 'currency', currency: c }).resolvedOptions().maximumFractionDigits]).filter(x => x[1] !== 2)));
  const nus = await p.evaluate(() => Object.fromEntries(Intl.supportedValuesOf('numberingSystem').map(n => { const f = [...new Intl.NumberFormat('en-u-nu-' + n, { useGrouping: false }).format(1234567890)]; return [n, f.length === 10 ? f[9] + f.slice(0, 9).join('') : '']; }).filter(x => x[1] && x[0] !== 'latn')));
  const sup = await p.evaluate(() => Object.fromEntries(['calendar', 'collation', 'currency', 'numberingSystem', 'unit'].map(k => [k, Intl.supportedValuesOf(k).join(' ')])));
  const likely = await p.evaluate(ls => Object.fromEntries(ls.map(l => [l, new Intl.Locale(l).maximize().toString()])), [...new Set(LOCALES.concat('af am ar as az be bg bn bo br bs ca ceb ckb cs cy da de dz ee el en eo es et eu fa ff fi fil fo fr fy ga gd gl gsw gu ha haw he hi hr hu hy id ig is it ja jv ka kk kl km kn ko kok ku ky la lb ln lo lt lv mg mi mk ml mn mr ms mt my nb ne nl nn no nso ny om or pa pl ps pt qu rm ro ru rw sa sd se si sk sl sm sn so sq sr st su sv sw ta te tg th ti tk tn to tr tt ug uk ur uz ve vi wo xh yi yo yue zh zu'.split(' ')))]);
  const reps = Object.keys(all.en.z).filter(z => z !== 'g'); const zones = await p.evaluate(reps => { const n = (z, t, s, l = 'en') => new Intl.DateTimeFormat(l, { timeZone: z, timeZoneName: s }).formatToParts(t).find(x => x.type === 'timeZoneName').value; const sum = Date.UTC(2023, 6, 1), win = Date.UTC(2023, 0, 1);
    const sig = z => [n(z, win, 'long'), n(z, sum, 'long')].join('|'); const by = Object.fromEntries(reps.map(z => [sig(z), z])); const o = {}; for (const z of Intl.supportedValuesOf('timeZone')) o[z] = by[sig(z)] && by[sig(z)] !== z ? by[sig(z)] : by[sig(z)] ? 1 : 0; return o; }, reps);
  const bad = Object.entries(all).filter(x => x[1].bad).map(x => x[0] + ': ' + [...new Set(x[1].bad)].join(', ')); if (bad.length) throw new Error('names of no list\n' + bad.join('\n'));
  let text = '', index = ''; const put = (k, v) => { const s = JSON.stringify(v); index += k + ' ' + Buffer.byteLength(s) + '\n'; text += s; };
  put('*', { cd: digits, nus, sup, zones, likely, all: LOCALES, up: Object.fromEntries(LOCALES.map(l => [l, parent(l)]).filter(x => x[1])) });
  for (const k in all) { const [l, n] = k.split('/'); let v = all[k]; const up = parent(l); if (up) v = less(v, all[up + (n ? '/n' : '')]); put(k, v); }
  fs.writeFileSync(process.argv[2], index + '\n' + text); console.log(text.length, Buffer.byteLength(text)); await b.close(); })();
