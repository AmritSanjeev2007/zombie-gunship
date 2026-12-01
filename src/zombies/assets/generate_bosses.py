"""Builds three low-poly boss meshes as OBJ + MTL. Y up, +Z forward, feet at y=0.

Usage: python generate_bosses.py src/zombies/assets   (needs numpy)
"""
import math, sys, os
import numpy as np

class Mesh:
    def __init__(self, name):
        self.name = name
        self.v = []      # positions
        self.faces = []  # (indices, material)
    def add(self, verts, faces, mat):
        """Adds one convex part. Faces are rewound to face away from the
        part's centre, so every triangle is counter-clockwise from outside
        (back-face culling safe)."""
        base = len(self.v)
        verts = [np.array(p, float) for p in verts]
        centre = sum(verts) / len(verts)
        self.v.extend(verts)
        for f in faces:
            pts = [verts[i] for i in f]
            n = newell(pts)
            if np.dot(n, sum(pts) / len(pts) - centre) < 0:
                f = tuple(reversed(f))
            self.faces.append(([base + i for i in f], mat))

def newell(pts):
    n = np.zeros(3)
    for k in range(len(pts)):
        a, b = pts[k], pts[(k + 1) % len(pts)]
        n += np.array([(a[1]-b[1])*(a[2]+b[2]), (a[2]-b[2])*(a[0]+b[0]), (a[0]-b[0])*(a[1]+b[1])])
    return n

def frame(axis):
    axis = axis / np.linalg.norm(axis)
    ref = np.array([0, 0, 1.0]) if abs(axis[2]) < 0.9 else np.array([1.0, 0, 0])
    side = np.cross(axis, ref); side /= np.linalg.norm(side)
    other = np.cross(side, axis)
    return axis, side, other

BOX_FACES = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]

def beam(m, a, b, w, d, mat, taper=1.0, wtaper=None):
    """Box from point a to point b; w along the side axis, d along the other.
    `taper` scales the far end."""
    a, b = np.array(a, float), np.array(b, float)
    axis, side, other = frame(b - a)
    # Keep "side" horizontal-ish (X) where possible so boxes don't twist.
    if abs(axis[1]) > 0.5:
        side = np.array([1.0, 0, 0]) - axis * axis[0]
        side /= np.linalg.norm(side)
        other = np.cross(axis, side)
    wt = taper if wtaper is None else wtaper
    verts = []
    for end, (sw, sd) in ((a, (1, 1)), (b, (wt, taper))):
        for (x, y) in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            verts.append(end + side * x * w * 0.5 * sw + other * y * d * 0.5 * sd)
    m.add(verts, BOX_FACES, mat)

def box(m, c, size, mat, rx=0.0):
    c = np.array(c, float); s = np.array(size, float) * 0.5
    ca, sa = math.cos(rx), math.sin(rx)
    R = np.array([[1, 0, 0], [0, ca, -sa], [0, sa, ca]])
    verts = []
    for y in (-1, 1):
        for (x, z) in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            verts.append(c + R @ (np.array([x, y, z]) * s))
    # bottom ring 0-3 (y=-1), top ring 4-7
    m.add(verts, [(0, 1, 2, 3), (4, 7, 6, 5), (0, 4, 5, 1), (1, 5, 6, 2), (2, 6, 7, 3), (3, 7, 4, 0)], mat)

def cylinder(m, a, b, r, mat, sides=8, r2=None):
    a, b = np.array(a, float), np.array(b, float)
    axis, side, other = frame(b - a)
    r2 = r if r2 is None else r2
    verts = []
    for end, rr in ((a, r), (b, r2)):
        for k in range(sides):
            t = 2 * math.pi * (k + 0.5) / sides
            verts.append(end + (side * math.cos(t) + other * math.sin(t)) * rr)
    faces = [(k, (k + 1) % sides, sides + (k + 1) % sides, sides + k) for k in range(sides)]
    faces.append(tuple(reversed(range(sides))))
    faces.append(tuple(range(sides, 2 * sides)))
    m.add(verts, faces, mat)

def mirror(f):
    """Call f(sign) for both sides."""
    for s in (-1, 1):
        f(s)

