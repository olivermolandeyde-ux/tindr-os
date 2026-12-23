#!/usr/bin/env python3
"""Fjord Sans — geometrisk, monolinje, nordisk-ren UI-font.

Alle glyfer bygges fra primitiver (rektangel, superellipse-ring, diagonal),
slås sammen med skia-pathops, og skrives ut som .glyphs (Glyphs 3) + .otf.
Endre konstantene under for å justere vekt/proporsjoner, kjør på nytt.
"""
import math
from pathlib import Path as FP
from pathops import Path, op, PathOp, simplify
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.areaPen import AreaPen
from fontTools.pens.reverseContourPen import ReverseContourPen
import ufoLib2

OUT = FP(__file__).parent
FAMILY = "Fjord Sans"

# ---- metrikk ---------------------------------------------------------------
C, X, ASC, DSC = 700, 520, 740, -200      # versal, x-høyde, oppstrek, nedstrek
O, OC = 10, 12                            # overshoot små / store
W, H = 74, 64                             # minuskel: stamme / horisontal
WC, HC = 80, 68                           # versal
WF, HF = 78, 68                           # tall
K, KI = 0.585, 0.60                        # superellipse-håndtak (0.552 = sirkel)
B = 5000
DR = 48                                   # prikk-radius

# ---- primitiver ------------------------------------------------------------
def poly(*pts):
    p = Path(); pen = p.getPen(); pen.moveTo(pts[0])
    for q in pts[1:]: pen.lineTo(q)
    pen.closePath(); return p

def rect(x0, y0, x1, y1): return poly((x0, y0), (x1, y0), (x1, y1), (x0, y1))

def oval(cx, cy, rx, ry, k=K):
    p = Path(); pen = p.getPen(); pen.moveTo((cx + rx, cy))
    pen.curveTo((cx + rx, cy + k*ry), (cx + k*rx, cy + ry), (cx, cy + ry))
    pen.curveTo((cx - k*rx, cy + ry), (cx - rx, cy + k*ry), (cx - rx, cy))
    pen.curveTo((cx - rx, cy - k*ry), (cx - k*rx, cy - ry), (cx, cy - ry))
    pen.curveTo((cx + k*rx, cy - ry), (cx + rx, cy - k*ry), (cx + rx, cy))
    pen.closePath(); return p

def U(*ps):
    out = Path()
    for p in ps: out = op(out, p, PathOp.UNION)
    return out

def D(a, *bs):
    for b in bs: a = op(a, b, PathOp.DIFFERENCE)
    return a

def I(a, b): return op(a, b, PathOp.INTERSECTION)
def keep(p, x0=-B, y0=-B, x1=B, y1=B): return I(p, rect(x0, y0, x1, y1))
def ring(cx, cy, rx, ry, w, h, thin=0):
    """thin<0: tynnere mot venstre, thin>0: tynnere mot høyre (overgang mot stamme)"""
    return D(oval(cx, cy, rx, ry), oval(cx + thin, cy, rx - w + abs(thin), ry - h, KI))
def dot(cx, cy, r=DR): return oval(cx, cy, r, r, 0.56)

def hw(t, dx, dy):
    """horisontal bredde som gir perpendikulær tykkelse t på en diagonal"""
    return t * math.hypot(dx, dy) / abs(dy)

def stroke(x0, y0, x1, y1, t):
    """diagonal med horisontale ender, gitt senterlinje"""
    w = hw(t, x1 - x0, y1 - y0) / 2
    return poly((x0 - w, y0), (x0 + w, y0), (x1 + w, y1), (x1 - w, y1))

def ext(p0, p1, x):
    """punkt på linjen p0->p1 ved gitt x"""
    (x0, y0), (x1, y1) = p0, p1
    return (x, y0 + (x - x0) / (x1 - x0) * (y1 - y0))

def on_line(p0, p1, y):
    (x0, y0), (x1, y1) = p0, p1
    return x0 + (y - y0) / (y1 - y0) * (x1 - x0)

def vee(xl, xr, yo, yp, t, f=0.32):
    """V: åpen ende ved yo (xl..xr), spiss ved yp. Flipp yo/yp for A."""
    m = (xl + xr) / 2
    w = hw(t, m - xl - 0.3*t, yo - yp)
    a = poly((xl, yo), (xl + w, yo), (m - f*w + w, yp), (m - f*w, yp))
    b = poly((xr, yo), (xr - w, yo), (m + f*w - w, yp), (m + f*w, yp))
    hull = poly((xl, yo), (xr, yo), (m + f*w, yp), (m - f*w, yp))
    return I(U(a, b), hull), w

