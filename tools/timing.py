"""python3 tools/timing.py <solver> <max_solutions> <threads,threads,...> <puzzle.non>...

Solves the puzzles one at a time and prints the total and the worst wall time for each thread count."""
import os, re, subprocess, sys

solver, limit, threads, *files = sys.argv[1:]
for t in threads.split(","):
    out = subprocess.run([solver, "files", limit, *files], capture_output=True, text=True,
                         check=True, env={**os.environ, "THREADS": t}).stdout
    found = [(float(ms), name) for name, n, ms in
             re.findall(r"^(\S+) .*?: (\d+) sol.*?, ([\d.]+) ms", out, re.M) if int(n)]
    worst = max(found, default=(0, "-"))
    print(f"{t} thread(s): {len(found)}/{len(files)} solved, "
          f"total {sum(ms for ms, _ in found) / 1e3:.2f} s, worst {worst[0]:.0f} ms ({worst[1]})", flush=True)
