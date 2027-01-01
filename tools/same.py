"""python3 tools/same.py <solver>

Compares solution counts for 1 and 8 threads on 400 random puzzles, most with several solutions."""
import os, random, re, subprocess, sys, tempfile

random.seed(4)
with tempfile.TemporaryDirectory() as d:
    files = [f"{d}/{i:03}" for i in range(400)]
    for f in files:
        n, p = random.randint(17, 22), random.uniform(.4, .5)
        with open(f, "w") as out:
            out.write("\n".join("".join("01"[random.random() < p] for _ in range(n)) for _ in range(n)))

    def counts(threads):
        out = subprocess.run([sys.argv[1], "files", "200", *files], capture_output=True, text=True,
                             check=True, env={**os.environ, "THREADS": threads}).stdout
        return re.findall(r"^(\S+) .*?: (\d+) sol", out, re.M)

    one, many = counts("1"), counts("8")
different = sum(a != b for a, b in zip(one, many))
print(len(one), "puzzles,", sum(int(n) > 1 for _, n in one), "with several solutions,", different, "different counts")
sys.exit(len(one) != 400 or len(many) != 400 or different > 0)