# ---------------------------------------------------------------- Brute
def brute():
    m = Mesh("boss_brute")
    def leg(s):
        hip, knee, ankle = (s*0.42, 1.05, -0.05), (s*0.5, 0.55, 0.12), (s*0.48, 0.12, 0.0)
        beam(m, hip, knee, 0.42, 0.45, "skin", 0.9)
        beam(m, knee, ankle, 0.38, 0.4, "skin", 0.85)
        box(m, (s*0.48, 0.07, 0.12), (0.4, 0.14, 0.62), "skin_dark")
        box(m, (s*0.5, 0.6, 0.22), (0.4, 0.3, 0.12), "armor")  # knee plate
    mirror(leg)
    box(m, (0, 1.08, -0.02), (1.1, 0.35, 0.7), "cloth")             # belt / pelvis
    beam(m, (0, 1.15, -0.05), (0, 2.05, 0.3), 1.35, 0.95, "skin", 1.2, 1.3)  # hunched torso
    beam(m, (0, 1.6, 0.25), (0, 2.0, 0.62), 1.0, 0.25, "armor", 1.1)     # chest plate
    box(m, (0, 2.08, 0.72), (0.46, 0.4, 0.46), "skin_dark", rx=0.25)      # low head
    mirror(lambda s: box(m, (s*0.1, 2.12, 0.96), (0.08, 0.06, 0.04), "eyes"))
    box(m, (0, 1.95, 0.9), (0.36, 0.12, 0.14), "bone")                   # jaw
    def arm(s):
        sh, el, wr = (s*0.92, 1.98, 0.25), (s*1.12, 1.35, 0.4), (s*1.05, 0.75, 0.6)
        box(m, (s*0.95, 2.15, 0.25), (0.65, 0.32, 0.75), "armor", rx=-0.15)  # shoulder pad
        beam(m, sh, el, 0.42, 0.42, "skin", 0.95)
        beam(m, el, wr, 0.5, 0.5, "skin", 1.05)
        box(m, (s*1.05, 0.58, 0.64), (0.56, 0.48, 0.56), "skin_dark")      # fist
        box(m, (s*1.12, 1.05, 0.5), (0.3, 0.45, 0.5), "armor")              # bracer
    mirror(arm)
    # spikes on the back
    for k, y in enumerate((1.5, 1.8)):
        beam(m, (0, y, -0.45 + 0.1*k), (0, y + 0.15, -0.8 + 0.1*k), 0.18, 0.18, "bone", 0.15)
    return m

# ---------------------------------------------------------------- Runner
def runner():
    m = Mesh("boss_runner")
    def leg(s):
        hip, knee, ankle, toe = (s*0.17, 1.12, -0.1), (s*0.2, 0.68, 0.25), (s*0.2, 0.22, -0.12), (s*0.2, 0.04, 0.18)
        beam(m, hip, knee, 0.2, 0.22, "skin", 0.8)
        beam(m, knee, ankle, 0.15, 0.16, "skin", 0.8)
        beam(m, ankle, toe, 0.12, 0.08, "skin_dark", 1.4)
    mirror(leg)
    box(m, (0, 1.12, -0.08), (0.42, 0.2, 0.3), "cloth")
    beam(m, (0, 1.15, -0.05), (0, 1.75, 0.5), 0.46, 0.3, "skin", 1.15)     # lean torso
    for k in range(3):                                                       # ribs
        t = 0.25 + 0.22 * k
        p = np.array([0, 1.15, -0.05]) + t * np.array([0, 0.6, 0.55])
        box(m, p + np.array([0, 0, 0.14]), (0.5, 0.05, 0.08), "bone", rx=0.75)
    beam(m, (0, 1.8, 0.55), (0, 1.9, 0.98), 0.26, 0.26, "skin_dark", 0.7)   # stretched head
    mirror(lambda s: box(m, (s*0.07, 1.93, 0.9), (0.05, 0.04, 0.04), "eyes"))
    def arm(s):
        sh, el, hand = (s*0.28, 1.72, 0.42), (s*0.38, 1.42, 0.05), (s*0.42, 1.28, -0.35)
        beam(m, sh, el, 0.13, 0.13, "skin", 0.85)
        beam(m, el, hand, 0.11, 0.11, "skin", 0.8)
        for c in (-1, 0, 1):                                                 # claws
            beam(m, hand, (s*0.42 + c*0.05, 1.18, -0.6), 0.04, 0.05, "bone", 0.2)
    mirror(arm)
    for k in range(4):                                                       # back spines
        p = np.array([0, 1.25, -0.2]) + k * np.array([0, 0.15, 0.15])
        beam(m, p, p + np.array([0, 0.22, -0.12]), 0.06, 0.1, "bone", 0.1)
    return m

