// SPDX-License-Identifier: Apache-2.0
// Letters by their properties, sets of sets, and functions in blocks.
const t = (n, f) => { try { console.log(n, f()); } catch (e) { console.log(n, e.name); } };
t(1, () => 'a\u200bæ‐»…'.replace(/[\p{Cf}\p{Pd}\p{Pf}\p{Po}]/gu, ''));
t(2, () => [...'aÅ1٣ⅷ!'].map(c => /\p{L}/u.test(c) ? 'L' : /\p{Nd}/u.test(c) ? 'd' : /\p{Nl}/u.test(c) ? 'l' : '-').join(''));
t(3, () => [/^\p{Script=Greek}+$/u.test('αβγ'), /\p{sc=Grek}/u.test('a'), /\p{scx=Deva}/u.test('\u0964'), /\p{Script=Deva}/u.test('\u0964')].join());
t(4, () => new RegExp('\\p{Tull}', 'u'));
t(5, () => new RegExp('\\p{g:Lu}', 'u'));
t(6, () => 'abc123'.replace(/[\p{L}--[a-b]]/gv, 'x') + 'ab1'.replace(/[\w&&\d]/v, '#'));
t(7, () => 'ch a c bc'.match(/[\q{ch|b}c]/gv).join());
t(8, () => 'a👨‍👩‍👧b🇳🇴c👍🏽d1️⃣'.match(/\p{RGI_Emoji}/gv).length);
t(9, () => [/^\p{Emoji_Presentation}$/u.test('😀'), /\p{Lu}/iu.test('a'), /[^\p{L}]/u.test('é'), /\P{L}/u.test('1')].join());
t(10, () => new RegExp('[(]', 'v'));
t(11, () => /[[a-z]--[aeiou]]+/v.exec('xyzzyabc')[0]);
t(12, () => /[^\d\s]+/v.exec('12 ab')[0]);
const names = 'ASCII ASCII_Hex_Digit Alphabetic Any Assigned Bidi_Control Bidi_Mirrored Case_Ignorable Cased Changes_When_Casefolded Changes_When_Casemapped Changes_When_Lowercased Changes_When_NFKC_Casefolded Changes_When_Titlecased Changes_When_Uppercased Dash Default_Ignorable_Code_Point Deprecated Diacritic Emoji Emoji_Component Emoji_Modifier Emoji_Modifier_Base Emoji_Presentation Extended_Pictographic Extender Grapheme_Base Grapheme_Extend Hex_Digit IDS_Binary_Operator IDS_Trinary_Operator ID_Continue ID_Start Ideographic Join_Control Logical_Order_Exception Lowercase Math Noncharacter_Code_Point Pattern_Syntax Pattern_White_Space Quotation_Mark Radical Regional_Indicator Sentence_Terminal Soft_Dotted Terminal_Punctuation Unified_Ideograph Uppercase Variation_Selector White_Space XID_Continue XID_Start L Lu Ll Lt LC Lm Lo M Mn Mc Me N Nd Nl No P Pc Pd Ps Pe Pi Pf Po S Sm Sc Sk So Z Zs Zl Zp C Cc Cf Cs Co Cn punct digit';
let all = '';
for (let c = 0; c < 0x3000; c += 7) all += String.fromCodePoint(c);
for (const n of names.split(' ')) t(n, () => (all.match(new RegExp(`\\p{${n}}`, 'gu')) || []).length);
(() => {
  'use strict';
  const out = [];
  { function a() { return b() + 1; } function b() { return 1; } const f = () => a(); out.push(f()); }
  switch (1) { case 1: function c() { return () => c; } out.push(c()() === c); }
  if (out.length) { const s = []; function add(x) { s.push(x); return s.length; } [1, 2].forEach(v => add(v)); out.push(add(3)); }
  console.log(out.join());
})();