def dbowl(x0, y0, x1, y1, rx, w, h):
    """D-formet bue: flat venstre, rund høyre"""
    ry = (y1 - y0) / 2; cy = (y0 + y1) / 2; cx = x1 - rx
    outer = U(rect(x0, y0, cx + 1, y1), keep(oval(cx, cy, rx, ry), x0=cx))
    inner = U(rect(x0 + w, y0 + h, cx + 1, y1 - h), keep(oval(cx, cy, rx - w, ry - h, KI), x0=cx))
    return D(outer, inner)

def xform(p, t):
    q = Path(); p.draw(TransformPen(q.getPen(), t)); return q

def rot(p, cx, cy): return xform(p, (-1, 0, 0, -1, 2*cx, 2*cy))
def mirx(p, cx): return xform(p, (-1, 0, 0, 1, 2*cx, 0))
def move(p, dx, dy=0): return xform(p, (1, 0, 0, 1, dx, dy))

# ---- glyf-register ---------------------------------------------------------
GLYPHS = []   # (navn, unicode, path, lsb, rsb, fast_bredde)

def g(name, uni, path, l, r, width=None):
    GLYPHS.append((name, uni, path, l, r, width))
    return path

S, R, DG = 70, 44, 12          # sidelagre minuskel: rett / rund / diagonal
SC, RC, DC = 88, 52, 14        # versal

# ---- minuskler -------------------------------------------------------------
BR, BRY = 262, X/2 + O
TJ = 13   # hvor mye bollen tynnes der den møter stammen
def bowl(cx=BR, thin=0): return ring(cx, X/2, BR, BRY, W, H, thin)

o = g("o", 0x6F, bowl(), R, R)
g("b", 0x62, U(rect(0, 0, W, ASC), bowl(thin=-TJ)), S, R)
g("d", 0x64, U(bowl(thin=TJ), rect(2*BR - W, 0, 2*BR, ASC)), R, S)
g("p", 0x70, U(rect(0, DSC, W, X), bowl(thin=-TJ)), S, R)
g("q", 0x71, U(bowl(thin=TJ), rect(2*BR - W, DSC, 2*BR, X)), R, S)
a = g("a", 0x61, U(bowl(thin=TJ), rect(2*BR - W, 0, 2*BR, X)), R, S)

gy, gry = DSC - O + 170, 170
hook = D(keep(ring(BR, gy, BR, gry, W, H), y1=gy), rect(-B, gy - 0.42*gry, BR, B))
g("g", 0x67, U(bowl(thin=TJ), rect(2*BR - W, gy, 2*BR, X), hook), R, S)

by = X * 0.52
e = g("e", 0x65, D(U(bowl(), rect(W/2, by - H/2, 2*BR - W/2, by + H/2)),
                   rect(BR, X*0.21, B, by - H/2)), R, R - 4)
g("c", 0x63, D(bowl(), rect(BR + 20, X*0.27, B, X*0.73)), R, R - 14)

NR = 236; NRY = NR * 0.92; NCY = X + O - NRY
def arch(x0, r=NR, ry=NRY, cy=NCY, thin=-TJ): return keep(ring(x0 + r, cy, r, ry, W, H, thin), y0=cy)
n = g("n", 0x6E, U(rect(0, 0, W, X), arch(0), rect(2*NR - W, 0, 2*NR, NCY + 1)), S, S)
g("h", 0x68, U(rect(0, 0, W, ASC), arch(0), rect(2*NR - W, 0, 2*NR, NCY + 1)), S, S)
MR = 186; MRY = MR * 0.96; MCY = X + O - MRY
m2 = 2*MR - W
g("m", 0x6D, U(rect(0, 0, W, X), arch(0, MR, MRY, MCY), arch(m2, MR, MRY, MCY, 0),
               rect(m2, 0, m2 + W, MCY + 1), rect(m2 + 2*MR - W, 0, m2 + 2*MR, MCY + 1)), S, S)
g("u", 0x75, rot(n, NR, X/2), S, S)
g("r", 0x72, U(rect(0, 0, W, X), keep(arch(0), x1=NR*1.62)), S, 4)

g("i", 0x69, U(rect(0, 0, W, X), dot(W/2, X + 150)), S, S)
JR, JRY = 140, 150
jcy = DSC - O + JRY; jx = 1.62*JR - W
g("j", 0x6A, U(rect(jx, jcy, jx + W, X),
               keep(ring(jx + W - JR, jcy, JR, JRY, W, H), y1=jcy, x0=jx + W - 1.62*JR),
               dot(jx + W/2, X + 150)), -10, S)
