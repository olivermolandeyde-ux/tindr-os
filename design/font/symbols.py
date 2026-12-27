# SPDX-License-Identifier: Apache-2.0
# Writes crates/zelqa-font/src/symbols.rs and the signs at the end of zelqa-sans.glyphs.
# Run from the repository root: python3 design/font/symbols.py && cargo fmt -p zelqa-font
import math
STEP_HALF = 39  # half the regular stroke, for the bearings
BEAR = 70
glyphs = []  # (char, strokes as text lines with points)
fills = []

def circle(cx, cy, r, n=48):
    return [(cx + r * math.cos(i * 2 * math.pi / n), cy + r * math.sin(i * 2 * math.pi / n)) for i in range(n)]
def star(cx, cy, r, inner):
    return [(cx + (r if i % 2 == 0 else inner) * math.cos(math.radians(90 + i * 36)),
             cy + (r if i % 2 == 0 else inner) * math.sin(math.radians(90 + i * 36))) for i in range(10)]
def heart(k):
    pts = []
    for i in range(48):
        t = i / 48 * 2 * math.pi
        x = 16 * math.sin(t) ** 3
        y = 13 * math.cos(t) - 5 * math.cos(2 * t) - 2 * math.cos(3 * t) - math.cos(4 * t)
        pts.append((x * k, 350 + y * k))
    return pts
def tri(r, turn, cy=330):
    return [(r * math.cos(math.radians(turn + i * 120)), cy + r * math.sin(math.radians(turn + i * 120))) for i in range(3)]
def box(x0, y0, x1, y1): return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]

def round_heart():
    # two round lobes and the straight sides that leave them for the point
    cx, cy, r, tip = 140, 430, 160, 50
    notch = math.degrees(math.acos(cx / r))
    far = math.hypot(cx, cy - tip)
    end = math.degrees(math.atan2(tip - cy, -cx)) + math.degrees(math.acos(r / far))
    start = 180 - notch
    right = [(cx + r * math.cos(math.radians(start + (end - start) * i / 16)),
              cy + r * math.sin(math.radians(start + (end - start) * i / 16))) for i in range(17)]
    return right + [(0, tip)] + [(-x, y) for x, y in right[::-1][:-1]]

def area(pts):
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(pts, pts[1:] + pts[:1])) / 2

def shifted(a, b, t):
    # the line through a and b moved t to its left
    dx, dy = b[0] - a[0], b[1] - a[1]
    d = math.hypot(dx, dy)
    nx, ny = -dy / d * t, dx / d * t
    return (a[0] + nx, a[1] + ny), (b[0] + nx, b[1] + ny)

def corner(a, v, b, t):
    (p, q), (r, u) = shifted(a, v, t), shifted(v, b, t)
    d1 = (q[0] - p[0], q[1] - p[1]); d2 = (u[0] - r[0], u[1] - r[1])
    cross = d1[0] * d2[1] - d1[1] * d2[0]
    if abs(cross) < 1e-6:
        return q
    k = ((r[0] - p[0]) * d2[1] - (r[1] - p[1]) * d2[0]) / cross
    x, y = p[0] + d1[0] * k, p[1] + d1[1] * k
    far = math.hypot(x - v[0], y - v[1])
    if far > 4 * abs(t):
        x, y = v[0] + (x - v[0]) * 4 * abs(t) / far, v[1] + (y - v[1]) * 4 * abs(t) / far
    return (x, y)

def ring(pts, t=72):
    into = t if area(pts) > 0 else -t
    inner = [corner(pts[i - 1], pts[i], pts[(i + 1) % len(pts)], into) for i in range(len(pts))]
    return [pts, inner[::-1]]

def thick(line, w):
    def side(line):
        first = shifted(line[0], line[1], w / 2)[0]
        last = shifted(line[-2], line[-1], w / 2)[1]
        mids = [corner(line[i - 1], line[i], line[i + 1], w / 2) for i in range(1, len(line) - 1)]
        return [first] + mids + [last]
    return side(line) + side(line[::-1])

