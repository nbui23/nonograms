// Included once per word type `W`: a whole line lives in one machine word.
/// Longest line. The word also needs one trailing gap cell and one end position.
pub const MAX: usize = W::BITS as usize - 2;
const MAXK: usize = MAX / 2 + 1;

/// Shifts that cover any block length: ceil(log2(MAX)).
const STEPS: usize = W::BITS.trailing_zeros() as usize;

#[derive(Clone)]
pub struct Clue {
    m: usize,
    k: [u32; MAXK],
    /// Shifts that grow a run of 1 into a run of k. Unused steps are zero, so there is no branch.
    grow: [[u32; STEPS]; MAXK],
    /// Steps that the longest block needs.
    steps: usize,
}

impl Clue {
    pub fn new(ks: &[u32]) -> Clue {
        let mut c = Clue {
            m: ks.len(),
            k: [0; MAXK],
            grow: [[0; STEPS]; MAXK],
            steps: 0,
        };
        for (j, &k) in ks.iter().enumerate() {
            c.k[j] = k;
            c.steps = c.steps.max(k.next_power_of_two().trailing_zeros() as usize);
            let mut have = 1;
            for g in &mut c.grow[j] {
                *g = have.min(k - have);
                have += *g;
            }
        }
        c
    }
}

pub struct Puzzle {
    w: usize,
    h: usize,
    /// Rows, then columns.
    clues: [Vec<Clue>; 2],
    /// Line checks so far: the unit in which the two engines share time.
    work: std::cell::Cell<u64>,
    /// The line (axis, index) of the last contradiction.
    bad: std::cell::Cell<(usize, usize)>,
    /// Solved lines, `1 << MEMO` slots per line: `[!f, e, new f, new e]`.
    /// All zeros is an empty slot, because `f` never has every bit set.
    memo: Vec<std::cell::Cell<[W; 4]>>,
}

const MEMO: u32 = 8;

/// Line checks before other cores join in.
const RACE: u64 = if cfg!(test) { 5 } else { 30_000 };

/// Line checks before the learning engine gets its first turn.
const HANDOVER: u64 = if cfg!(test) { 9 } else { 500_000 };

/// Known cells, stored twice: `f[0]`/`e[0]` by row, `f[1]`/`e[1]` by column.
#[derive(Clone, Copy)]
struct State {
    f: [[W; MAX]; 2],
    e: [[W; MAX]; 2],
    known: u32,
}

/// Last probe of one cell: the lines it looked at, and its value as a branching cell.
#[derive(Clone, Copy)]
struct Probe {
    seen: [W; 2],
    score: u64,
}

/// Extend every position in `s` upward through the runs of ones in `free` (carry trick).
#[inline(always)]
fn spread(s: W, free: W) -> W {
    ((s & free).wrapping_add(free) ^ free) | s
}

/// Exact line solve. Returns all forced (filled, empty) cells, or None if the line is impossible.
#[inline(always)]
pub fn solve_line(c: &Clue, n: usize, f: W, e: W) -> Option<(W, W)> {
    let m = c.m;
    let full = ((1 as W) << n) - 1;
    // Every block takes one trailing gap, so the line gets one extra empty cell at n.
    let free = !f & (full << 1 | 1);
    let open = !e & full;
    // p[j]: prefix lengths that can hold exactly the first j blocks, last cell empty.
    let mut p = [0 as W; MAXK + 1];
    // fit[j]: starts where block j covers no empty cell.
    let mut fit = [0 as W; MAXK];
    let mut at = spread(1, free);
    p[0] = at;
    for j in 0..m {
        let k = c.k[j];
        let x = c.grow[j].iter().fold(open, |x, &g| x & x >> g);
        fit[j] = x;
        at = spread((at & x & (free >> k)) << 1 << k, free);
        p[j + 1] = at;
    }
    if at >> (n + 1) & 1 == 0 {
        return None;
    }
    // s: suffix starts that can hold the blocks after j, first cell empty (or the line end).
    // Going down, a step enters the cell instead of leaving it, hence the shift by one.
    let rfree = free.reverse_bits() >> 1;
    let down = |s: W| spread(s.reverse_bits(), rfree).reverse_bits();
    let mut s = down((1 as W) << n);
    let mut can_empty = at >> 1 & s;
    let mut can_fill = 0;
    for j in (0..m).rev() {
        let v = fit[j] & (s >> c.k[j]);
        can_fill |= c.grow[j].iter().fold(v & p[j], |x, &g| x | x << g);
        s = down(v >> 1 & free);
        can_empty |= p[j] >> 1 & s;
    }
    Some((full & !can_empty, full & !can_fill))
}

