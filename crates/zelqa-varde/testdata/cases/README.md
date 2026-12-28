<!-- SPDX-License-Identifier: Apache-2.0 -->
# Small layouts, and where Chromium puts them

Each `.txt` holds cases of three lines: the markup, what Chromium 159 answered (the height of
the case, and then each element with its place and size), and an empty line. They were made
with the letters of `assets/fonts/inter`. The test `small_layouts_are_as_in_other_browsers`
lays each out and compares. A case that starts with `#` is known not to be right
yet; the random ones are taken evenly by how long they are, right or wrong.

`hand` was written by hand, the others by `make.py`: a kind, a seed and how many, for example
`python3 make.py table 7 200 > page.html`. Open that page in Chromium with the font served at
`/T.otf`; each case then writes its answer to the console.
