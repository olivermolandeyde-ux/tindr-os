<!-- SPDX-License-Identifier: Apache-2.0 -->
# Plan: kjøre Linux-programmer i ZELQA

Ønske fra Oliver (meldt av Varde-økta 2026-12-23): kunne laste ned og bruke vanlige apper i
Linux-format. **Ikke bygget ennå.** Planen under er et forslag, i trinn som hver kan prøves.

Å pakke ut en `.tgz` er lite arbeid. Det store er å kjøre programmene inni: de ber kjernen om
ting på Linux sin måte (ELF-filer og Linux-systemkall), og de fleste trenger også biblioteker og
et vindussystem.

| Trinn | Hva virker da | Størrelse |
|---|---|---|
| L1 | Pakke ut `.tar.gz`/`.tgz` i Filer | liten |
| L2 | Små statiske kommandolinjeprogrammer (én fil, ingen biblioteker) | stor |
| L3 | Vanlige kommandolinjeverktøy: filer, rør, prosesser, tråder, nett | svært stor |
| L4 | Programmer som trenger delte biblioteker | svært stor |
| L5 | Programmer med vinduer (krever et eget lag for grafikk) | størst, usikkert |

Hva som **ikke** kan loves: at store skrivebordsprogrammer (nettlesere, kontorpakker, spill) virker
før helt sent, om noen gang.

Regler som gjelder: all kode er vår egen, skrevet fra dokumentasjonen av systemkallene, ikke fra
Linux sin kildekode. Programmene kjører innestengt som andre apper.