#[inline(always)]
fn bits(mut x: W) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if x == 0 {
            return None;
        }
        let i = x.trailing_zeros() as usize;
        x &= x - 1;
        Some(i)
    })
}

impl Puzzle {
    pub fn new(rows: &[Vec<u32>], cols: &[Vec<u32>]) -> Result<Puzzle, String> {
        let (h, w) = (rows.len(), cols.len());
        if !(1..=MAX).contains(&w) || !(1..=MAX).contains(&h) {
            return Err(format!("size {w}x{h} is outside 1..={MAX}"));
        }
        for (lines, n) in [(rows, w), (cols, h)] {
            for l in lines {
                let need = l.iter().map(|&k| k as u64 + 1).sum::<u64>();
                if l.contains(&0) || need > n as u64 + 1 {
                    return Err(format!("clue {l:?} does not fit in {n} cells"));
                }
            }
        }
        let mk = |ls: &[Vec<u32>]| ls.iter().map(|l| Clue::new(l)).collect();
        Ok(Puzzle::with(w, h, [mk(rows), mk(cols)]))
    }

    fn with(w: usize, h: usize, clues: [Vec<Clue>; 2]) -> Puzzle {
        Puzzle {
            w,
            h,
            clues,
            bad: Default::default(),
            work: Default::default(),
            memo: vec![Default::default(); (w + h) << MEMO],
        }
    }

