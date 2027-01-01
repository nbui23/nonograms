"""python3 tools/turn.py <outdir> <puzzle.non>...

Writes each puzzle in its 8 orientations, because one run of a hard puzzle depends a lot on luck."""
import os, sys

for path in sys.argv[2:]:
    clues, key = {}, None
    for line in open(path):
        line = line.strip()
        if line in ("rows", "columns"):
            key = line
            clues[key] = []
        elif key and line and line[0].isdigit():
            clues[key].append(line.split(","))
    for t in range(8):
        a, b = clues["rows"], clues["columns"]
        if t & 1:
            a, b = b, a
        if t & 2:  # mirror left to right
            a, b = [x[::-1] for x in a], b[::-1]
        if t & 4:  # mirror top to bottom
            a, b = a[::-1], [x[::-1] for x in b]
        name = os.path.splitext(os.path.basename(path))[0]
        with open(f"{sys.argv[1]}/{name}-{t}.non", "w") as out:
            print(f"width {len(b)}\nheight {len(a)}\n\nrows", *(",".join(x) for x in a),
                  "\ncolumns", *(",".join(x) for x in b), sep="\n", file=out)
