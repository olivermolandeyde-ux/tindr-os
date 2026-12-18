# SPDX-License-Identifier: Apache-2.0
# M9 acceptance script: more than 50 commands exercising the Unix layer.
mkdir /d
echo alpha > /d/a.txt
echo beta >> /d/a.txt
echo gamma >> /d/a.txt
cat /d/a.txt > /copy.txt
cp /copy.txt /d/copy.txt
ls /d > /list.txt
grep beta /d/a.txt > /beta.txt
wc -l /d/a.txt > /wc.txt
head -n 2 /d/a.txt > /head.txt
tail -n 1 /d/a.txt > /tail.txt
sort /d/a.txt > /sorted.txt
uniq /sorted.txt > /uniq.txt
tr a A < /d/a.txt > /tr.txt
rev /d/a.txt > /rev.txt
seq 1 5 > /seq.txt
cut -c 1 /seq.txt > /cut.txt
tee /tee.txt < /d/a.txt > /teeout.txt
printf 'a one\na two\nd 1\nw\nq\n' | ed /edit.txt
cat /edit.txt > /edited.txt
grep -q two /edited.txt
mkdir /nested
mv /edited.txt /nested/edited.txt
cp /nested/edited.txt /nested/backup.txt
rm /nested/backup.txt
echo delta > /nested/edited.txt
cat /nested/edited.txt > /nested/final.txt
grep -q delta /nested/final.txt
echo "x y z" > /words.txt
wc -w /words.txt > /wordcount.txt
wc -c /nested/final.txt > /bytes.txt
seq 1 10 > /ten.txt
head -n 3 /ten.txt > /three.txt
tail -n 3 /ten.txt > /last3.txt
cp /three.txt /three.bak
mv /three.bak /three.copy
rm /three.copy
cat /three.txt /last3.txt > /combo.txt
wc -l /combo.txt > /combo.count
grep 1 /combo.txt > /ones.txt
head -n 1 /ones.txt > /one.txt
cat /one.txt > /one2.txt
rm /one.txt
ls /nested > /nested.list
grep final /nested.list > /found.txt
cat /found.txt > /found2.txt
cp /found2.txt /found3.txt
rm /found2.txt
mkdir /empty
rm /empty
echo done > /done.txt
cat /done.txt > /done2.txt
grep -q done /done.txt
ls / > /root.list
grep d/ /root.list > /has-dir.txt
grep -q beta /beta.txt
grep -q A /tr.txt
grep -q delta /nested/edited.txt
printf 'z\n' >> /done2.txt
tail -n 1 /done2.txt > /last.txt
cp /last.txt /last2.txt
cat /last2.txt > /last3.txt
rm /last.txt
wc -c /wc.txt > /wcwc.txt
seq 3 3 > /threes.txt
cat /threes.txt > /threes2.txt
rm /threes.txt
greeting=hello
who=zelqa
echo "$greeting $who" > /vars.txt
echo "${greeting}-suffix" >> /vars.txt
cat /vars.txt | tr h H | rev > /pipe.txt
seq 1 6 | grep 4 | tr 4 x > /pipe2.txt
grep -q "hello zelqa" /vars.txt
printf 'p\nq\nr\n' | grep q | rev > /pipe3.txt
grep -q q /pipe3.txt
grep -q alpha /sorted.txt
grep -q gamma /sorted.txt
wc -l /sorted.txt > /sorted.count
grep -q 3 /sorted.count
head -n 1 /sorted.txt > /first.txt
grep -q alpha /first.txt
tail -n 1 /sorted.txt > /last.txt
grep -q gamma /last.txt
grep -q AlphA /tr.txt
grep -q ahpla /rev.txt
wc -l /seq.txt > /seq.count
grep -q 5 /seq.count
head -n 1 /seq.txt > /seq.first
grep -q 1 /seq.first
tail -n 1 /seq.txt > /seq.last
grep -q 5 /seq.last
grep -q 4 /cut.txt
grep -q beta /tee.txt
grep -q beta /teeout.txt
grep -q alpha /head.txt
grep -q gamma /tail.txt
grep -q hello-suffix /vars.txt
grep -q aqlez /pipe.txt
grep -q x /pipe2.txt
grep -q missing /d/a.txt
echo "$?" > /miss.txt
grep -q 1 /miss.txt
true
echo "$?" > /true.txt
grep -q 0 /true.txt
false
echo "$?" > /false.txt
grep -q 1 /false.txt
wc -l /uniq.txt > /uniq.count
grep -q 3 /uniq.count
grep -q beta /uniq.txt
grep -q 3 /wordcount.txt
grep -q 6 /bytes.txt
