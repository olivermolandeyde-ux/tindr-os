// SPDX-License-Identifier: Apache-2.0
// Writes `props.bin`: which letters have each property of Unicode that a regular expression
// may ask for (ECMAScript, tables 69 to 71). Run on the host, in a folder where these are
// installed with npm: @unicode/unicode-17.0.0, unicode-property-aliases-ecmascript and
// unicode-property-value-aliases-ecmascript.
//
// Each one: how many bytes its names take, the names with `|` between them, how many runs
// there are, and then for each run the gap before it and how many more letters it has. All
// numbers are seven bits a byte, the lowest first, with the eighth set when more follow.
// The kinds of names: `g:` for general categories, `s:` for scripts, `x:` for scripts with
// what they share with others, and none for the properties that are true or false.
const fs = require('fs'), path = require('path');
const from = name => { const m = require(require.resolve(name, { paths: [process.cwd()] })); return m.default ?? m; };
const U = '@unicode/unicode-17.0.0/';
const aliases = from('unicode-property-aliases-ecmascript'), values = from('unicode-property-value-aliases-ecmascript');
const dir = path.dirname(require.resolve(U + 'package.json', { paths: [process.cwd()] }));
const out = [];
const number = n => { do { out.push(n % 128 | (n >= 128 ? 128 : 0)); n = Math.floor(n / 128); } while (n); };
const put = (names, points) => {
  const all = [...points].sort((a, b) => a - b), runs = [];
  for (const c of all) { const last = runs.at(-1); if (last && last[1] + 1 === c) last[1] = c; else if (!last || last[1] < c) runs.push([c, c]); }
  const text = Buffer.from(names.join('|'));
  number(text.length); out.push(...text); number(runs.length);
  let end = 0;
  for (const [a, b] of runs) { number(a - end); number(b - a); end = b + 1; }
};
const other = (map, name) => [name, ...[...map].filter(([k, v]) => v === name && k !== name).map(([k]) => k)];
for (const [kind, folder, key] of [['g:', 'General_Category', 'General_Category'], ['s:', 'Script', 'Script'], ['x:', 'Script_Extensions', 'Script_Extensions']]) {
  for (const name of fs.readdirSync(path.join(dir, folder), { withFileTypes: true }).filter(d => d.isDirectory()).map(d => d.name)) put(other(values.get(key) ?? values.get('Script'), name).map(n => kind + n), from(`${U}${folder}/${name}/code-points.mjs`));
}
const known = 'ASCII ASCII_Hex_Digit Alphabetic Any Assigned Bidi_Control Bidi_Mirrored Case_Ignorable Cased Changes_When_Casefolded Changes_When_Casemapped Changes_When_Lowercased Changes_When_NFKC_Casefolded Changes_When_Titlecased Changes_When_Uppercased Dash Default_Ignorable_Code_Point Deprecated Diacritic Emoji Emoji_Component Emoji_Modifier Emoji_Modifier_Base Emoji_Presentation Extended_Pictographic Extender Grapheme_Base Grapheme_Extend Hex_Digit IDS_Binary_Operator IDS_Trinary_Operator ID_Continue ID_Start Ideographic Join_Control Logical_Order_Exception Lowercase Math Noncharacter_Code_Point Pattern_Syntax Pattern_White_Space Quotation_Mark Radical Regional_Indicator Sentence_Terminal Soft_Dotted Terminal_Punctuation Unified_Ideograph Uppercase Variation_Selector White_Space XID_Continue XID_Start'.split(' ');
for (const name of known) put(other(aliases, name), from(`${U}Binary_Property/${name}/code-points.mjs`));
fs.writeFileSync(path.join(__dirname, 'props.bin'), Buffer.from(out));
console.log(out.length, 'bytes');
