// Conflict-driven search: every contradiction becomes a clause that prevents its repetition.
// Included once per word type `W`, next to solver.rs. A literal is `cell * 2 + (0 filled, 1 empty)`.

#[derive(Clone, Copy)]
enum Why {
    Guess,
    Clause(u32),
    Line(u8, u8),
}

#[derive(Clone, Copy)]
/// A literal, or a value that is known from the start.
enum Ex {
    T,
    F,
    L(u32),
}

impl std::ops::Not for Ex {
    type Output = Ex;
    fn not(self) -> Ex {
        match self {
            Ex::T => Ex::F,
            Ex::F => Ex::T,
            Ex::L(x) => Ex::L(x ^ 1),
        }
    }
}

/// A rule in the store is [length, lbd, used, literals...]. `lbd` is the number of different guess
/// levels when learned (low is good; 0 = permanent), `used` is a countdown until it may be dropped.
const HEAD: usize = 3;
/// `lbd` of a rule that is gone.
const GONE: u32 = u32::MAX;
/// Housekeeping runs this many times more often in tests, so that small puzzles reach it.
const PACE: u64 = if cfg!(test) { 200 } else { 1 };
/// Watch flag: the rule has two literals, so the watch entry says it all.
const PAIR: u32 = 1 << 31;

struct Learner<'a> {
    odds: Odds,
    odds_buf: Vec<f64>,

    p: &'a Puzzle,
    st: State,
    /// Lines to solve again.
    dirty: [W; 2],
    is: Vec<bool>,
    level: Vec<u32>,
    pos: Vec<u32>,
    why: Vec<Why>,
    trail: Vec<u32>,
    /// Trail length at each guess.
    marks: Vec<usize>,
    head: usize,
    store: Vec<u32>,
    /// Start of each rule in the store.
    rules: Vec<u32>,
    /// The permanent rules contradict each other.
    broken: bool,
    /// Rule to leave out of deductions while it is being shortened.
    skip: u32,
    /// By literal: rules to look at when it becomes false, each with one other literal of the rule.
    watch: Vec<Vec<(u32, u32)>>,
    seen: Vec<bool>,
    act: Vec<f64>,
    inc: f64,
    heap: Vec<u32>,
    slot: Vec<u32>,
    phase: Vec<bool>,
    /// Search style: false = restart often and look for contradictions, true = extend `target`.
    stable: bool,
    /// The longest consistent picture lately: 0 unknown, 1 filled/true, 2 empty/false.
    target: Vec<u8>,
    best: usize,
    luby: [u64; 2],
    left: u64,
    /// Contradiction counts for the next: style switch, forget, clean-up, new phases.
    next: [u64; 4],
    turns: [u64; 4],
    /// Rules from here on in `rules` were not shortened yet.
    fresh_from: usize,
    /// Cells that rule cleanup could not derive.
    dead: Vec<bool>,
    /// Average rule quality, lately and overall.
    quality: [f64; 2],
    /// Contradictions since the last restart.
    since: u32,
    /// Line checks done by this engine.
    work: u64,
    found: Found,
    /// Searches with different numbers make different guesses.
    number: u64,
    /// Learned rules for the other searches, and how many of the shared rules were read.
    gift: Vec<(u64, Vec<u32>)>,
    read: usize,
    /// Causes found before, by cell, while the cell stays known.
    known_causes: Vec<Option<Box<[u32]>>>,
}

/// True if the line has any solution. First half of `solve_line`.
#[inline(always)]
fn feasible(c: &Clue, n: usize, f: W, e: W) -> bool {
    let full = ((1 as W) << n) - 1;
    let free = !f & (full << 1 | 1);
    let open = !e & full;
    let mut at = spread(1, free);
    for j in 0..c.m {
        let x = c.grow[j][..c.steps].iter().fold(open, |x, &g| x & x >> g);
        at = (at & x & (free >> c.k[j])) << 1 << c.k[j];
        if at == 0 {
            return false;
        }
        at = spread(at, free);
    }
    at >> (n + 1) & 1 == 1
}