g("l", 0x6C, rect(0, 0, W, ASC), S, S)
g("t", 0x74, U(rect(80, 0, 80 + W, 650), rect(0, X - H, 300, X)), 26, 30)
FR = 140; fx = 70; fcy = ASC + O - FR
g("f", 0x66, U(rect(fx, 0, fx + W, fcy + 1),
               keep(ring(fx + FR, fcy, FR, FR, W, H), y0=fcy, x1=fx + FR*1.55),
               rect(0, X - H, 310, X)), 26, 14)

def kshape(stem_top, top_y, arm_top_x, arm_stem_y, leg_x, leg_join_y, w, t):
    arm_line = ((arm_top_x, top_y), (w, arm_stem_y))
    far = ext(*arm_line, -80)
    arm = keep(stroke(far[0], far[1], arm_top_x, top_y, t), x0=0)
    lx = on_line(*arm_line, leg_join_y)
    leg = keep(stroke(lx, leg_join_y, leg_x, 0, t), y0=0)
    return U(rect(0, 0, w, stem_top), arm, leg)

g("k", 0x6B, kshape(ASC, X, 440, 175, 455, 300, W, W*0.95), S, DG)

v, vw = vee(0, 480, X, 0, W*0.95)
g("v", 0x76, v, DG, DG)
w1, ww = vee(0, 400, X, 0, W*0.9)
g("w", 0x77, U(w1, move(w1, 400 - 1.3*ww)), DG, DG)
# y: venstre strek til grunnlinjen, høyre strek fortsetter ned i nedstrek
_, yw = vee(0, 480, X, 0, W*0.95)
m_, f_ = 240, 0.32
lt, lb = (yw/2, X), (m_ - f_*yw + yw/2, 0)          # venstre senterlinje
rt, rb = (480 - yw/2, X), (m_ + f_*yw - yw/2, 0)    # høyre senterlinje
ky = X * (1 - ((rt[0] - lt[0]) / ((lb[0] - lt[0]) - (rb[0] - rt[0]))))
kx = on_line(lt, lb, ky)
xb = on_line((480, X), (m_ + f_*yw, 0), DSC)
g("y", 0x79, U(stroke(kx, ky, lt[0], X, W*0.95), poly((480, X), (480 - yw, X), (xb - yw, DSC), (xb, DSC))), DG, DG)
xw = hw(W*0.95, 470 - 100, X)
g("x", 0x78, U(poly((0, X), (xw, X), (470, 0), (470 - xw, 0)),
               poly((470, X), (470 - xw, X), (0, 0), (xw, 0))), DG, DG)
zw = hw(W*0.95, 430 - 120, X - 2*H)
g("z", 0x7A, U(rect(14, X - H, 424, X), rect(0, 0, 430, H),
               poly((424 - zw, X - H), (424, X - H), (zw, H), (0, H))), 22, 22)

def s_shape(cx, rxu, rxl, top, bot, w, h, term=0.28):
    ry = (top - bot + h) / 4
    cyu, cyl = top - ry, bot + ry
    up = D(ring(cx, cyu, rxu, ry, w, h), rect(cx, -B, B, cyu + term*ry))
    lo = D(ring(cx, cyl, rxl, ry, w, h), rect(-B, cyl - term*ry, cx, B))
    return U(up, lo)

g("s", 0x73, s_shape(228, 212, 228, X + O, -O, W*0.96, H), R - 6, R - 6)

# ---- versaler --------------------------------------------------------------
HW = 610; hb = C*0.5 - HC/2
g("H", 0x48, U(rect(0, 0, WC, C), rect(HW - WC, 0, HW, C), rect(0, hb, HW, hb + HC)), SC, SC)
g("I", 0x49, rect(0, 0, WC, C), SC, SC)
g("L", 0x4C, U(rect(0, 0, WC, C), rect(0, 0, 430, HC)), SC, 24)
E = g("E", 0x45, U(rect(0, 0, WC, C), rect(0, C - HC, 450, C), rect(0, hb, 420, hb + HC), rect(0, 0, 460, HC)), SC, 34)
g("F", 0x46, U(rect(0, 0, WC, C), rect(0, C - HC, 450, C), rect(0, hb - 10, 410, hb - 10 + HC)), SC, 30)
g("T", 0x54, U(rect(0, C - HC, 580, C), rect(290 - WC/2, 0, 290 + WC/2, C)), 18, 18)
g("D", 0x44, U(rect(0, 0, WC, C), dbowl(0, -0, 640, C, 310, WC, HC)), SC, RC)
py0 = C * 0.40
P = U(rect(0, 0, WC, C), dbowl(0, py0, 560, C, (C - py0)/2, WC, HC))
g("P", 0x50, P, SC, RC - 4)
ym = C * 0.53
g("B", 0x42, U(rect(0, 0, WC, C), dbowl(0, 0, 590, ym + HC/2, (ym + HC/2)/2, WC, HC),
               dbowl(0, ym - HC/2, 550, C, (C - ym + HC/2)/2, WC, HC)), SC, RC)
