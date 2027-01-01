// Small solver behind the animations. Cells are chances of "filled": 0, 1, or something between.

/** Sum over all placements of the blocks: weight with each cell filled, and with it empty. */
function weigh(clue, p) {
  const n = p.length, K = clue.length, q = [...p, 0], f = Array(n + 1).fill(0), e = Array(n + 1).fill(0);
  const table = () => Array.from({ length: K + 1 }, () => Array(n + 2).fill(0));
  const block = (j, i) => { // block j at cell i, with one empty cell after it
    const end = i + clue[j];
    if (end > n) return 0;
    let w = 1 - q[end];
    for (let x = i; x < end; x++) w *= q[x];
    return w;
  };
  const fw = table(), bw = table();
  fw[0][0] = bw[K][n + 1] = 1;
  for (let i = 0; i <= n; i++) for (let j = 0; j <= K; j++) {
    fw[j][i + 1] += fw[j][i] * (1 - q[i]);
    if (j < K && i + clue[j] <= n) fw[j + 1][i + clue[j] + 1] += fw[j][i] * block(j, i);
  }
  for (let i = n; i >= 0; i--) for (let j = 0; j <= K; j++) {
    bw[j][i] = bw[j][i + 1] * (1 - q[i]);
    if (j < K && i + clue[j] <= n) bw[j][i] += block(j, i) * bw[j + 1][i + clue[j] + 1];
  }
  for (let i = 0; i <= n; i++) for (let j = 0; j <= K; j++) {
    e[i] += fw[j][i] * (1 - q[i]) * bw[j][i + 1];
    if (j === K || i + clue[j] > n) continue;
    const w = fw[j][i] * block(j, i) * bw[j + 1][i + clue[j] + 1];
    for (let x = i; x < i + clue[j]; x++) f[x] += w;
    e[i + clue[j]] += w;
  }
  return { f: f.slice(0, n), e: e.slice(0, n), total: bw[0][0] };
}

const runs = s => s.join("").split("0").filter(Boolean).map(x => x.length);
const cluesOf = pic => [pic.map(runs), pic[0].map((_, c) => runs(pic.map(r => r[c])))];
const getLine = (g, a, i) => a ? g.map(r => r[i]) : g[i];

/** Line solving until nothing changes. `steps` lists the lines that gave new cells; `bad` is an impossible line. */
function logic(clues, grid) {
  const g = grid.map(r => [...r]), steps = [];
  for (let again = true; again;) {
    again = false;
    for (const a of [0, 1]) for (let i = 0; i < clues[a].length; i++) {
      const old = getLine(g, a, i), w = weigh(clues[a][i], old.map(x => x === 0 || x === 1 ? x : .5)), cells = [];
      if (!w.total) return { g, steps, bad: [a, i] };
      old.forEach((v, x) => {
        if (v === 0 || v === 1 || (w.f[x] && w.e[x])) return;
        const [r, c] = a ? [x, i] : [i, x];
        cells.push([r, c, g[r][c] = w.f[x] ? 1 : 0]);
      });
      if (cells.length) { steps.push({ a, i, cells }); again = true; }
    }
  }
  return { g, steps, bad: null };
}

/** Belief propagation: each line rates its cells, given what the crossing lines think. One grid per round. */
function odds(clues, rounds) {
  const h = clues[0].length, w = clues[1].length, clamp = x => Math.min(.99, Math.max(.01, x));
  const blank = () => Array.from({ length: h }, () => Array(w).fill(.5));
  const say = [blank(), blank()], out = [blank()];
  for (let t = 0; t < rounds; t++) {
    for (const a of [0, 1]) clues[a].forEach((clue, i) => {
      const p = getLine(say[1 - a], a, i), m = weigh(clue, p);
      p.forEach((x, k) => {
        const yes = m.f[k] / x, no = m.e[k] / (1 - x), [r, c] = a ? [k, i] : [i, k];
        say[a][r][c] = clamp((say[a][r][c] + yes / (yes + no)) / 2);
      });
    });
    out.push(say[0].map((row, r) => row.map((x, c) => {
      const y = say[1][r][c];
      return x * y / (x * y + (1 - x) * (1 - y));
    })));
  }
  return out;
}

if (typeof module !== "undefined") module.exports = { weigh, cluesOf, logic, odds };