def filled(ch, contours, bear=BEAR, width=None):
    if not isinstance(contours[0], list):
        contours = [contours]
    xs = [p[0] for c in contours for p in c]
    lo, hi = width or (min(xs), max(xs))
    out = [[(round(x - lo + bear), round(y)) for x, y in c] for c in contours]
    fills.append((ch, round(hi - lo + 2 * bear), out))

def pair(full, hollow, pts, bear=BEAR, t=72):
    # the filled sign and its empty twin: one outline, so one width and one place
    if full: filled(full, pts, bear)
    if hollow: filled(hollow, ring(pts, t), bear)

def centred(pts, cy=330):
    ys = [p[1] for p in pts]
    move = cy - (min(ys) + max(ys)) / 2
    return [(x, y + move) for x, y in pts]

pair("\u25a0", "\u25a1", box(0, 80, 500, 580))
pair("\u25aa", "\u25ab", box(0, 200, 260, 460), t=60)
pair("\u25cf", "\u25cb", circle(0, 330, 270))
filled("\u25e6", ring(circle(0, 300, 135), 70))
pair("\u2605", "\u2606", star(0, 320, 380, 160), 50, 55)
pair("\u2665", "\u2661", centred(round_heart()), t=70)
pair("\u25c6", "\u25c7", [(0, 330), (260, 20), (520, 330), (260, 640)])
for full, hollow, turn in (("\u25b2", "\u25b3", 90), ("\u25bc", "\u25bd", 270), ("\u25b6", "\u25b7", 0), ("\u25c0", "\u25c1", 180)):
    pair(full, hollow, centred(tri(300, turn)))
filled("\u25ba", centred(tri(300, 0)))
filled("\u25c4", centred(tri(300, 180)))
for c, turn in (("\u25b4", 90), ("\u25be", 270), ("\u25b8", 0), ("\u25c2", 180)):
    filled(c, centred(tri(215, turn)))
filled("\u2023", centred(tri(160, 0), 300))
filled("\u2714", thick([(0, 330), (170, 150), (520, 580)], 130))
for c, w in (("\u2716", 130), ("\u2718", 110)):
    a, b = thick([(0, 110), (440, 550)], w), thick([(0, 550), (440, 110)], w)
    filled(c, [a, b if area(a) * area(b) > 0 else b[::-1]])
square = box(0, 40, 580, 620)
tick = thick([(125, 340), (250, 210), (465, 480)], 80)
cross = [thick([(150, 190), (430, 470)], 72), thick([(150, 470), (430, 190)], 72)]
def turned(c, like):
    return c if area(c) * area(like) > 0 else c[::-1]
filled("\u2610", ring(square, 65))
filled("\u2611", ring(square, 65) + [turned(tick, square)])
filled("\u2612", ring(square, 65) + [turned(c, square) for c in cross])
tr = [(0, 30), (800, 30), (400, 700)]
filled("\u26a0", ring(tr, 56) + [turned(box(365, 250, 435, 470), tr), turned(box(365, 120, 435, 190), tr)], 60)


def rect(x0, y0, x1, y1): return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
def alias(new, old, adv=None):
    a = next(f for f in fills if f[0] == old)
    fills.append((new, a[1], a[2]))
alias("\u2764", "\u2665"); alias("\u2b50", "\u2605"); alias("\u2705", "\u2611"); alias("\u274c", "\u2716")
alias("\u27a4", "\u25ba")
heavy = [(0, 275), (330, 275), (330, 120), (600, 330), (330, 540), (330, 385), (0, 385)]
for c in "\u279c\u2794\u27a1":
    filled(c, heavy)
filled("\u276f", thick([(0, 620), (230, 340), (0, 60)], 110))
filled("\u276e", thick([(230, 620), (0, 340), (230, 60)], 110))
def turn_back(hook):
    head = thick([(230, 450), (40, 260), (230, 70)], 80)
    stem = thick(hook, 80)
    return [head, stem if area(stem) * area(head) > 0 else stem[::-1]]
