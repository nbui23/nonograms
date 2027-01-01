"""nonograms 2 < puzzle.non | python3 tools/check.py puzzle.non

Makes sure that every picture fits every clue and that no picture repeats. Shares no code with the solver."""
import sys
from itertools import groupby

clues, key = {}, None
for line in open(sys.argv[1]):
    line = line.strip()
    if line in ("rows", "columns"):
        key = line
        clues[key] = []
    elif key and line and line[0].isdigit():
        clues[key].append([int(x) for x in line.split(",") if int(x)])
rows, columns = clues["rows"], clues["columns"]

lines = [l.strip() for l in sys.stdin]
lines = [l for l in lines if l and set(l) <= set("#.")]
h = len(rows)
pictures = [tuple(lines[i:i + h]) for i in range(0, len(lines), h)]


def runs(s):
    return [len(list(g)) for c, g in groupby(s) if c == "#"]


def fits(p):
    return (len(p) == h and all(len(r) == len(columns) for r in p)
            and [runs(r) for r in p] == rows and [runs(c) for c in zip(*p)] == columns)


if not pictures or len(set(pictures)) < len(pictures) or not all(map(fits, pictures)):
    sys.exit("WRONG")
print(len(pictures), "picture(s) fit all clues")
