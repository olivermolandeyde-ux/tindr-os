// SPDX-License-Identifier: Apache-2.0
// What comes a number of times in a pattern, written out or counted.
const t = (n, f) => { try { console.log(n, JSON.stringify(f())); } catch (e) { console.log(n, e.name); } };
const long = 'ab'.repeat(300);
t(1, () => /^(?:ab){200,400}$/.test(long));
t(2, () => /^(?:ab){301,400}$/.test(long));
t(3, () => /^(?:ab){200,299}$/.test(long));
t(4, () => /^((?:a|b)b?){100,}$/.exec(long).map(v => v.length));
t(5, () => /(?:ab){70,}?/.exec(long)[0].length);
t(6, () => /(?:ab){70,}?$/.exec(long)[0].length);
t(7, () => /^(?:(a)|(b)){600}$/.exec(long).slice(1));
t(8, () => /^(?:(?:ab){50}){6}$/.test(long));
t(9, () => /^(?:(?:ab){40,60}){6}$/.test(long));
t(10, () => /^(?:(?:ab){58,60}?){5}$/.exec(long)?.[0].length);
t(11, () => /^(?:a*){100,200}$/.test('aaa'));
t(12, () => /^(?:a*?){0,999}b/.exec('aaab')?.[0]);
t(13, () => /(?:(\w)(\d)?){60,}/.exec('a1b2'.repeat(40)).map(v => v?.length));
t(14, () => 'x'.repeat(50).replace(/(?:xx?){3,999}?/g, m => m.length));
t(15, () => /^!?\[((?:[^\[\]\\`]*(?:\[[^\]]*\])){0,999}?[^\[\]\\`]*?)\]/.exec('[a [b] c [d]](x)'));
t(16, () => /(?<=(?:ab){80})c/.exec(long + 'c').index);
t(17, () => /(?=(?:ab){80}(c))/.exec(long + 'c').index);
t(18, () => /^(?:\d{1,3}\.){3}\d{1,3}$/.test('192.168.1.10'));
t(19, () => /^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/i.test('min-side.eksempel.no'));
// Large whole numbers go to the nearest there is, and a tie to the even one.
for (const e of [53n, 64n, 100n, 127n, 900n]) for (const more of [0n, 1n, 2n ** (e - 53n), 2n ** (e - 53n) + 1n, 3n * 2n ** (e - 53n), 3n * 2n ** (e - 53n) - 1n, 3n * 2n ** (e - 53n) + 1n]) {
  const v = 2n ** e + more;
  console.log(String(e), Number(v), Number(-v), v > Number(v), v === BigInt(Number(v)));
}