filled("\u21b5", turn_back([(520, 620), (520, 260), (60, 260)]))
filled("\u21a9", turn_back([(200, 560), (520, 560), (520, 260), (60, 260)]))

# Lines and blocks for tables, trees and code: a cell as wide as a fixed-width letter,
# and tall enough that the lines of two rows meet.
W, LOW, HIGH, MID, AXIS, T = 600, -450, 1090, 330, 300, 35
def cell(ch, rects):
    fills.append((ch, W, [rect(*r) for r in rects]))
L = (0, MID - T, AXIS + T, MID + T); R = (AXIS - T, MID - T, W, MID + T)
U = (AXIS - T, MID - T, AXIS + T, HIGH); D = (AXIS - T, LOW, AXIS + T, MID + T)
for ch, arms in (("\u2500", [(0, MID - T, W, MID + T)]), ("\u2502", [(AXIS - T, LOW, AXIS + T, HIGH)]),
                 ("\u250c", [R, D]), ("\u2510", [L, D]), ("\u2514", [R, U]), ("\u2518", [L, U]),
                 
                 ("\u251c", [R, U, D]), ("\u2524", [L, U, D]), ("\u252c", [L, R, D]), ("\u2534", [L, R, U]),
                 ("\u253c", [L, R, U, D])):
    cell(ch, arms)
BEND = 230
def corner_round(sx, sy):
    cx, cy = AXIS + sx * BEND, MID + sy * BEND
    def arc(r):
        return [(cx - sx * r * math.cos(i * math.pi / 2 / 12), cy - sy * r * math.sin(i * math.pi / 2 / 12)) for i in range(13)]
    edge, end = (W if sx > 0 else 0), (HIGH if sy > 0 else LOW)
    big, small = BEND + T, BEND - T
    outer, inner = arc(big), arc(small)
    shape = [(edge, cy - sy * big)] + [(cx, cy - sy * big)][:0] + outer[::-1][0:] + [(AXIS - sx * T, end), (AXIS + sx * T, end)] + inner + [(edge, cy - sy * small)]
    return [(round(x), round(y)) for x, y in shape]
for ch, sx, sy in (("\u256d", 1, -1), ("\u256e", -1, -1), ("\u2570", 1, 1), ("\u256f", -1, 1)):
    fills.append((ch, W, [corner_round(sx, sy)]))