g("R", 0x52, U(P, keep(stroke(300, py0 + HC/2, 575, 0, WC*0.95), y0=0)), SC, DC)
g("K", 0x4B, kshape(C, C, 600, C*0.27, 620, C*0.47, WC, WC*0.95), SC, DC)

ORX, ORY = 372, C/2 + OC
Oring = ring(ORX, C/2, ORX, ORY, WC, HC)
g("O", 0x4F, Oring, RC, RC)
CRX = 340
Cring = ring(CRX, C/2, CRX, ORY, WC, HC)
g("C", 0x43, D(Cring, rect(CRX*1.12, C*0.29, B, C*0.71)), RC, 26)
GRX = 352
g("G", 0x47, U(D(ring(GRX, C/2, GRX, ORY, WC, HC), rect(GRX, C*0.46, B, C*0.71)),
               rect(GRX + 30, C*0.46 - HC, 2*GRX, C*0.46)), RC, SC - 20)
g("Q", 0x51, U(Oring, stroke(ORX + 120, C*0.24, 2*ORX + 40, -70, WC*0.95)), RC, RC - 10)
g("Oslash", 0xD8, U(Oring, keep(stroke(-30, -50, 2*ORX + 30, C + 50, HC*0.92), x0=-30, x1=2*ORX + 30)), RC, RC)

JW = 440; JJR = JW/2 - 10; jjry = 190; jjcy = -OC + jjry
g("J", 0x4A, U(rect(JW - WC, jjcy, JW, C),
               D(keep(ring(JW - JJR, jjcy, JJR, jjry, WC, HC), y1=jjcy), rect(-B, jjcy - 0.2*jjry, JW - JJR, B))),
  24, SC)
UW = 630; ury = UW/2 * 0.92; ucy = -OC + ury
g("U", 0x55, U(rect(0, ucy, WC, C), rect(UW - WC, ucy, UW, C),
               keep(ring(UW/2, ucy, UW/2, ury, WC, HC), y1=ucy)), SC, SC)
MW = 770
mv, _ = vee(0, MW, C, 0, WC*0.9)
g("M", 0x4D, U(rect(0, 0, WC, C), rect(MW - WC, 0, MW, C), mv), SC, SC)
NW = 630; nw = hw(WC*0.95, NW - 120, C)
g("N", 0x4E, U(rect(0, 0, WC, C), rect(NW - WC, 0, NW, C), poly((0, C), (nw, C), (NW, 0), (NW - nw, 0))), SC, SC)
V, _ = vee(0, 680, C, 0, WC*0.98)
g("V", 0x56, V, DC, DC)
W1, Ww = vee(0, 540, C, 0, WC*0.92)
g("W", 0x57, U(W1, move(W1, 540 - 1.3*Ww)), DC, DC)
XW = 640; xxw = hw(WC*0.95, XW - 120, C)
g("X", 0x58, U(poly((0, C), (xxw, C), (XW, 0), (XW - xxw, 0)), poly((XW, C), (XW - xxw, C), (0, 0), (xxw, 0))), DC, DC)
YW = 660; yym = C * 0.42
Yv, _ = vee(0, YW, C, yym, WC*0.98)
g("Y", 0x59, U(Yv, rect(YW/2 - WC/2, 0, YW/2 + WC/2, yym + 30)), DC, DC)
ZW = 600; zzw = hw(WC*0.95, ZW - 140, C - 2*HC)
g("Z", 0x5A, U(rect(16, C - HC, ZW - 8, C), rect(0, 0, ZW, HC),
               poly((ZW - 8 - zzw, C - HC), (ZW - 8, C - HC), (zzw, HC), (0, HC))), 26, 26)

def a_shape(AW, t, bar_y):
    av, aw = vee(0, AW, 0, C, t)        # åpen nede, spiss oppe
    m = AW/2; f = 0.32
    hull = poly((0, 0), (AW, 0), (m + f*aw, C), (m - f*aw, C))
    return U(av, I(rect(0, bar_y, AW, bar_y + HC), hull))

