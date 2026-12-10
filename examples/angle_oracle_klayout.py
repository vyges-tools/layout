# Compares the any-angle boolean's results (written by `examples/angle_oracle.rs`) with KLayout's
# Region booleans. Run headless:  klayout -b -r angle_oracle_klayout.py -rd input=angle_oracle.txt
# Refused operations are counted, not compared (KLayout snaps an off-grid crossing by its own rule).
#
# KLayout's edge processor snap-rounds: an edge passing within half a unit of a vertex of the
# arrangement is bent through it, even when every crossing is on the grid, so its result can differ
# from the exact one by slivers under one unit wide. Each operation is therefore classed as
#   equal  - KLayout's result XOR ours is empty at the layout's own scale;
#   snap   - not equal, but with every coordinate scaled by 1000 (exact for both) the XOR has no
#            part wider than 4 units (0.004 of a unit at the original scale): rounding only;
#   MISMATCH - anything else.
import pya

path = input  # noqa: F821  (set by -rd input=...)


def poly(words, k=1):
    return [pya.Point(int(x) * k, int(y) * k) for x, y in (w.split(",") for w in words)]


def region(polys, k=1):
    r = pya.Region()
    for p in polys:
        r.insert(pya.Polygon(poly(p, k)))
    return r


def boolean(name, ra, rb):
    r = {"and": lambda: ra & rb, "or": lambda: ra + rb, "not": lambda: ra - rb, "xor": lambda: ra ^ rb}[name]()
    r.merge()
    return r


def ours(polys, k=1):
    r = pya.Region()
    for hull, holes in polys:
        p = pya.Polygon(poly(hull, k))
        for h in holes:
            p.insert_hole(poly(h, k))
        r.insert(p)
    return r


cases = []
cur = None
for line in open(path):
    w = line.split()
    if not w:
        continue
    if w[0] == "case":
        cur = {"n": w[1], "A": [], "B": [], "ops": []}
        cases.append(cur)
    elif w[0] in ("A", "B"):
        cur[w[0]].append(w[1:])
    elif w[0] == "op":
        cur["ops"].append({"name": w[1], "refused": None, "polys": []})
    elif w[0] == "refused":
        cur["ops"][-1]["refused"] = " ".join(w[1:])
    elif w[0] == "P":
        cur["ops"][-1]["polys"].append([w[1:], []])
    elif w[0] == "H":
        cur["ops"][-1]["polys"][-1][1].append(w[1:])

equal = snap = refused = bad = 0
for c in cases:
    ra, rb = region(c["A"]), region(c["B"])
    for o in c["ops"]:
        if o["refused"] is not None:
            refused += 1
            continue
        if (boolean(o["name"], ra, rb) ^ ours(o["polys"])).is_empty():
            equal += 1
            continue
        k = 1000
        diff = boolean(o["name"], region(c["A"], k), region(c["B"], k)) ^ ours(o["polys"], k)
        if diff.sized(-2).is_empty():
            snap += 1
        else:
            bad += 1
            if bad <= 10:
                print("MISMATCH case %s %s: %s" % (c["n"], o["name"], [str(p) for p in diff.each()][:4]))
print("equal %d, snap-rounding only %d, mismatches %d, refused %d" % (equal, snap, bad, refused))