    /// `solve_line` on line `i` of axis `a`, through the memo.
    #[inline(always)]
    fn line(&self, a: usize, i: usize, f: W, e: W) -> Option<(W, W)> {
        self.work.set(self.work.get() + 1);
        let hash = (f as u64 ^ (e as u64).rotate_left(32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let slot = &self.memo[(i + a * self.h) << MEMO | (hash >> (64 - MEMO)) as usize];
        let mut hit = slot.get();
        if hit[0] != !f || hit[1] != e {
            // Impossible lines are stored as "every cell is both".
            let len = [self.w, self.h][a];
            let (nf, ne) = solve_line(&self.clues[a][i], len, f, e).unwrap_or((W::MAX, W::MAX));
            hit = [!f, e, nf, ne];
            slot.set(hit);
        }
        let [_, _, nf, ne] = hit;
        (nf & ne == 0).then_some((nf, ne))
    }

    /// Line-solve dirty lines until nothing changes. False on contradiction.
    /// Adds every line it looks at to `seen`.
    fn propagate(&self, st: &mut State, mut dirty: [W; 2], seen: &mut [W; 2]) -> bool {
        let mut a = (dirty[0] == 0) as usize;
        while dirty[a] != 0 {
            let b = 1 - a;
            seen[a] |= dirty[a];
            for i in bits(std::mem::take(&mut dirty[a])) {
                let (f, e) = (st.f[a][i], st.e[a][i]);
                let Some((nf, ne)) = self.line(a, i, f, e) else {
                    self.bad.set((a, i));
                    return false;
                };
                let (df, de) = (nf & !f, ne & !e);
                if df | de == 0 {
                    continue;
                }
                st.f[a][i] = nf;
                st.e[a][i] = ne;
                st.known += (df | de).count_ones();
                dirty[b] |= df | de;
                for j in bits(df | de) {
                    st.f[b][j] |= (df >> j & 1) << i;
                    st.e[b][j] |= (de >> j & 1) << i;
                }
            }
            a = b;
        }
        true
    }

    fn rows(&self, st: &State) -> Vec<u128> {
        st.f[0][..self.h].iter().map(|&x| x as u128).collect()
    }

    fn assign(&self, st: &mut State, r: usize, c: usize, fill: bool, seen: &mut [W; 2]) -> bool {
        let g = if fill { &mut st.f } else { &mut st.e };
        g[0][r] |= 1 << c;
        g[1][c] |= 1 << r;
        st.known += 1;
        self.propagate(st, [1 << r, 1 << c], seen)
    }

    /// Lines on which two states differ.
    fn diff(&self, x: &State, y: &State) -> [W; 2] {
        [0, 1].map(|a| {
            (0..[self.h, self.w][a]).fold(0, |d, i| {
                d | ((x.f[a][i] != y.f[a][i] || x.e[a][i] != y.e[a][i]) as W) << i
            })
        })
    }

    /// Overwrite `st`. Returns the lines that changed.
    fn replace(&self, st: &mut State, new: &State) -> [W; 2] {
        let d = self.diff(st, new);
        *st = *new;
        d
    }

    /// Unknown cells with at least two known neighbors in row `r`. Borders count as known.
    fn cornered(&self, st: &State, r: usize) -> W {
        let full = ((1 as W) << self.w) - 1;
        let known = |r: usize| if r < self.h { st.f[0][r] | st.e[0][r] } else { full };
        let k = known(r);
        let (up, down) = (known(r.wrapping_sub(1)), known(r + 1));
        let (left, right) = (k << 1 | 1, k >> 1 | (1 as W) << (self.w - 1));
        full & !k & (up & down | left & right | (up | down) & (left | right))
    }

    /// Collect solutions into `out` until it holds enough. False when it has enough,
    /// or when the node budget ran out.
    /// `probes` holds the last probe of each cell; `stale` is the lines that changed since then.
    fn search<'a>(
        &'a self,
        mut st: State,
        mut probes: Vec<Probe>,
        mut stale: [W; 2],
        out: &mut Found,
        learner: &mut Option<Learner<'a>>,
    ) -> bool {
        if out.budget == 0 || out.done || out.over() {
            return false;
        }
        if out.race.is_none() && self.work.get() >= RACE && Race::cores() > 1 {
            self.race(out);
        }
        if self.work.get() >= out.pause {
            // Not an easy one. The learning engine is better at those, so it gets ten times the work.
            // This search goes on too, because a few puzzles suit it better.
            let learner = learner.get_or_insert_with(|| Learner::start(self, out, 0));
            let mine = self.work.get() - learner.work;
            if learner.run((mine * 10).saturating_sub(learner.work)) {
                out.sols = std::mem::take(&mut learner.found.sols);
                out.done = true;
                return false;
            }
            out.pause = self.work.get() + self.work.get() / 2;
        }
        out.budget -= 1;
        out.nodes += 1;
        if out.nodes % 8 == 0 {
            out.hot = [0; 128];
        }
        let total = (self.w * self.h) as u32;
        let full = ((1 as W) << self.w) - 1;
        let start = st.known;
        let mut done = [0 as W; MAX];
        // Probe both values of unknown cells, the most promising cells first: cells that gave a
        // contradiction lately, then cells in a corner of the known area, then the rest.
        // Easy puzzles skip the rest when they can; it pays off only in long searches.
        for stage in 0..3 {
            if stage == 2 && out.nodes < 100 && st.known > start {
                break;
            }
            for r in 0..self.h {
                let mut todo = match stage {
                    0 => out.hot[r] as W,
                    1 => self.cornered(&st, r),
                    _ => full,
                };
                todo &= full & !(st.f[0][r] | st.e[0][r] | done[r]);
                while todo != 0 {
                    let c = todo.trailing_zeros() as usize;
                    todo &= todo - 1;
                    let pr = &mut probes[r * self.w + c];
                    // A probe whose lines did not change gives the same answer again, so skip it.
                    if pr.seen[0] & stale[0] | pr.seen[1] & stale[1] == 0 {
                        continue;
                    }
                    done[r] |= 1 << c;
                    out.probes += 1;
                    let mut kid = [st, st];
                    let mut seen = [[0 as W; 2]; 2];
                    let mut ok = [false; 2];
                    let mut bad = [None; 2];
                    for v in [1, 0] {
                        ok[v] = self.assign(&mut kid[v], r, c, v == 1, &mut seen[v]);
                        if !ok[v] {
                            bad[v] = Some(self.bad.get());
                        } else if kid[v].known == total {
                            // This branch is done: keep its only solution, then go on without it.
                            if out.add(self.rows(&kid[v])) {
                                return false;
                            }
                            ok[v] = false;
                        }
                    }
                    for (a, i) in bad.into_iter().flatten() {
                        out.bump(a, i);
                        out.hot[r] |= 1 << c;
                    }
                    pr.seen = [0, 1].map(|a| seen[0][a] | seen[1][a]);
                    let d = match ok {
                        [false, false] => return true,
                        [false, true] => self.replace(&mut st, &kid[1]),
                        [true, false] => self.replace(&mut st, &kid[0]),
                        [true, true] => {
                            pr.score = score(kid[1].known - st.known, kid[0].known - st.known);
                            // Cells that agree in both branches are forced.
                            // Only lines that both branches looked at can have any.
                            let mut d = [0 as W; 2];
                            for a in 0..2 {
                                for i in bits(seen[0][a] & seen[1][a]) {
                                    let f = kid[0].f[a][i] & kid[1].f[a][i];
                                    let e = kid[0].e[a][i] & kid[1].e[a][i];
                                    let new = (f & !st.f[a][i]) | (e & !st.e[a][i]);
                                    st.f[a][i] = f;
                                    st.e[a][i] = e;
                                    d[a] |= ((new != 0) as W) << i;
                                    st.known += if a == 0 { new.count_ones() } else { 0 };
                                }
                            }
                            if d[0] == 0 {
                                continue;
                            }
                            let merged = st;
                            if !self.propagate(&mut st, d, &mut [0; 2]) {
                                return true;
                            }
                            let more = self.diff(&st, &merged);
                            [d[0] | more[0], d[1] | more[1]]
                        }
                    };
                    stale = [stale[0] | d[0], stale[1] | d[1]];
                    todo &= !(st.f[0][r] | st.e[0][r]);
                }
            }
        }
        if st.known == total {
            return !out.add(self.rows(&st));
        }
        // Branch on the cell that decides most, on lines that often contradict.
        let mut best = (-1.0, 0, 0);
        for r in 0..self.h {
            for c in bits(full & !(st.f[0][r] | st.e[0][r])) {
                let heat = out.heat[0][r] + out.heat[1][c] + out.inc;
                let value = probes[r * self.w + c].score as f64 * heat;
                if value > best.0 {
                    best = (value, r, c);
                }
            }
        }
        let (_, r, c) = best;
        let mut kids = [st, st];
        let ok = [0, 1].map(|v| self.assign(&mut kids[v], r, c, v == 1, &mut [0; 2]));
        let first = (kids[1].known > kids[0].known) as usize;
        [first, 1 - first]
            .into_iter()
            .all(|v| !ok[v] || self.search(kids[v], probes.clone(), self.diff(&kids[v], &st), out, learner))
    }

    /// Start learning engines with different guesses on the other cores.
    fn race(&self, out: &mut Found) {
        let race = Arc::new(Race::default());
        for x in &out.sols {
            race.add(x, out.limit);
        }
        out.race = Some(race.clone());
        for number in 1..Race::cores() as u64 {
            let race = race.clone();
            let found = Found {
                race: out.race.clone(),
                heat: out.heat,
                inc: out.inc,
                ..Found::new(out.limit)
            };
            let clues = self.clues.clone();
            let (w, h) = (self.w, self.h);
            std::thread::spawn(move || {
                let p = Puzzle::with(w, h, clues);
                let mut l = Learner::start(&p, &found, number);
                if l.run(u64::MAX) {
                    race.over.store(true, super::Relaxed);
                }
            });
        }
    }

    /// The learning engine alone, for tests.
    #[cfg(test)]
    pub fn solve_by_learning(&self, limit: usize) -> Found {
        let mut l = Learner::start(self, &Found::new(limit), 0);
        assert!(l.run(u64::MAX));
        l.found
    }

    pub fn solve(&self, limit: usize) -> Found {
        let mut st = State {
            f: [[0; MAX]; 2],
            e: [[0; MAX]; 2],
            known: 0,
        };
        let mut out = Found::new(limit);
        let all = [(1 << self.h) - 1, (1 << self.w) - 1];
        if self.propagate(&mut st, all, &mut [0; 2]) {
            // Bad early guesses can cost minutes, so restart with a budget that doubles each time.
            // The line weights carry over, so the next run starts at the hard part.
            let mut learner = None;
            let mut budget = 8000;
            out.pause = self.work.get() + HANDOVER;
            loop {
                out.budget = budget;
                let probes = vec![Probe { seen: all, score: 0 }; self.w * self.h];
                if self.search(st, probes, all, &mut out, &mut learner) || out.done || out.over() || out.sols.len() >= limit
                {
                    break;
                }
                out.sols.clear();
                budget *= 2;
            }
        }
        if let Some(race) = &out.race {
            race.over.store(true, super::Relaxed);
            out.sols = race.pool.lock().unwrap().iter().take(limit).cloned().collect();
        }
        out
    }
}

/// Value of a branching cell, from the cells learned by each branch.
fn score(a: u32, b: u32) -> u64 {
    let (lo, hi) = (a.min(b) as u64 + 1, a.max(b) as u64 + 1);
    lo * lo * hi
}