A = g("A", 0x41, a_shape(700, WC*0.98, C*0.25), DC, DC)
g("Aring", 0xC5, U(A, ring(350, C + 150, 96, 96, 56, 54)), DC, DC)

# Æ: diagonal + E
sx = 330; aew = hw(WC*0.98, sx, C)
ae_hull = poly((0, 0), (sx + WC, 0), (sx + WC, C), (sx, C))
g("AE", 0xC6, U(poly((0, 0), (aew, 0), (sx + aew, C), (sx, C)),
                rect(sx, 0, sx + WC, C), rect(sx, C - HC, sx + 430, C), rect(sx, hb, sx + 400, hb + HC),
                rect(sx, 0, sx + 440, HC), I(rect(0, C*0.25, sx + 10, C*0.25 + HC), ae_hull)), DC, 34)

def s_cap(): return s_shape(285, 262, 285, C + OC, -OC, WC*0.96, HC)
g("S", 0x53, s_cap(), RC - 6, RC - 6)

# ---- nordiske minuskler ----------------------------------------------------
g("aring", 0xE5, U(a, ring(BR, X + 160, 92, 92, 54, 52)), R, S)
g("ae", 0xE6, U(bowl(), move(e, 2*BR - W)), R, R - 4)
g("oslash", 0xF8, U(o, keep(stroke(-20, -40, 2*BR + 20, X + 40, H*0.9), x0=-20, x1=2*BR + 20)), R, R)

# ---- tall (tabulære, bredde 600) ------------------------------------------
FW = 600
g("zero", 0x30, ring(240, C/2, 240, C/2 + OC, WF, HF), 0, 0, FW)
sxx = 260
flag = keep(stroke(sxx - 130, C - 210, sxx + WF/2, C, HF*1.05), y1=C, x1=sxx + WF)
# A foot, so that the one fills its width like the other figures.
g("one", 0x31, U(rect(sxx, 0, sxx + WF, C), flag, rect(sxx + WF/2 - 170, 0, sxx + WF/2 + 170, HF)), 0, 0, FW)
r2x, r2y = 228, 200; c2 = 240; cy2 = C + OC - r2y
arc2 = D(keep(ring(c2, cy2, r2x, r2y, WF, HF), y0=cy2), rect(-B, -B, c2, cy2 + 0.22*r2y))
d2 = hw(WF, c2 + r2x - 110, cy2 - HF)
g("two", 0x32, U(arc2, poly((c2 + r2x - d2, cy2), (c2 + r2x, cy2), (d2, HF), (0, HF)), rect(0, 0, c2 + r2x + 6, HF)), 0, 0, FW)

def three():
    ry = (C + 2*OC + HF) / 4; cx = 240
    cyu, cyl = C + OC - ry, -OC + ry
    up = D(ring(cx, cyu, 212, ry, WF, HF), rect(-B, -B, cx, cyu + 0.22*ry))
    lo = D(ring(cx, cyl, 236, ry, WF, HF), rect(-B, cyl - 0.22*ry, cx, B))
    mid = rect(cx - 80, cyu - ry, cx + 1, cyu - ry + HF)
    return U(up, lo, mid)
g("three", 0x33, three(), 0, 0, FW)
s4 = 330; b4 = 190; d4 = hw(WF, s4, C - b4)
g("four", 0x34, U(rect(s4, 0, s4 + WF, C), rect(0, b4, 480, b4 + HF),
                  poly((0, b4), (d4, b4), (s4 + WF, C), (s4 + WF - d4, C))), 0, 0, FW)
c5, rx5, ry5 = 245, 238, 222; cy5 = -OC + ry5; sx5 = 34
g("five", 0x35, U(D(ring(c5, cy5, rx5, ry5, WF, HF), rect(-B, cy5 - 0.3*ry5, c5, B)),
                  rect(sx5, cy5 + ry5 - HF, c5 + 1, cy5 + ry5),
                  rect(sx5, cy5 + ry5 - HF, sx5 + WF, C), rect(sx5, C - HF, 450, C)), 0, 0, FW)
c6, rx6, ry6 = 245, 240, 232; cy6 = -OC + ry6
RB = 300; cxb = c6 - rx6 + RB          # stor kvartbue = oppstrek, tangent til bollen
up6 = keep(ring(cxb, cy6, RB, C + OC - cy6, WF, HF), y0=cy6, x1=cxb + 70)
six = U(ring(c6, cy6, rx6, ry6, WF, HF), up6)
g("six", 0x36, six, 0, 0, FW)
g("nine", 0x39, rot(six, c6, C/2), 0, 0, FW)
d7 = hw(WF, 470 - 150, C - HF)
g("seven", 0x37, U(rect(0, C - HF, 470, C), poly((470 - d7, C - HF), (470, C - HF), (150 + d7, 0), (150, 0))), 0, 0, FW)
ry8 = (C + 2*OC + HF) / 4
g("eight", 0x38, U(ring(240, C + OC - ry8, 208, ry8, WF, HF), ring(240, -OC + ry8, 236, ry8, WF, HF)), 0, 0, FW)