# ---------------------------------------------------------------- Artillery
def artillery():
    m = Mesh("boss_artillery")
    def leg(s):
        hip, knee, ankle = (s*0.3, 1.0, 0.0), (s*0.34, 0.55, 0.1), (s*0.34, 0.1, 0.0)
        beam(m, hip, knee, 0.32, 0.34, "skin", 0.9)
        beam(m, knee, ankle, 0.3, 0.32, "skin", 0.9)
        box(m, (s*0.34, 0.06, 0.1), (0.34, 0.12, 0.5), "metal")
    mirror(leg)
    box(m, (0, 1.02, 0), (0.85, 0.3, 0.55), "cloth")
    beam(m, (0, 1.1, 0), (0, 1.95, 0.08), 0.95, 0.65, "skin", 1.1)          # upright torso
    box(m, (0, 1.55, 0.36), (0.8, 0.5, 0.1), "metal")                         # harness plate
    box(m, (-0.05, 2.15, 0.15), (0.4, 0.38, 0.4), "skin_dark")               # head
    box(m, (-0.05, 2.2, 0.36), (0.36, 0.1, 0.06), "eyes")                    # goggle visor
    # Left arm: normal, hanging.
    beam(m, (-0.58, 1.9, 0.05), (-0.68, 1.4, 0.15), 0.26, 0.26, "skin", 0.9)
    beam(m, (-0.68, 1.4, 0.15), (-0.66, 0.95, 0.35), 0.24, 0.24, "skin", 0.9)
    box(m, (-0.66, 0.88, 0.38), (0.26, 0.22, 0.26), "skin_dark")
    # Right side: shoulder mount and cannon.
    box(m, (0.6, 2.0, 0.0), (0.45, 0.25, 0.55), "metal")                     # mount plate
    box(m, (0.6, 2.18, 0.05), (0.18, 0.2, 0.25), "metal")                    # pivot
    cylinder(m, (0.6, 2.38, -0.55), (0.6, 2.38, 1.25), 0.2, "metal", 8)      # barrel
    cylinder(m, (0.6, 2.38, 1.1), (0.6, 2.38, 1.35), 0.27, "brass", 8)       # muzzle ring
    cylinder(m, (0.6, 2.38, 0.25), (0.6, 2.38, 0.4), 0.25, "brass", 8)       # mid band
    box(m, (0.6, 2.38, -0.62), (0.42, 0.42, 0.3), "metal")                   # breech
    # Stub of the right arm braced against the mount.
    beam(m, (0.6, 1.9, 0.05), (0.72, 1.5, 0.3), 0.26, 0.26, "skin", 0.9)
    beam(m, (0.72, 1.5, 0.3), (0.62, 2.2, 0.5), 0.22, 0.22, "skin", 0.85)
    # Ammo drum on the back, fed into the breech.
    cylinder(m, (-0.4, 1.65, -0.62), (0.4, 1.65, -0.62), 0.36, "metal", 10)
    beam(m, (0.3, 1.8, -0.62), (0.55, 2.22, -0.65), 0.16, 0.08, "brass", 1.0)
    box(m, (0, 1.6, -0.36), (0.7, 0.6, 0.1), "cloth")                         # straps
    return m

MATERIALS = {
    "skin": (0.36, 0.52, 0.26), "skin_dark": (0.27, 0.40, 0.20),
    "armor": (0.34, 0.34, 0.37), "metal": (0.22, 0.23, 0.25),
    "brass": (0.72, 0.56, 0.25), "cloth": (0.36, 0.25, 0.17),
    "bone": (0.82, 0.78, 0.66), "eyes": (1.0, 0.25, 0.1),
}

def write(m, out_dir):
    path = os.path.join(out_dir, m.name.replace("boss_", "") + ".obj")
    with open(path, "w", newline="\n") as f:
        f.write(f"# {m.name}: low-poly boss zombie. Y up, +Z forward, feet at y = 0.\n")
        f.write("# Flat shaded: one normal per face. Colours in bosses.mtl.\n")
        f.write("mtllib bosses.mtl\n")
        f.write(f"o {m.name}\n")
        for p in m.v:
            f.write(f"v {p[0]:.4f} {p[1]:.4f} {p[2]:.4f}\n")
        normals = []
        for idx, _ in m.faces:
            pts = [m.v[i] for i in idx]
            n = newell(pts)
            n /= max(np.linalg.norm(n), 1e-9)
            normals.append(n)
            f.write(f"vn {n[0]:.4f} {n[1]:.4f} {n[2]:.4f}\n")
        current = None
        for k, (idx, mat) in enumerate(m.faces):
            if mat != current:
                f.write(f"usemtl {mat}\n"); current = mat
            # Triangulate as a fan so loaders without polygon support work.
            for j in range(1, len(idx) - 1):
                tri = (idx[0], idx[j], idx[j + 1])
                f.write("f " + " ".join(f"{i+1}//{k+1}" for i in tri) + "\n")
    return path, normals

def write_mtl(out_dir):
    with open(os.path.join(out_dir, "bosses.mtl"), "w", newline="\n") as f:
        f.write("# Flat colours for the boss meshes.\n")
        for name, (r, g, b) in MATERIALS.items():
            f.write(f"\nnewmtl {name}\nKd {r:.3f} {g:.3f} {b:.3f}\n")
            if name == "eyes":
                f.write(f"Ke {r:.3f} {g:.3f} {b:.3f}\n")

if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    write_mtl(out)
    meshes = [brute(), runner(), artillery()]
    for m in meshes:
        path, _ = write(m, out)
        tris = sum(len(i) - 2 for i, _ in m.faces)
        ys = [p[1] for p in m.v]
        print(path, len(m.v), "verts", tris, "tris", f"height {max(ys):.2f}")
