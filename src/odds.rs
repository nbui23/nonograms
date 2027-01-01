/// Changes below this do not count.
const EPS: f64 = 0.01;

/// Loopy belief propagation. Every line works out how likely each of its cells is to be filled, over
/// all placements of its blocks, given what the crossing lines think. That repeats until it settles.
/// The result is only a guess, but on hard puzzles it is a very good one.
struct Odds {
    /// By direction: what each cell's line says about it, as the chance of "filled".
    says: [Vec<f64>; 2],
    /// Lines to work out again.
    stale: [W; 2],
    /// The known cells of each line when it was last worked out.
    last: [Vec<(W, W)>; 2],
    /// First start variable of each line.
    base: [Vec<usize>; 2],
    /// Likely cells, the surest one last.
    queue: Vec<u32>,
    /// Contradiction count at which to stop using the odds to guess.
    until: u64,
}

impl Learner<'_> {
    /// Start over from random opinions (`noise` 0: from "no idea"), and let the odds lead for a while.
    fn dive(&mut self, noise: f64, seed: &mut u64) {
        for x in self.odds.says.iter_mut().flatten() {
            *x = 0.5 + noise * ((super::rng(seed) >> 40) as f64 / (1 << 24) as f64 - 0.5);
        }
        self.odds.stale = [(1 << self.p.h) - 1, (1 << self.p.w) - 1];
        self.odds.queue.clear();
        self.settle(100);
        self.odds.until = self.found.nodes + 30;
    }

    /// Work out stale lines until nothing changes much, in at most `rounds` rounds.
    fn settle(&mut self, rounds: usize) {
        for a in 0..2 {
            for i in 0..[self.p.h, self.p.w][a] {
                let now = (self.st.f[a][i], self.st.e[a][i]);
                if self.odds.last[a][i] != now {
                    self.odds.last[a][i] = now;
                    self.odds.stale[a] |= 1 << i;
                }
            }
        }
        for _ in 0..rounds {
            for a in 0..2 {
                for i in bits(std::mem::take(&mut self.odds.stale[a])) {
                    self.weigh(a, i);
                }
            }
            if self.odds.stale == [0; 2] {
                break;
            }
        }
    }

    /// Work out one line: sum the chances of all placements, from the left (`fw`) and the right (`bw`).
    fn weigh(&mut self, a: usize, i: usize) {
        let n = [self.p.w, self.p.h][a];
        let c = &self.p.clues[a][i];
        let m = c.m;
        self.p.work.set(self.p.work.get() + 1 + (n * m) as u64 / 32);
        let slack = n + 1 - c.k[..m].iter().map(|&k| k as usize + 1).sum::<usize>();
        // Chance of "filled" for each cell, then one empty cell after the end.
        let mut p = [0.0; MAX + 1];
        for (x, p) in p[..n].iter_mut().enumerate() {
            let v = self.cell(a, i, x);
            *p = if self.is[v * 2] {
                1.0
            } else if self.is[v * 2 + 1] {
                0.0
            } else {
                self.odds.says[1 - a][v].clamp(0.002, 0.998)
            };
        }
        // Everything is indexed by block and by how far it is shifted from its leftmost place.
        // fw[j][d]: the blocks before j end somewhere before place d of block j.
        // own[j][d]: block j is at place d, with an empty cell after it.
        let wide = slack + 1;
        let size = (m + 1) * wide;
        let mut buf = std::mem::take(&mut self.odds_buf);
        // Old numbers can stay: only places that were written in this call are read.
        if buf.len() < 3 * size {
            buf.resize(3 * size, 0.0);
        }
        let (fw, rest) = buf.split_at_mut(size);
        let (bw, own) = rest.split_at_mut(size);
        let own = &mut own[..size];
        // First the chance that all k cells of the block are filled: a product of runs of 1, 2, 4...
        let longest = c.k[..m].iter().max().map_or(0, |&k| k as usize);
        let mut run = p;
        let mut len = 1;
        own.fill(1.0);
        let mut lo = [0; MAXK + 1];
        for j in 0..m {
            lo[j + 1] = lo[j] + c.k[j] as usize + 1;
        }
        while len <= longest {
            for j in 0..m {
                let k = c.k[j] as usize;
                if k & len != 0 {
                    // The longer runs of this block come after the shorter ones.
                    let from = lo[j] + (k & (len - 1));
                    for (x, r) in own[j * wide..][..wide].iter_mut().zip(&run[from..]) {
                        *x *= r;
                    }
                }
            }
            for x in 0..(n + 1).saturating_sub(len) {
                run[x] *= run[x + len];
            }
            len *= 2;
        }
        for j in 0..m {
            let gaps = &p[lo[j] + c.k[j] as usize..];
            for (x, gap) in own[j * wide..][..wide].iter_mut().zip(gaps) {
                *x *= 1.0 - gap;
            }
        }
        // Block j can only be at places from[j]..=to[j]: known cells rule out the others.
        let mut from = [0; MAXK + 1];
        let mut to = [slack; MAXK + 1];
        for j in 0..m {
            let mut d = if j > 0 { from[j - 1] } else { 0 };
            while d < slack && own[j * wide + d] == 0.0 {
                d += 1;
            }
            from[j] = d;
        }
        for j in (0..m).rev() {
            let mut d = to[j + 1];
            while d > from[j] && own[j * wide + d] == 0.0 {
                d -= 1;
            }
            to[j] = d;
        }
        // Going one place further leaves one cell empty. Or block j - 1 is right before.
        let mut sum = 1.0;
        for d in 0..=to[0] {
            fw[d] = sum;
            sum *= 1.0 - p[d];
        }
        for j in 1..=m {
            sum = 0.0;
            for d in from[j - 1]..=to[j] {
                sum += if d <= to[j - 1] { fw[(j - 1) * wide + d] * own[(j - 1) * wide + d] } else { 0.0 };
                fw[j * wide + d] = sum;
                sum *= 1.0 - p[(lo[j] + d).min(n)];
            }
        }
        sum = 1.0;
        for d in (if m > 0 { from[m - 1] } else { 0 }..=slack).rev() {
            bw[m * wide + d] = sum;
            sum *= 1.0 - p[(lo[m] + d).wrapping_sub(1).min(n)];
        }
        for j in (0..m).rev() {
            sum = 0.0;
            for d in (if j > 0 { from[j - 1] } else { 0 }..=to[j]).rev() {
                sum *= 1.0 - p[lo[j] + d];
                if d >= from[j] {
                    sum += own[j * wide + d] * bw[(j + 1) * wide + d];
                }
                bw[j * wide + d] = sum;
            }
        }
        let all = bw[0];
        if all > 0.0 {
            let scale = 1.0 / all;
            // The change from one cell to the next in the chance of "filled".
            let mut on = [0.0; MAX + 2];
            for j in 0..m {
                let k = c.k[j] as usize;
                let mut sum = 0.0;
                for d in from[j]..=to[j] {
                    let q = fw[j * wide + d] * own[j * wide + d] * bw[(j + 1) * wide + d] * scale;
                    on[lo[j] + d] += q;
                    on[lo[j] + d + k] -= q;
                    sum += q;
                    if d < slack {
                        self.phase[self.odds.base[a][i] + j * slack + d] = sum > 0.5;
                    }
                }
            }
            let mut sum: f64 = 0.0;
            for x in 0..n {
                sum += on[x];
                let v = self.cell(a, i, x);
                if self.pos[v] != u32::MAX {
                    continue;
                }
                // Take out what the crossing line said, so that it does not hear its own opinion.
                let (yes, no) = (sum.max(0.0) * (1.0 - p[x]), (1.0 - sum).max(0.0) * p[x]);
                let old = self.odds.says[a][v];
                let new = 0.5 * old + 0.5 * yes / (yes + no);
                if (new - old).abs() > EPS {
                    self.odds.stale[1 - a] |= 1 << x;
                    self.odds.stale[a] |= 1 << i;
                }
                self.odds.says[a][v] = new;
                self.phase[v] = self.odds.says[0][v] + self.odds.says[1][v] > 1.0;
            }
        }
        self.odds_buf = buf;
    }

    /// Log odds that a cell is filled.
    fn surety(&self, v: usize) -> f64 {
        let [x, y] = [0, 1].map(|a| self.odds.says[a][v].clamp(1e-9, 1.0 - 1e-9));
        (x * y / ((1.0 - x) * (1.0 - y))).ln()
    }

    /// The surest open cell, as a literal.
    fn surest(&mut self) -> Option<u32> {
        loop {
            while let Some(lit) = self.odds.queue.pop() {
                if self.pos[lit as usize >> 1] == u32::MAX {
                    return Some(lit);
                }
            }
            self.settle(5);
            // A filled cell settles more of its lines than an empty one, so it goes first.
            let mut all: Vec<(f64, u32)> = (0..self.p.w * self.p.h)
                .filter(|&v| self.pos[v] == u32::MAX)
                .map(|v| (self.surety(v), v as u32))
                .map(|(s, v)| if s > 0.0 { (s, v * 2) } else { (-s * 0.2, v * 2 + 1) })
                .collect();
            let order = |x: &(f64, u32), y: &(f64, u32)| y.0.total_cmp(&x.0);
            if all.len() > 8 {
                all.select_nth_unstable_by(8, order);
                all.truncate(8);
            }
            all.sort_unstable_by(order);
            let first = all.first()?.0;
            // Below odds of 100 to 1 (4.6), guess one cell at a time.
            all.retain(|x| x.0 >= first.min(4.6));
            self.odds.queue.extend(all.iter().rev().map(|x| x.1));
        }
    }
}