# ---- tegnsetting -----------------------------------------------------------
g("space", 0x20, Path(), 0, 0, 250)
g("period", 0x2E, dot(DR, DR), 60, 60)
comma = U(dot(DR, DR), keep(stroke(DR + 18, DR, DR - 40, -150, W*0.85), x0=-B, y1=DR))
g("comma", 0x2C, comma, 60, 50)
g("colon", 0x3A, U(dot(DR, DR), dot(DR, X - DR)), 60, 60)
g("semicolon", 0x3B, U(comma, dot(DR, X - DR)), 60, 50)
g("exclam", 0x21, U(rect(DR - W/2, 240, DR + W/2, C), dot(DR, DR)), 60, 60)
qcx, qrx, qry = 205, 205, 178; qcy = C + OC - qry
qarc = D(ring(qcx, qcy, qrx, qry, W, H), rect(-B, -B, qcx, qcy + 0.25*qry))
g("question", 0x3F, U(qarc, rect(qcx, 240, qcx + W, qcy - qry + H), dot(qcx + W/2, DR)), 30, 40)
g("hyphen", 0x2D, rect(0, 245, 300, 245 + H), 40, 40)
g("endash", 0x2013, rect(0, 245, 500, 245 + H), 0, 0)
g("quotesingle", 0x27, rect(0, C - 230, W, C), 60, 60)
g("quotedbl", 0x22, U(rect(0, C - 230, W, C), rect(W + 70, C - 230, 2*W + 70, C)), 60, 60)
chev, _ = vee(0, 270, 190, 0, W*0.88)
chev_r = move(xform(chev, (0, 1, -1, 0, 0, 0)), 0, 270 - 135)   # spiss mot høyre, sentrert på x-høyde/2
g("guilsinglright", 0x203A, chev_r, 40, 40)
g("guilsinglleft", 0x2039, mirx(chev_r, 0), 40, 40)
g("guillemetright", 0xBB, U(chev_r, move(chev_r, 175)), 40, 40)
g("guillemetleft", 0xAB, mirx(U(chev_r, move(chev_r, 175)), 0), 40, 40)
paren = keep(ring(300, 280, 300, 560, W*0.95, H), x1=300 - 0.36*300, y0=-170, y1=730)
g("parenleft", 0x28, paren, 50, 20)
g("parenright", 0x29, mirx(paren, 180), 20, 50)
pr = 118
g("percent", 0x25, U(ring(pr, C - 150, pr, 150, 70, 62), ring(600 - pr, 150, pr, 150, 70, 62),
                     stroke(110, -20, 490, C + 20, W*0.85)), 30, 30)
g("slash", 0x2F, stroke(0, -60, 330, C + 40, W*0.9), 10, 10)
g("plus", 0x2B, U(rect(0, 300 - H/2, 440, 300 + H/2), rect(220 - W/2, 80, 220 + W/2, 520)), 50, 50)
g("equal", 0x3D, U(rect(0, 190, 440, 190 + H), rect(0, 370, 440, 370 + H)), 50, 50)
g("underscore", 0x5F, rect(0, -150, 520, -150 + H), 0, 0)
g(".notdef", None, D(rect(0, 0, 500, C), rect(60, 60, 440, C - 60)), 50, 50)

# ---- avrunding av hjørner -------------------------------------------------
from fontTools.pens.recordingPen import RecordingPen
from fontTools.misc.bezierTools import splitCubicAtT, calcCubicArcLength
CORNER = 9          # radius for avrundede hjørner (0 = skarpe)

def _segments(path):
    """-> liste av konturer, hver en liste av segmenter [(start, c1, c2, end)] (linje: c1=c2=None)"""
    rec = RecordingPen(); path.draw(rec)
    out, cur, pt = [], [], None
    for opname, args in rec.value:
        if opname == "moveTo": cur, pt = [], args[0]; start = pt
        elif opname == "lineTo": cur.append((pt, None, None, args[0])); pt = args[0]
        elif opname == "curveTo": cur.append((pt, args[0], args[1], args[2])); pt = args[2]
        elif opname == "qCurveTo": raise ValueError("quadratic")
        elif opname in ("closePath", "endPath"):
            if pt != start: cur.append((pt, None, None, start))
            if cur: out.append(cur)
    return out