impl<'a> Learner<'a> {
    /// Starts with the line weights that the probing search found.
    fn start(p: &'a Puzzle, other: &Found, number: u64) -> Learner<'a> {
        let cells = p.w * p.h;
        let n = cells;
        let mut l = Learner {
            odds: Odds {
                says: [vec![0.5; n], vec![0.5; n]],
                stale: [0; 2],
                last: [vec![(0, 0); p.h], vec![(0, 0); p.w]],
                base: [vec![], vec![]],
                queue: vec![],
                until: 0,
            },
            odds_buf: vec![],
            p,
            st: State {
                f: [[0; MAX]; 2],
                e: [[0; MAX]; 2],
                known: 0,
            },
            dirty: [(1 << p.h) - 1, (1 << p.w) - 1],
            is: vec![false; 2 * n],
            level: vec![0; n],
            pos: vec![u32::MAX; n],
            why: vec![Why::Guess; n],
            trail: vec![],
            marks: vec![],
            head: 0,
            store: vec![],
            rules: vec![],
            skip: u32::MAX,
            broken: false,
            stable: false,
            target: vec![],
            best: 0,
            luby: [1, 1],
            left: 0,
            next: [3000, 1000, 2000, 300].map(|x| x / PACE),
            turns: [0; 4],
            fresh_from: 0,
            watch: vec![vec![]; 2 * n],
            seen: vec![false; n],
            act: (0..n)
                .map(|v| (other.heat[0][v / p.w] + other.heat[1][v % p.w]) / other.inc)
                .collect(),
            inc: 1.0,
            heap: vec![],
            slot: vec![u32::MAX; n],
            phase: vec![false; n],
            dead: vec![false; n],
            quality: [0.0; 2],
            since: 0,
            work: 0,
            found: Found {
                race: other.race.clone(),
                ..Found::new(other.limit)
            },
            number,
            gift: vec![],
            read: 0,
            known_causes: vec![None; n],
        };
        for v in 0..n as u32 {
            l.push(v);
        }
        for a in 0..2 {
            for i in 0..[p.h, p.w][a] {
                l.blocks(a, i);
            }
        }
        // Equal scores would make the first guesses follow the numbering, which is a bad order.
        let mut seed = 0x9E3779B97F4A7C15 ^ number;
        for v in 0..l.act.len() {
            l.act[v] += (super::rng(&mut seed) >> 40) as f64 * 1e-9;
            l.up(l.slot[v] as usize);
        }
        l
    }

    /// Store a rule of two or more literals and watch the first two.
    fn file(&mut self, lits: &[u32], lbd: u32) -> u32 {
        let id = self.store.len() as u32;
        self.store.extend([lits.len() as u32, lbd, if lbd <= 2 { 3 } else { 2 }]);
        self.store.extend(lits);
        self.rules.push(id);
        self.watch_rule(id);
        id
    }

    fn watch_rule(&mut self, id: u32) {
        let at = id as usize;
        let flag = if self.store[at] == 2 { PAIR } else { 0 };
        let (x, y) = (self.store[at + HEAD], self.store[at + HEAD + 1]);
        self.watch[x as usize].push((id | flag, y));
        self.watch[y as usize].push((id | flag, x));
    }

    fn lits(&self, id: u32) -> &[u32] {
        let at = id as usize;
        &self.store[at + HEAD..at + HEAD + self.store[at] as usize]
    }

    fn fresh(&mut self) -> u32 {
        let v = self.pos.len() as u32;
        self.is.extend([false; 2]);
        self.level.push(0);
        self.pos.push(u32::MAX);
        self.why.push(Why::Guess);
        self.watch.extend([vec![], vec![]]);
        self.seen.push(false);
        self.act.push(0.0);
        self.slot.push(u32::MAX);
        self.phase.push(false);
        self.dead.push(false);
        self.known_causes.push(None);
        self.push(v);
        v
    }

    /// Add a permanent rule at level 0.
    fn fact(&mut self, lits: &[Ex]) {
        let mut v = vec![];
        for l in lits {
            match l {
                Ex::T => return,
                Ex::F => {}
                Ex::L(x) => {
                    if self.is[*x as usize] { return; }
                    if !self.is[*x as usize ^ 1] { v.push(*x); }
                }
            }
        }
        if v.len() == 1 {
            self.set(v[0], Why::Guess);
        } else {
            // No literal left means that the facts contradict each other.
            if v.is_empty() {
                self.broken = true;
            } else {
                self.file(&v, 0);
            }
        }
    }

    /// Variables "block j starts at p or earlier" and the rules that tie them to the cells of a line.
    fn blocks(&mut self, a: usize, i: usize) {
        let (m, k) = (self.p.clues[a][i].m, self.p.clues[a][i].k);
        let n = [self.p.w, self.p.h][a] as i32;
        let k = |j: i32| k[j as usize] as i32;
        let m = m as i32;
        let used: i32 = (0..m).map(|j| k(j)).sum::<i32>() + m - 1;
        let slack = n - used;
        self.odds.base[a].push(self.pos.len());
        let mut lo = vec![];
        let mut var = vec![];
        let mut at = 0;
        for j in 0..m {
            lo.push(at);
            at += k(j) + 1;
            var.push((0..slack).map(|_| self.fresh()).collect::<Vec<u32>>());
        }
        // starts(j) <= p
        let le = |j: i32, p: i32| -> Ex {
            if j < 0 { return Ex::T; }
            if j >= m { return Ex::F; }
            let d = p - lo[j as usize];
            if d < 0 { Ex::F } else if d >= slack { Ex::T } else { Ex::L(var[j as usize][d as usize] * 2) }
        };
        for j in 0..m {
            for p in lo[j as usize]..lo[j as usize] + slack {
                self.fact(&[!le(j, p), le(j, p + 1)]);
                if j > 0 { self.fact(&[!le(j, p), le(j - 1, p - k(j - 1) - 1)]); }
            }
        }
        for c in 0..n {
            let x = Ex::L(self.cell(a, i, c as usize) as u32 * 2);
            for j in 0..m {
                self.fact(&[!le(j, c), le(j, c - k(j)), x]);
            }
            for j in -1..m {
                let end = if j < 0 { Ex::T } else { le(j, c - k(j)) };
                self.fact(&[!end, le(j + 1, c), !x]);
            }
        }
    }

    fn set(&mut self, lit: u32, why: Why) {
        let v = (lit >> 1) as usize;
        self.is[lit as usize] = true;
        self.level[v] = self.marks.len() as u32;
        self.pos[v] = self.trail.len() as u32;
        self.why[v] = why;
        self.known_causes[v] = None;
        self.trail.push(lit);
        if v >= self.p.w * self.p.h {
            return;
        }
        let (r, c) = (v / self.p.w, v % self.p.w);
        let g = if lit & 1 == 0 {
            &mut self.st.f
        } else {
            &mut self.st.e
        };
        g[0][r] |= 1 << c;
        g[1][c] |= 1 << r;
        self.dirty[0] |= 1 << r;
        self.dirty[1] |= 1 << c;
    }

    fn undo(&mut self, level: usize) {
        if self.marks.len() <= level {
            return;
        }
        let to = self.marks[level];
        self.marks.truncate(level);
        while self.trail.len() > to {
            let lit = self.trail.pop().unwrap();
            let v = (lit >> 1) as usize;
            self.is[lit as usize] = false;
            self.pos[v] = u32::MAX;
            self.phase[v] = lit & 1 == 0;
            self.push(v as u32);
            if v >= self.p.w * self.p.h {
                continue;
            }
            let (r, c) = (v / self.p.w, v % self.p.w);
            let g = if lit & 1 == 0 {
                &mut self.st.f
            } else {
                &mut self.st.e
            };
            g[0][r] &= !(1 << c);
            g[1][c] &= !(1 << r);
        }
        self.head = to;
        self.dirty = [0; 2];
    }

    fn cell(&self, a: usize, i: usize, j: usize) -> usize {
        if a == 0 {
            i * self.p.w + j
        } else {
            j * self.p.w + i
        }
    }

    /// Deduce everything. On contradiction, returns true literals that cannot hold together.
    fn deduce(&mut self) -> Option<Vec<u32>> {
        loop {
            while self.head < self.trail.len() {
                let gone = self.trail[self.head] ^ 1;
                self.head += 1;
                if let Some(r) = self.visit(gone) {
                    return Some(self.lits(r).iter().map(|l| l ^ 1).collect());
                }
            }
            let a = (self.dirty[0] == 0) as usize;
            if self.dirty[a] == 0 {
                return None;
            }
            let i = self.dirty[a].trailing_zeros() as usize;
            self.dirty[a] &= self.dirty[a] - 1;
            let (f, e) = (self.st.f[a][i], self.st.e[a][i]);
            let Some((nf, ne)) = self.p.line(a, i, f, e) else {
                return Some(self.causes(a, i, None));
            };
            for j in bits(nf & !f | ne & !e) {
                let lit = self.cell(a, i, j) as u32 * 2 + (ne >> j & 1) as u32;
                self.set(lit, Why::Line(a as u8, i as u8));
            }
            self.dirty[a] &= !(1 << i);
        }
    }

    /// Look at the rules that watch a literal that just became false. Returns a violated rule.
    fn visit(&mut self, gone: u32) -> Option<u32> {
        let mut ws = std::mem::take(&mut self.watch[gone as usize]);
        self.p.work.set(self.p.work.get() + ws.len() as u64 / 16);
        let (mut keep, mut at, mut bad) = (0, 0, None);
        while at < ws.len() {
            let (r, other) = ws[at];
            at += 1;
            if self.is[other as usize] {
                ws[keep] = (r, other);
                keep += 1;
                continue;
            }
            let mut first = other;
            if r & PAIR == 0 {
                let q = r as usize;
                if self.store[q + 1] == GONE {
                    continue;
                }
                if r == self.skip {
                    ws[keep] = (r, other);
                    keep += 1;
                    continue;
                }
                let n = self.store[q] as usize;
                let lits = &mut self.store[q + HEAD..q + HEAD + n];
                if lits[0] == gone {
                    lits.swap(0, 1);
                }
                first = lits[0];
                if !self.is[first as usize] {
                    if let Some(k) = (2..n).find(|&k| !self.is[lits[k] as usize ^ 1]) {
                        lits.swap(1, k);
                        self.watch[lits[1] as usize].push((r, first));
                        continue;
                    }
                }
            }
            ws[keep] = (r, first);
            keep += 1;
            if self.is[first as usize] {
                continue;
            }
            if self.is[first as usize ^ 1] {
                bad = Some(r & !PAIR);
                break;
            }
            self.set(first, Why::Clause(r & !PAIR));
        }
        ws.copy_within(at.., keep);
        ws.truncate(keep + ws.len() - at);
        self.watch[gone as usize] = ws;
        bad
    }

    /// A small set of known cells in a line that forces `lit`, or that makes the line impossible.
    fn causes(&self, a: usize, i: usize, lit: Option<u32>) -> Vec<u32> {
        let limit = lit.map_or(u32::MAX - 1, |l| self.pos[l as usize >> 1]);
        let (mut f, mut e) = (self.st.f[a][i], self.st.e[a][i]);
        let mut can = [(0u32, 0u32); MAX];
        let mut n = 0;
        for j in bits(f | e) {
            let v = self.cell(a, i, j);
            if self.pos[v] >= limit {
                f &= !(1 << j);
                e &= !(1 << j);
            } else if self.level[v] > 0 {
                // Drop the newest cells first, but keep cells that the analysis already uses.
                can[n] = (self.pos[v] | (!self.seen[v] as u32) << 31, j as u32);
                n += 1;
            }
        }
        if let Some(l) = lit {
            let v = l as usize >> 1;
            let j = if a == 0 { v % self.p.w } else { v / self.p.w };
            // Assume the opposite: the line must become impossible.
            if l & 1 == 0 { e |= 1 << j } else { f |= 1 << j }
        }
        can[..n].sort_unstable_by(|x, y| y.cmp(x));
        let (c, len) = (&self.p.clues[a][i], [self.p.w, self.p.h][a]);
        let mut out = vec![];
        // Try to drop many at once, then fewer.
        let (mut at, mut step) = (0, n.div_ceil(2).max(1));
        while at < n {
            step = step.min(n - at);
            self.p.work.set(self.p.work.get() + 1);
            let m = can[at..at + step].iter().fold(0 as W, |m, x| m | 1 << x.1);
            if !feasible(c, len, f & !m, e & !m) {
                f &= !m;
                e &= !m;
                at += step;
                step *= 2;
            } else if step > 1 {
                step = step.div_ceil(2);
            } else {
                let j = can[at].1 as usize;
                out.push(self.cell(a, i, j) as u32 * 2 + (e >> j & 1) as u32);
                at += 1;
                step = 1;
            }
        }
        out
    }

    fn reason(&mut self, lit: u32) -> Vec<u32> {
        let v = lit as usize >> 1;
        if let Some(c) = &self.known_causes[v] {
            return c.to_vec();
        }
        let c = self.find_reason(lit);
        self.known_causes[v] = Some(c.clone().into());
        c
    }

    fn find_reason(&self, lit: u32) -> Vec<u32> {
        match self.why[lit as usize >> 1] {
            Why::Guess => vec![],
            Why::Clause(r) => self.lits(r).iter().filter(|&&l| l != lit).map(|l| l ^ 1).collect(),
            Why::Line(a, i) => self.causes(a as usize, i as usize, Some(lit)),
        }
    }

    /// True if `lit` follows from cells that are marked `seen`. Marks what it proves on the way.
    fn implied(&mut self, lit: u32, marked: &mut Vec<usize>, dead: &mut Vec<usize>, depth: u32) -> bool {
        if matches!(self.why[lit as usize >> 1], Why::Guess) {
            return false;
        }
        for q in self.reason(lit) {
            let v = q as usize >> 1;
            if self.seen[v] || self.level[v] == 0 {
                continue;
            }
            if depth == 0 || self.dead[v] || !self.implied(q, marked, dead, depth - 1) {
                if !self.dead[v] && depth > 0 {
                    self.dead[v] = true;
                    dead.push(v);
                }
                return false;
            }
            self.seen[v] = true;
            marked.push(v);
        }
        true
    }

    /// A rule was useful: keep it longer, and see if it became better.
    fn touch(&mut self, r: u32) {
        let at = r as usize;
        let old = self.store[at + 1];
        if old == 1 || old == 2 {
            self.store[at + 2] = 3;
        }
        if old > 2 {
            let mut lv: Vec<u32> = self.lits(r).iter().map(|&l| self.level[l as usize >> 1]).collect();
            lv.sort_unstable();
            lv.dedup();
            self.store[at + 1] = old.min(lv.len() as u32).max(1);
            self.store[at + 2] = 2;
        }
    }

    /// Turn a contradiction into a rule and go back to where it first applies.
    fn learn(&mut self, mut now: Vec<u32>) {
        let mut rule = vec![0];
        let mut open = 0;
        let mut at = self.trail.len();
        let here = self.marks.len() as u32;
        let mut marked = vec![];
        loop {
            for q in now {
                let v = q as usize >> 1;
                if !self.seen[v] && self.level[v] > 0 {
                    self.seen[v] = true;
                    marked.push(v);
                    self.bump(v);
                    if self.level[v] == here {
                        open += 1;
                    } else {
                        rule.push(q ^ 1);
                    }
                }
            }
            loop {
                at -= 1;
                if self.seen[self.trail[at] as usize >> 1] {
                    break;
                }
            }
            let lit = self.trail[at];
            open -= 1;
            if open == 0 {
                rule[0] = lit ^ 1;
                break;
            }
            if let Why::Clause(r) = self.why[lit as usize >> 1] {
                self.touch(r);
            }
            now = self.reason(lit);
        }
        // Drop literals that the others already imply, directly or through other cells.
        let mut dead = vec![];
        let mut k = 1;
        while k < rule.len() {
            if self.implied(rule[k] ^ 1, &mut marked, &mut dead, 3) {
                rule.swap_remove(k);
            } else {
                k += 1;
            }
        }
        for v in dead {
            self.dead[v] = false;
        }
        for v in marked {
            self.seen[v] = false;
        }
        self.inc /= if self.stable { 0.95 } else { 0.8 };
        self.add_rule(rule, false);
    }

    /// `rule[0]` is the literal that becomes true after going back; all are false now.
    fn add_rule(&mut self, mut rule: Vec<u32>, keep: bool) {
        let lv = |l: &u32| self.level[*l as usize >> 1];
        if let Some(k) = (1..rule.len()).max_by_key(|&k| lv(&rule[k])) {
            rule.swap(1, k);
        }
        let mut lv: Vec<u32> = rule.iter().map(lv).collect();
        let back = lv.get(1).map_or(0, |&l| l as usize);
        lv.sort_unstable();
        lv.dedup();
        if !keep {
            let x = lv.len() as f64;
            self.quality[0] += (x - self.quality[0]) / 32.0;
            self.quality[1] += (x - self.quality[1]) / (4096.0f64).min(1.0 + self.found.nodes as f64);
        }
        self.undo(back);
        let lit = rule[0];
        if self.found.race.is_some() && !keep && rule.len() <= 8 && (lv.len() <= 2 || rule.len() <= 2) {
            self.gift.push((self.number, rule.clone()));
        }
        if rule.len() > 1 {
            let id = self.file(&rule, if keep { 0 } else { lv.len() as u32 });
            self.set(lit, Why::Clause(id));
        } else {
            self.set(lit, Why::Guess);
        }
    }

    /// Forget three quarters of the rules that were not useful lately. Only at level 0, where no reason is needed.
    fn forget(&mut self) {
        let mut weak = vec![];
        for k in 0..self.rules.len() {
            let at = self.rules[k] as usize;
            let (lbd, used) = (self.store[at + 1], self.store[at + 2]);
            if lbd == GONE {
                continue;
            }
            if self.lits(at as u32).iter().any(|&l| self.is[l as usize]) {
                self.store[at + 1] = GONE;
                continue;
            }
            self.store[at + 2] = used.saturating_sub(1);
            if lbd > 0 && lbd <= 2 && used == 0 {
                self.store[at + 1] = GONE;
                continue;
            }
            if lbd > 2 && used < 2 {
                weak.push((lbd, self.store[at], at));
            }
        }
        weak.sort_unstable();
        for &(_, _, at) in &weak[weak.len() / 4..] {
            self.store[at + 1] = GONE;
        }
        self.pack();
    }

    /// Rebuild the store without the rules that are gone and the literals that are false for good.
    fn pack(&mut self) {
        let (old, rules) = (std::mem::take(&mut self.store), std::mem::take(&mut self.rules));
        self.watch.iter_mut().for_each(Vec::clear);
        let fresh = self.fresh_from;
        for (k, &r) in rules.iter().enumerate() {
            if k == fresh {
                self.fresh_from = self.rules.len();
            }
            let at = r as usize;
            if old[at + 1] == GONE {
                continue;
            }
            let id = self.store.len() as u32;
            self.store.extend([0, old[at + 1], old[at + 2]]);
            self.store.extend(old[at + HEAD..at + HEAD + old[at] as usize].iter().filter(|&&l| !self.is[l as usize ^ 1]));
            self.store[id as usize] = (self.store.len() - id as usize - HEAD) as u32;
            self.rules.push(id);
            self.watch_rule(id);
        }
        if fresh >= rules.len() {
            self.fresh_from = self.rules.len();
        }
    }

    /// At level 0: fix a literal. False if that is impossible.
    fn fix(&mut self, lit: u32) -> bool {
        if self.is[lit as usize] {
            return true;
        }
        if self.is[lit as usize ^ 1] {
            return false;
        }
        self.set(lit, Why::Guess);
        self.deduce().is_none()
    }

    fn assume(&mut self, lit: u32) -> Option<Vec<u32>> {
        self.marks.push(self.trail.len());
        self.set(lit, Why::Guess);
        self.deduce()
    }

    /// Try both values of every open cell with all rules learned so far. False if impossible.
    fn probe_all(&mut self) -> bool {
        let mut fine = vec![false; self.is.len()];
        let mut mark = vec![false; self.is.len()];
        for v in 0..(self.p.w * self.p.h) as u32 {
            if self.found.over() {
                break;
            }
            if self.pos[v as usize] != u32::MAX || fine[v as usize * 2] && fine[v as usize * 2 + 1] {
                continue;
            }
            let mut sure = vec![];
            let from = self.trail.len();
            for lit in [v * 2, v * 2 + 1] {
                if self.assume(lit).is_some() {
                    self.undo(0);
                    if !self.fix(lit ^ 1) {
                        return false;
                    }
                    sure.clear();
                    break;
                }
                for k in from..self.trail.len() {
                    let l = self.trail[k] as usize;
                    fine[l] = true;
                    if lit & 1 == 0 {
                        mark[l] = true;
                    } else if mark[l] {
                        sure.push(l as u32);
                    }
                }
                if lit & 1 == 0 {
                    sure.extend(&self.trail[from..]);
                    self.undo(0);
                    continue;
                }
                // `sure` holds the first branch, then what both have in common.
                self.undo(0);
            }
            let first: Vec<u32> = sure;
            for &l in &first {
                mark[l as usize] = false;
            }
            let mut count = std::collections::HashSet::new();
            for l in first {
                if !count.insert(l) && !self.fix(l) {
                    return false;
                }
            }
        }
        true
    }

    /// Shorten new good rules: assume their literals false one by one, and see which are needed.
    fn shorten(&mut self, max: u64) -> bool {
        let start = self.p.work.get();
        let mut k = self.fresh_from;
        while k < self.rules.len() && self.p.work.get() - start < max {
            let r = self.rules[k];
            k += 1;
            let at = r as usize;
            let lbd = self.store[at + 1];
            if lbd == GONE || lbd == 0 || lbd > 7 || self.store[at] < 3 {
                continue;
            }
            let mut lits = self.lits(r).to_vec();
            if lits.iter().any(|&l| self.is[l as usize]) {
                self.store[at + 1] = GONE;
                continue;
            }
            lits.sort_by(|a, b| self.act[*b as usize >> 1].total_cmp(&self.act[*a as usize >> 1]));
            self.skip = r;
            let mut new = None;
            for &l in &lits {
                if self.is[l as usize] {
                    let mut c = self.roots(vec![l]);
                    c.push(l);
                    new = Some(c);
                    break;
                }
                if self.is[l as usize ^ 1] {
                    continue;
                }
                if let Some(now) = self.assume(l ^ 1) {
                    new = Some(self.roots(now));
                    break;
                }
            }
            let new = new.unwrap_or_else(|| self.marks.iter().map(|&m| self.trail[m] ^ 1).collect());
            self.undo(0);
            self.skip = u32::MAX;
            if new.len() < lits.len() {
                self.store[at + 1] = GONE;
                match new.len() {
                    0 => return false,
                    1 => {
                        if !self.fix(new[0]) {
                            return false;
                        }
                    }
                    n => {
                        let open: Vec<u32> = new.iter().copied().filter(|&l| !self.is[l as usize ^ 1]).collect();
                        if open.len() == new.len() && !new.iter().any(|&l| self.is[l as usize]) {
                            self.file(&new, lbd.min(n as u32 - 1).max(1));
                        }
                    }
                }
            }
        }
        // Do not shorten the results again.
        self.fresh_from = if k >= self.rules.len() { self.rules.len() } else { k };
        true
    }

    /// The guesses, negated, that some true literals follow from.
    fn roots(&mut self, mut now: Vec<u32>) -> Vec<u32> {
        let (mut out, mut marked) = (vec![], vec![]);
        while let Some(q) = now.pop() {
            let v = q as usize >> 1;
            if self.seen[v] || self.level[v] == 0 {
                continue;
            }
            self.seen[v] = true;
            marked.push(v);
            if matches!(self.why[v], Why::Guess) {
                out.push(q ^ 1);
            } else {
                now.extend(self.reason(q));
            }
        }
        for v in marked {
            self.seen[v] = false;
        }
        out
    }

    fn bump(&mut self, v: usize) {
        self.act[v] += self.inc;
        if self.act[v] > 1e100 {
            self.act.iter_mut().for_each(|x| *x *= 1e-100);
            self.inc *= 1e-100;
        }
        if self.slot[v] != u32::MAX {
            self.up(self.slot[v] as usize);
        }
    }

    // Binary heap of cells, most active first.
    fn push(&mut self, v: u32) {
        if self.slot[v as usize] == u32::MAX {
            self.slot[v as usize] = self.heap.len() as u32;
            self.heap.push(v);
            self.up(self.heap.len() - 1);
        }
    }

    fn up(&mut self, mut i: usize) {
        let v = self.heap[i];
        while i > 0 {
            let q = (i - 1) / 2;
            let u = self.heap[q];
            if self.act[u as usize] >= self.act[v as usize] {
                break;
            }
            self.heap[i] = u;
            self.slot[u as usize] = i as u32;
            i = q;
        }
        self.heap[i] = v;
        self.slot[v as usize] = i as u32;
    }

    fn pop(&mut self) -> u32 {
        let top = self.heap.swap_remove(0);
        self.slot[top as usize] = u32::MAX;
        if !self.heap.is_empty() {
            let v = self.heap[0];
            let mut i = 0;
            loop {
                let mut c = 2 * i + 1;
                if c >= self.heap.len() {
                    break;
                }
                if c + 1 < self.heap.len()
                    && self.act[self.heap[c + 1] as usize] > self.act[self.heap[c] as usize]
                {
                    c += 1;
                }
                if self.act[self.heap[c] as usize] <= self.act[v as usize] {
                    break;
                }
                self.heap[i] = self.heap[c];
                self.slot[self.heap[i] as usize] = i as u32;
                i = c;
            }
            self.heap[i] = v;
            self.slot[v as usize] = i as u32;
        }
        top
    }

    /// Search for about `max` line checks. True when there are enough solutions, or no more.
    fn run(&mut self, max: u64) -> bool {
        let start = self.p.work.get();
        if self.broken {
            return true;
        }
        while self.p.work.get() - start < max && !self.found.over() {
            if let Some(now) = self.deduce() {
                self.odds.queue.clear();
                if self.marks.is_empty() {
                    return true;
                }
                self.save_target();
                self.learn(now);
                self.found.nodes += 1;
                self.since += 1;
                self.left = self.left.saturating_sub(1);
            } else if self.trail.len() == self.pos.len() {
                if self.found.add(self.p.rows(&self.st)) || self.marks.is_empty() {
                    return true;
                }
                // Go on without this solution: the guesses cannot all hold again.
                let rule = self.marks.iter().rev().map(|&m| self.trail[m] ^ 1).collect();
                self.add_rule(rule, true);
            } else if self.odds.until == 0 {
                self.dive(if self.number == 0 { 0.0 } else { 0.5 }, &mut { self.number + 1 });
            } else if self.found.nodes < self.odds.until {
                // With every cell known, only start variables are left, and those follow easily.
                let lit = self.surest().unwrap_or_else(|| {
                    let v = self.pos.iter().position(|&x| x == u32::MAX).unwrap();
                    v as u32 * 2 + !self.phase[v] as u32
                });
                self.marks.push(self.trail.len());
                self.set(lit, Why::Guess);
            } else if self.restart_now() {
                self.save_target();
                self.since = 0;
                self.undo(0);
                if !self.upkeep() {
                    return true;
                }
            } else {
                let v = loop {
                    let v = self.pop();
                    if self.pos[v as usize] == u32::MAX {
                        break v as usize;
                    }
                };
                let on = match self.target.get(v) {
                    Some(&t) if self.stable && t > 0 => t == 1,
                    _ => self.phase[v],
                };
                self.marks.push(self.trail.len());
                self.set(v as u32 * 2 + !on as u32, Why::Guess);
            }
        }
        self.work += self.p.work.get() - start;
        false
    }

    fn restart_now(&mut self) -> bool {
        if !self.stable {
            return self.since as u64 > 50 / PACE && self.quality[0] * 0.8 > self.quality[1];
        }
        if self.left > 0 {
            return false;
        }
        let [u, v] = self.luby;
        self.luby = if u & u.wrapping_neg() == v { [u + 1, 1] } else { [u, 2 * v] };
        self.left = 1024 * self.luby[1] / PACE;
        true
    }

    /// Remember the longest trail that has no contradiction.
    fn save_target(&mut self) {
        let n = *self.marks.last().unwrap_or(&0);
        if self.stable && n > self.best {
            self.best = n;
            self.target.clear();
            self.target.resize(self.pos.len(), 0);
            for &l in &self.trail[..n] {
                self.target[l as usize >> 1] = 1 + (l & 1) as u8;
            }
        }
    }

    /// Give short new rules to the other searches and take theirs. False if impossible.
    fn swap_rules(&mut self) -> bool {
        let Some(race) = self.found.race.clone() else {
            return true;
        };
        let new: Vec<_> = {
            let mut all = race.rules.lock().unwrap();
            all.append(&mut self.gift);
            let new = all[self.read..].iter().filter(|r| r.0 != self.number).cloned().collect();
            self.read = all.len();
            new
        };
        for (_, rule) in new {
            let n = self.rules.len();
            self.fact(&rule.into_iter().map(Ex::L).collect::<Vec<_>>());
            // As a learned rule, so that it can be forgotten.
            if let Some(&at) = self.rules.get(n) {
                self.store[at as usize + 1] = 3;
            }
        }
        // Follow the new facts through: `pack` needs that.
        !self.broken && self.deduce().is_none()
    }

    /// Housekeeping between restarts, each part at its own growing interval. False if impossible.
    fn upkeep(&mut self) -> bool {
        if !self.swap_rules() {
            return false;
        }
        let now = self.found.nodes;
        if now >= self.next[0] {
            self.turns[0] += 1;
            self.next[0] = now + 3000 * self.turns[0].min(20) / PACE;
            self.stable = !self.stable;
            self.left = 1024 / PACE;
            self.luby = [1, 1];
        }
        if now >= self.next[1] {
            self.turns[1] += 1;
            self.next[1] = now + (1000 + 300 * self.turns[1].min(60)) / PACE;
            if !self.shorten(50_000) {
                return false;
            }
            self.forget();
        }
        if now >= self.next[2] {
            self.turns[2] += 1;
            self.next[2] = now + 5000 * self.turns[2] / PACE;
            if !self.probe_all() {
                return false;
            }
        }
        if now >= self.next[3] {
            self.turns[3] += 1;
            self.next[3] = now + 200 * self.turns[3] / PACE;
            self.best = 0;
            // Take the best picture so far with a few changes. Then try new odds.
            let mut seed = (now | 1) ^ self.number << 32;
            for (v, &t) in self.target.iter().enumerate() {
                let on = if t > 0 { t == 1 } else { self.phase[v] };
                self.phase[v] = on ^ (super::rng(&mut seed) >> 60 == 0);
            }
            self.target.clear();
            self.dive(0.5, &mut seed);
        }
        true
    }
}