G = 120  # half the way between the two lines of a double one
A, B, C, E = AXIS - G, AXIS + G, MID - G, MID + G
def h(y, x0=0, x1=W): return (x0, y - T, x1, y + T)
def v(x, y0=LOW, y1=HIGH): return (x - T, y0, x + T, y1)
cell("\u2550", [h(C), h(E)])
cell("\u2551", [v(A), v(B)])
cell("\u2554", [h(E, A - T), v(A, LOW, E + T), h(C, B - T), v(B, LOW, C + T)])
cell("\u2557", [h(E, 0, B + T), v(B, LOW, E + T), h(C, 0, A + T), v(A, LOW, C + T)])
cell("\u255a", [h(C, A - T), v(A, C - T, HIGH), h(E, B - T), v(B, E - T, HIGH)])
cell("\u255d", [h(C, 0, B + T), v(B, C - T, HIGH), h(E, 0, A + T), v(A, E - T, HIGH)])
cell("\u2588", [(0, LOW, W, HIGH)])
B2 = 70  # half a heavy line
cell("\u2501", [(0, MID - B2, W, MID + B2)])
cell("\u2503", [(AXIS - B2, LOW, AXIS + B2, HIGH)])
cell("\u2504", [(x, MID - T, x + 120, MID + T) for x in (40, 240, 440)])
cell("\u254c", [(x, MID - T, x + 200, MID + T) for x in (50, 350)])
cell("\u258c", [(0, LOW, W // 2, HIGH)])
cell("\u2590", [(W // 2, LOW, W, HIGH)])
# the three shades: a quarter, a half and three quarters of small squares
ROWS, SIDE = 8, 154
for ch, keep in (("\u2591", lambda i, j: i % 2 == 0 and j % 2 == 0), ("\u2592", lambda i, j: (i + j) % 2 == 0),
                 ("\u2593", lambda i, j: not (i % 2 and j % 2))):
    cell(ch, [(i * 150, LOW + j * 192, i * 150 + 150, LOW + j * 192 + 192) for i in range(4) for j in range(ROWS) if keep(i, j)])
# Braille, which programs turn round while they work: a dot for each of the eight bits.
AT = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)]
for bits in range(256):
    dots = []
    for n, (col, row) in enumerate(AT):
        if bits >> n & 1:
            x, y = 150 + col * 220, 640 - row * 210
            dots.append((x, y, x + 100, y + 100))
    cell(chr(0x2800 + bits), dots)
cell("\u2580", [(0, MID, W, HIGH)])
cell("\u2584", [(0, LOW, W, MID)])


# Every join of the light, heavy and double lines: l, r, u, d say which arms there are.
JOINS = ("lr", "ud", "rd", "ld", "ru", "lu", "rud", "lud", "lrd", "lru", "lrud")
HEAVY = dict(zip(JOINS, "\u2501\u2503\u250f\u2513\u2517\u251b\u2523\u252b\u2533\u253b\u254b"))
DOUBLE = dict(zip(JOINS, "\u2550\u2551\u2554\u2557\u255a\u255d\u2560\u2563\u2566\u2569\u256c"))
done = {f[0] for f in fills}
def arms(dirs, half):
    out = []
    if "l" in dirs: out.append((0, MID - half, AXIS + half, MID + half))
    if "r" in dirs: out.append((AXIS - half, MID - half, W, MID + half))
    if "u" in dirs: out.append((AXIS - half, MID - half, AXIS + half, HIGH))
    if "d" in dirs: out.append((AXIS - half, LOW, AXIS + half, MID + half))
    return out
for dirs, ch in HEAVY.items():
    if ch not in done: cell(ch, arms(dirs, 70))
def double(dirs):
    # what is left of two wide arms once their middles are taken out
    g, t = 120, T
    xs = sorted({0, W, AXIS - g - t, AXIS - g + t, AXIS + g - t, AXIS + g + t})
    ys = sorted({LOW, HIGH, MID - g - t, MID - g + t, MID + g - t, MID + g + t})
    def within(x, y, r): return r[0] < x < r[2] and r[1] < y < r[3]
    outer, inner = arms(dirs, g + t), arms(dirs, g - t)
    rects = []
    for y0, y1 in zip(ys, ys[1:]):
        run = None
        for x0, x1 in zip(xs, xs[1:]):
            x, y = (x0 + x1) / 2, (y0 + y1) / 2
            if any(within(x, y, r) for r in outer) and not any(within(x, y, r) for r in inner):
                run = (run[0], y0, x1, y1) if run else (x0, y0, x1, y1)
            else:
                if run: rects.append(run)
                run = None
        if run: rects.append(run)
    return rects
for dirs, ch in DOUBLE.items():
    if ch not in done: cell(ch, double(dirs))
# Eighths, for bars that grow and small charts.
for n, ch in zip((1, 2, 3, 5, 6, 7), "\u2581\u2582\u2583\u2585\u2586\u2587"):
    cell(ch, [(0, LOW, W, LOW + (HIGH - LOW) * n // 8)])
cell("\u2594", [(0, HIGH - (HIGH - LOW) // 8, W, HIGH)])
cell("\u2595", [(W * 7 // 8, LOW, W, HIGH)])
for n, ch in zip((1, 2, 3, 5, 6, 7), "\u258f\u258e\u258d\u258b\u258a\u2589"):
    cell(ch, [(0, LOW, W * n // 8, HIGH)])

def wind(shapes):
    return [c if area(c) > 0 else c[::-1] for c in shapes]
left = [(600 - x, y) for x, y in heavy][::-1]
filled("\u2b05", left)
filled("\u2b06", [(y, x + 30) for x, y in heavy][::-1])
filled("\u2b07", [(y, 630 - x) for x, y in heavy][::-1])
alias("\u26ab", "\u25cf"); alias("\u26aa", "\u25cb")
filled("\u25c9", ring(circle(0, 330, 270), 60) + [circle(0, 330, 120)])
filled("\u2666", [(0, 330), (210, 20), (420, 330), (210, 640)])
spade = [(x, 660 - y) for x, y in centred(round_heart())]
filled("\u2660", wind([spade, [(-30, 250), (30, 250), (110, 20), (-110, 20)]]))
filled("\u2663", wind([circle(0, 500, 150), circle(-170, 270, 150), circle(170, 270, 150),
                       circle(0, 300, 80), [(-30, 290), (30, 290), (110, 20), (-110, 20)]]))
pair(None, "\u25b9", centred(tri(215, 0)), t=55)
pair(None, "\u25c3", centred(tri(215, 180)), t=55)

# Arrows and the commonest warnings and marks, drawn for a cell of fixed-width text, where
# the others would have to shrink to little more than half.
cells = []
def lines(ch, strokes, w=72):
    kept = [[(min(590, max(10, x)), y) for x, y in thick(list(p), w)] for p in strokes]
    cells.append((ch, W, wind(kept)))
def head(tip, back, side=175):
    dx, dy = tip[0] - back[0], tip[1] - back[1]
    d = math.hypot(dx, dy)
    dx, dy = dx / d, dy / d
    return [(tip[0] - side * (dx - dy), tip[1] - side * (dy + dx)), tip,
            (tip[0] - side * (dx + dy), tip[1] - side * (dy - dx))]
for ch, a, b in (("\u2192", (30, 330), (560, 330)), ("\u2190", (570, 330), (40, 330)),
                 ("\u2191", (300, 40), (300, 640)), ("\u2193", (300, 640), (300, 40)),
                 ("\u2197", (90, 110), (510, 550)), ("\u2198", (90, 550), (510, 110)),
                 ("\u2199", (510, 550), (90, 110)), ("\u2196", (510, 110), (90, 550))):
    lines(ch, [[a, b], head(b, a)])
lines("\u2194", [[(70, 330), (530, 330)], head((535, 330), (0, 330)), head((65, 330), (600, 330))])
lines("\u2195", [[(300, 40), (300, 620)], head((300, 640), (300, 0)), head((300, 20), (300, 660))])
lines("\u21d2", [[(30, 440), (440, 440)], [(30, 220), (440, 220)], [(330, 590), (570, 330), (330, 70)]], 64)
lines("\u21d0", [[(570, 440), (160, 440)], [(570, 220), (160, 220)], [(270, 590), (30, 330), (270, 70)]], 64)
lines("\u21d4", [[(150, 440), (450, 440)], [(150, 220), (450, 220)], [(380, 590), (580, 330), (380, 70)],
                 [(220, 590), (20, 330), (220, 70)]], 58)
lines("\u21d5", [[(200, 130), (200, 530)], [(400, 130), (400, 530)], [(40, 470), (300, 690), (560, 470)],
                 [(40, 190), (300, -30), (560, 190)]], 58)
tr = [(5, -20), (595, -20), (300, 740)]
outer, inner = ring(tr, 48)
cells.append(("\u26a0", W, [outer, inner, turned(box(255, 210, 345, 470), outer),
                             turned(box(255, 55, 345, 150), outer)]))
mail = box(10, 60, 590, 560)
cells.append(("\u2709", W, ring(mail, 56) + [turned(thick([(30, 540), (300, 300), (570, 540)], 64), mail)]))
five = star(300, 320, 300, 130)
cells.append(("\u2605", W, [five])); cells.append(("\u2606", W, ring(five, 45)))
love = [(x * 0.95 + 300, y) for x, y in centred(round_heart())]
cells.append(("\u2665", W, [love])); cells.append(("\u2661", W, ring(love, 58)))
frame = box(30, 50, 570, 590)
cells.append(("\u2610", W, ring(frame, 56)))
def inside(shape):
    return turned(shape, frame)
cells.append(("\u2611", W, ring(frame, 56) + [inside(thick([(140, 330), (260, 210), (460, 450)], 76))]))
cells.append(("\u2612", W, ring(frame, 56) + [inside(thick([(160, 180), (440, 460)], 66)),
                                              inside(thick([(160, 460), (440, 180)], 66))]))

# Stroked signs: a list of ("p", points) and ("o", cx, cy, r).
def stroked(ch, parts, bear=BEAR):
    # Where the ink reaches: open ends are cut flat, joins are round.
    xs = []
    for part in parts:
        if part[0] == "p":
            pts = part[1]
            for (ax, ay), (bx, by) in zip(pts, pts[1:]):
                d = math.hypot(bx - ax, by - ay) or 1
                wide = abs(by - ay) / d * STEP_HALF
                xs += [ax - wide, ax + wide, bx - wide, bx + wide]
            for x, _ in pts[1:-1]:
                xs += [x - STEP_HALF, x + STEP_HALF]
        else:
            xs += [part[1] - part[3] - STEP_HALF, part[1] + part[3] + STEP_HALF]
    lo = min(xs); hi = max(xs)
    move = bear - lo
    glyphs.append((ch, round(hi - lo + 2 * bear), parts, move))
def P(*pts): return ("p", list(pts))
def closed(pts): return ("p", pts + [pts[0], pts[1]])
def O(cx, cy, r): return ("o", cx, cy, r)
def dot(cx, cy, r): return [O(cx, cy, r)]

stroked("\u2713", [P((0, 300), (150, 110), (480, 590))])
for c in "\u2715\u2717":
    stroked(c, [P((0, 110), (420, 550)), P((0, 550), (420, 110))])

def arrow(a, b, wing=210):
    ang = math.atan2(b[1] - a[1], b[0] - a[0])
    w = [(b[0] + wing * math.cos(ang + math.pi + s), b[1] + wing * math.sin(ang + math.pi + s)) for s in (0.75, -0.75)]
    return [P(a, b), P(w[0], b, w[1])]
# The four straight arrows are one drawing turned, so that they match.
stroked("\u2192", arrow((0, 330), (590, 330), 230), 60)
stroked("\u2190", arrow((590, 330), (0, 330), 230), 60)
stroked("\u2191", arrow((0, 35), (0, 625), 230), 60)
stroked("\u2193", arrow((0, 625), (0, 35), 230), 60)
for c, a, b in (("\u2197", (0, 100), (400, 500)), ("\u2198", (0, 500), (400, 100)),
                ("\u2199", (400, 500), (0, 100)), ("\u2196", (400, 100), (0, 500))):
    stroked(c, arrow(a, b))
stroked("\u2194", arrow((330, 330), (660, 330)) + arrow((330, 330), (0, 330)), 60)
stroked("\u21d0", [P((100, 450), (690, 450)), P((100, 210), (690, 210)), P((230, 580), (0, 330), (230, 80))], 60)
stroked("\u21d2", [P((0, 450), (590, 450)), P((0, 210), (590, 210)), P((460, 580), (690, 330), (460, 80))], 60)
stroked("\u21d4", [P((110, 450), (610, 450)), P((110, 210), (610, 210)), P((480, 580), (720, 330), (480, 80)), P((240, 580), (0, 330), (240, 80))], 60)
stroked("\u2195", arrow((0, 330), (0, 625), 190) + arrow((0, 330), (0, 35), 190), 60)
stroked("\u21d5", [P((-90, 90), (-90, 570)), P((90, 90), (90, 570)), P((-220, 450), (0, 660), (220, 450)), P((-220, 210), (0, 0), (220, 210))], 60)
stroked("\u2630", [P((0, y), (540, y)) for y in (120, 330, 540)])
stroked("\u22ee", [p for y in (90, 330, 570) for p in dot(0, y, 20)], 90)
stroked("\u22ef", [p for x in (0, 260, 520) for p in dot(x, 330, 20)])
stroked("\u2139", [P((0, 440), (110, 440), (110, 0)), P((0, 0), (220, 0))] + dot(100, 640, 16), 90)
stroked("\u2709", [closed(box(0, 90, 680, 560)), P((0, 560), (340, 300), (680, 560))])

def f(v): return str(int(round(v)))
path = "design/font/zelqa-sans.glyphs"
MARK = "\n# ---- Symbols that web pages use ----"
whole = open(path).read().split(MARK)[0]
if not whole.endswith("\n"): whole += "\n"
open(path, "w").write(whole)
out = ["", "# ---- Symbols that web pages use ----", "# The shapes are outlines in crates/zelqa-font/src/symbols.rs."]
for ch, adv, parts, move in glyphs:
    if "glyph U+%04X " % ord(ch) in open(path).read() or "glyph %s " % ch in open(path).read():
        # an older drawing of the same sign makes way for this one
        lines = open(path).read().split("\n"); keep = []; skip = False
        for line in lines:
            if line.startswith("glyph "):
                skip = line.split()[1] in (ch, "U+%04X" % ord(ch))
            elif line.startswith("#") or not line.strip():
                skip = False
            if not skip: keep.append(line)
        open(path, "w").write("\n".join(keep))
    out.append("glyph U+%04X %d" % (ord(ch), adv))
    for part in parts:
        if part[0] == "p":
            x, y = part[1][0]; out.append("  M %s %s" % (f(x + move), f(y)))
            out += ["  L %s %s" % (f(x + move), f(y)) for x, y in part[1][1:]]
        else:
            out.append("  O %s %s %s %s" % (f(part[1] + move), f(part[2]), f(part[3]), f(part[3])))
open(path, "a").write("\n".join(out) + "\n")

rs = ["// SPDX-License-Identifier: Apache-2.0",
      "//! Written by design/font/symbols.py: do not edit, change that and run it again.",
      "//!",
      "//! The signs of web pages and terminals that are drawn as outlines: squares, discs,",
      "//! triangles, stars, hearts and boxes, filled or hollow,",
      "//! as outlines in thousandths of the size. Drawn for ZELQA from plain geometry.",
      "", "use crate::fjord::fill_contours;", "use crate::{FP, Style, Typeface, WEIGHT_BOLD, typographic_weight};", "use alloc::vec::Vec;", "",
      "/// A sign, its advance and its outlines, from the baseline upwards. A hole runs the",
      "/// other way round than what it is cut from.",
      "type Sign = (char, i16, &'static [&'static [(i16, i16)]]);", "",
      "/// In order of their numbers, for the search.", "const SIGNS: &[Sign] = &["]
for ch, adv, contours in sorted(fills, key=lambda f: f[0]):
    shapes = ", ".join("&[%s]" % ", ".join("(%d, %d)" % p for p in c) for c in contours)
    rs.append("    ('\\u{%04x}', %d, &[%s])," % (ord(ch), adv, shapes))
rs += ["];", "", "/// Drawn a cell wide, for fixed-width text.", "const CELLS: &[Sign] = &["]
for ch, adv, contours in sorted(cells, key=lambda f: f[0]):
    shapes = ", ".join("&[%s]" % ", ".join("(%d, %d)" % (round(x), round(y)) for x, y in c) for c in contours)
    rs.append("    ('\\u{%04x}', %d, &[%s])," % (ord(ch), adv, shapes))
rs += ["];", "", '''/// The face of one of the tables. It has no letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Symbols(&'static [Sign]);

/// The signs, for the fallbacks of a stack.
pub static SYMBOLS: Symbols = Symbols(SIGNS);

/// Those drawn for fixed-width text, to stand before the others there.
pub static CELL_SYMBOLS: Symbols = Symbols(CELLS);

/// Whether `c` is one of these signs.
pub(crate) fn has(c: char) -> bool {
    SYMBOLS.sign(c).is_some()
}

impl Symbols {
    fn sign(&self, c: char) -> Option<&'static Sign> {
        let table: &'static [Sign] = self.0;
        let at = table.binary_search_by_key(&c, |s| s.0).ok()?;
        Some(&table[at])
    }
}

fn to_fp(units: i16, size: u32) -> i32 {
    (i64::from(units) * i64::from(size) * i64::from(FP) / 1000) as i32
}

/// Half the widths of the light and the heavy line.
const HALVES: [i16; 2] = [35, 70];

/// Where an edge of a line stands, on a whole pixel, when `v` is one: a line is a whole
/// number of pixels wide, set around where its middle falls. `flip` where more units
/// are fewer pixels.
fn line_edge(
    v: i16,
    middles: &[i16],
    size: u32,
    flip: bool,
    at: impl Fn(i16) -> i32,
) -> Option<i32> {
    let (middle, half) = middles.iter().find_map(|&m| {
        let half = (v - m).abs();
        HALVES.contains(&half).then_some((m, half))
    })?;
    let wide = ((to_fp(2 * half, size) + FP / 2) / FP).max(1) * FP;
    let first = (at(middle) - wide / 2 + FP / 2).div_euclid(FP) * FP;
    Some(if (v < middle) != flip {
        first
    } else {
        first + wide
    })
}

impl Typeface for Symbols {
    fn has_glyph(&self, c: char) -> bool {
        self.sign(c).is_some()
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        self.sign(c).map_or(0, |s| to_fp(s.1, style.size))
            + (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let Some(&(_, _, outlines)) = self.sign(c) else {
            return;
        };
        // Bold lays the outlines beside themselves, which closes the holes by as much.
        let moves: &[(i16, i16)] = match typographic_weight(style.weight) {
            WEIGHT_BOLD => &[(-14, 0), (14, 0), (0, 24)],
            _ => &[(0, 0)],
        };
        // Lines and blocks of a table stand on whole pixels: the cells end on the same
        // ones their neighbours start on, so no seam shows, and every line is as wide
        // as every other, whatever part of a pixel its cell starts at.
        let joined = ('\\u{2500}'..='\\u{259f}').contains(&c);
        let whole = |v: i32| (v + FP / 2).div_euclid(FP) * FP;
        let (left, right) = (whole(x), whole(x + to_fp(600, style.size)));
        let across = move |px: i16| {
            let span = i64::from(right - left);
            let flat = |units: i16| left + (span * i64::from(units) / 600) as i32;
            match joined {
                false => x + to_fp(px, style.size),
                true if px == 0 || px == 600 => flat(px),
                true => line_edge(px, &[300, 180, 420], style.size, false, flat)
                    .unwrap_or_else(|| flat(px)),
            }
        };
        let up = move |py: i16| {
            let flat = |units: i16| baseline - to_fp(units, style.size);
            match joined {
                false => flat(py),
                // Upwards in the outlines is towards less on the screen.
                true => line_edge(py, &[330, 210, 450], style.size, true, flat)
                    .unwrap_or_else(|| flat(py)),
            }
        };
        let shapes: Vec<Vec<(i32, i32)>> = moves
            .iter()
            .flat_map(|&(dx, dy)| {
                let at = move |&(px, py): &(i16, i16)| {
                    (
                        across(px + dx),
                        up(py + dy),
                    )
                };
                outlines.iter().map(move |o| o.iter().map(at).collect())
            })
            .collect();
        let shapes: Vec<&[(i32, i32)]> = shapes.iter().map(Vec::as_slice).collect();
        fill_contours(&shapes, plot);
    }
}''']
open("crates/zelqa-font/src/symbols.rs", "w").write("\n".join(rs) + "\n")