def _unit(a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]; l = math.hypot(dx, dy)
    return (dx / l, dy / l) if l > 1e-6 else None

def _tan_out(seg):   # retning ved start
    s, c1, c2, e = seg
    for q in ((c1, c2, e) if c1 else (e,)):
        u = _unit(s, q)
        if u: return u
def _tan_in(seg):    # retning ved slutt
    s, c1, c2, e = seg
    for q in ((c2, c1, s) if c1 else (s,)):
        u = _unit(q, e)
        if u: return u

def _length(seg):
    s, c1, c2, e = seg
    return calcCubicArcLength(s, c1, c2, e) if c1 else math.dist(s, e)

def _trim(seg, d, at_end):
    """kutt d enheter av start/slutt på segmentet"""
    s, c1, c2, e = seg; L = _length(seg)
    t = d / L
    if not c1:
        if at_end: return (s, None, None, (e[0] + (s[0] - e[0]) * t, e[1] + (s[1] - e[1]) * t))
        return ((s[0] + (e[0] - s[0]) * t, s[1] + (e[1] - s[1]) * t), None, None, e)
    a, b = splitCubicAtT(s, c1, c2, e, 1 - t if at_end else t)
    return (a if at_end else b)

def round_corners(path, r=CORNER):
    if r <= 0: return path
    res = Path(); pen = res.getPen()
    for segs in _segments(path):
        n = len(segs); segs = list(segs)
        corner = [False] * n            # hjørne ved starten av segs[i]
        for i in range(n):
            a, b = _tan_in(segs[i - 1]), _tan_out(segs[i])
            # bare utvendige (konvekse) hjørner: venstresving når blekket ligger til venstre
            if a and b and a[0]*b[1] - a[1]*b[0] > 0 and a[0]*b[0] + a[1]*b[1] < math.cos(math.radians(25)):
                corner[i] = True
        rr = []
        for i in range(n):              # radius per hjørne, begrenset av segmentlengder
            if not corner[i]: rr.append(0); continue
            lim = min(_length(segs[i - 1]), _length(segs[i])) * 0.45
            rr.append(min(r, lim))
        trimmed = []
        for i in range(n):
            seg = segs[i]; L = _length(seg)
            d0, d1 = rr[i], rr[(i + 1) % n]
            if d0: seg = _trim(seg, d0, False)
            if d1: seg = _trim(seg, d1 * L / max(_length(seg), 1e-6), True)
            trimmed.append(seg)
        # tegn: før hvert segment med hjørne, sett inn bue fra forrige slutt
        pen.moveTo(trimmed[-1][3])
        for i in range(n):
            if rr[i]:
                p0, p1 = trimmed[i - 1][3], trimmed[i][0]
                ti, to = _tan_in(trimmed[i - 1]), _tan_out(trimmed[i])
                k = 0.55 * rr[i]
                pen.curveTo((p0[0] + ti[0]*k, p0[1] + ti[1]*k), (p1[0] - to[0]*k, p1[1] - to[1]*k), p1)
            s_, c1, c2, e = trimmed[i]
            if c1: pen.curveTo(c1, c2, e)
            else: pen.lineTo(e)
        pen.closePath()
    return res

# ---- bygg UFO --------------------------------------------------------------
def ccw_area(p):
    pen = AreaPen(); p.draw(pen); return pen.value

ufo = ufoLib2.Font()
i = ufo.info
i.familyName, i.styleName = FAMILY, "Regular"
i.versionMajor, i.versionMinor = 1, 0
i.unitsPerEm = 1000
i.ascender, i.descender, i.xHeight, i.capHeight = ASC, DSC, X, C
i.openTypeHheaAscender, i.openTypeHheaDescender, i.openTypeHheaLineGap = 960, -260, 0
i.openTypeOS2TypoAscender, i.openTypeOS2TypoDescender, i.openTypeOS2TypoLineGap = 960, -260, 0
i.openTypeOS2WinAscent, i.openTypeOS2WinDescent = 980, 280
i.openTypeOS2Selection = [7]   # USE_TYPO_METRICS
i.copyright = "Fjord Sans"
order = []
for name, uni, path, l, r, width in GLYPHS:
    path = simplify(path, fix_winding=True, clockwise=False)
    path = round_corners(path)
    gl = ufo.newGlyph(name); order.append(name)
    if uni: gl.unicodes = [uni]
    if path.bounds and path.bounds != (0, 0, 0, 0):
        x0, _, x1, _ = path.bounds
        if width:                                   # sentrert, fast bredde
            dx = (width - (x1 - x0)) / 2 - x0
            gl.width = width
        else:
            dx = l - x0
            gl.width = round(x1 - x0 + l + r)
        path = move(path, dx)
        pen = gl.getPen()
        # PostScript-retning: ytre konturer mot klokka (positivt areal)
        path.draw(ReverseContourPen(pen) if ccw_area(path) < 0 else pen)
    else:
        gl.width = width or 250
ufo.glyphOrder = order
ufo.lib["public.glyphOrder"] = order
# avrund punkter til heltall
for gl in ufo:
    for c in gl.contours:
        for pt in c.points:
            pt.x, pt.y = round(pt.x), round(pt.y)

# ---- kerning (klassebasert) ----------------------------------------------
# kern1 = høyre side av første glyf, kern2 = venstre side av andre glyf
K1 = {
    "O": "O Q D Oslash", "T": "T", "V": "V W", "Y": "Y", "A": "A Aring", "L": "L",
    "P": "P", "F": "F", "K": "K X", "R": "R", "o": "o b p e c oslash ae", "r": "r",
    "v": "v w y", "k": "k x", "f": "f", "t": "t", "period": "period comma",
    "quote": "quotesingle quotedbl", "hyphen": "hyphen endash",
}
K2 = {
    "O": "O C G Q Oslash", "T": "T", "V": "V W", "Y": "Y", "A": "A Aring AE", "J": "J",
    "o": "o c d e q g a oslash ae aring", "v": "v w y", "x": "x", "s": "s", "z": "z",
    "n": "m n p r u", "period": "period comma", "quote": "quotesingle quotedbl",
    "hyphen": "hyphen endash",
}
PAIRS = {
    "T": dict(o=-80, A=-60, v=-50, n=-45, period=-90, s=-70, z=-50, x=-45, hyphen=-60, J=-60, O=-10),
    "V": dict(A=-50, o=-55, period=-80, n=-25, s=-45, hyphen=-30, O=-10, J=-40),
    "Y": dict(A=-60, o=-80, period=-90, n=-40, s=-60, v=-30, hyphen=-70, O=-15, J=-50),
    "A": dict(T=-60, V=-50, Y=-60, O=-18, v=-30, quote=-70),
    "O": dict(A=-18, T=-15, V=-12, Y=-20, period=-25, x=-10),
    "L": dict(T=-80, V=-60, Y=-80, quote=-90, O=-20, v=-40, hyphen=-50),
    "P": dict(A=-50, period=-110, o=-25, J=-50),
    "F": dict(A=-40, period=-90, o=-25, J=-50),
    "K": dict(O=-30, o=-30, v=-30, hyphen=-50),
    "R": dict(o=-15, T=-15, V=-15, Y=-20),
    "o": dict(v=-15, x=-15, T=-70, V=-45, Y=-70, quote=-20, period=-10),
    "r": dict(period=-80, o=-15, hyphen=-30),
    "v": dict(period=-70, o=-15, T=-50, Y=-30),
    "k": dict(o=-25, hyphen=-30),
    "f": dict(o=-15, period=-50, quote=30),
    "t": dict(o=-10),
    "period": dict(T=-90, V=-80, Y=-90, quote=-110, v=-60, O=-25),
    "quote": dict(A=-70, o=-40, period=-110, J=-60),
    "hyphen": dict(T=-60, V=-30, Y=-70),
}
for side, groups in (("public.kern1", K1), ("public.kern2", K2)):
    seen = set()
    for gname, members in groups.items():
        m = members.split(); assert not seen & set(m), (side, gname); seen |= set(m)
        assert all(x in ufo for x in m), (gname, [x for x in m if x not in ufo])
        ufo.groups[f"{side}.{gname}"] = m
for l, row in PAIRS.items():
    for r, v in row.items():
        ufo.kerning[(f"public.kern1.{l}", f"public.kern2.{r}")] = v

# ---- eksport ---------------------------------------------------------------
import glyphsLib, ufo2ft
gs = glyphsLib.to_glyphs([ufo], minimize_ufo_diffs=False)
gs.format_version = 3
gs.save(str(OUT / "FjordSans.glyphs"))
otf = ufo2ft.compileOTF(ufo, removeOverlaps=True)
otf.save(str(OUT / "FjordSans-Regular.otf"))
print(f"{len(order)} glyfer -> FjordSans.glyphs + FjordSans-Regular.otf")
