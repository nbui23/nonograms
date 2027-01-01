//! Black-and-white nonogram solver. `solver.rs`: bit-parallel line solving, probing, backtracking.
//! `learn.rs`: a second engine for hard puzzles that learns a rule from every contradiction.
//! `odds.rs`: first guesses for that engine, from belief propagation.
//! Hard puzzles use all cores. Set the environment variable `THREADS` to use fewer.
//! `nonograms [max_solutions] < puzzle.non`
//! `nonograms bench [count] [size] [seed]`      random puzzles, first solution
//! `nonograms files <max_solutions> <file>...`  `.non` files or 0/1 grids
use std::collections::BTreeSet;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

mod w32 {
    use super::{Arc, Found, Race};
    type W = u32;
    include!("solver.rs");
    include!("learn.rs");
    include!("odds.rs");
}
mod w64 {
    use super::{Arc, Found, Race};
    type W = u64;
    include!("solver.rs");
    include!("learn.rs");
    include!("odds.rs");
}
mod w128 {
    use super::{Arc, Found, Race};
    type W = u128;
    include!("solver.rs");
    include!("learn.rs");
    include!("odds.rs");
}

/// Searches on several cores for the same puzzle. The first one that finishes ends them all.
#[derive(Default)]
struct Race {
    over: AtomicBool,
    /// Solutions from all searches.
    pool: Mutex<BTreeSet<Vec<u128>>>,
    /// Short learned rules from all searches, with the number of the search. A rule can exclude
    /// solutions, but only those in the pool. So when any search has nothing left, the pool is complete.
    rules: Mutex<Vec<(u64, Vec<u32>)>>,
}

impl Race {
    /// Keep a solution. True when there are enough.
    fn add(&self, rows: &[u128], limit: usize) -> bool {
        let mut pool = self.pool.lock().unwrap();
        pool.insert(rows.to_vec());
        let enough = pool.len() >= limit;
        self.over.fetch_or(enough, Relaxed);
        enough
    }

    /// Cores to use: all of them, or the number in the environment variable `THREADS`.
    fn cores() -> usize {
        static CORES: LazyLock<usize> = LazyLock::new(|| {
            if cfg!(test) {
                return 3;
            }
            let all = || std::thread::available_parallelism().map_or(1, |n| n.get());
            std::env::var("THREADS")
                .map_or_else(|_| all(), |x| x.parse().expect("THREADS is not a number"))
        });
        *CORES
    }
}

/// Solutions as row bitmaps, and what the search learned so far.
struct Found {
    sols: Vec<Vec<u128>>,
    limit: usize,
    nodes: u64,
    probes: u64,
    /// Nodes left before the search gives up and restarts.
    budget: u64,
    /// Work count at which the learning engine gets its next turn.
    pause: u64,
    /// The learning engine finished.
    done: bool,
    /// Set when other cores work on this puzzle too.
    race: Option<Arc<Race>>,
    /// Cells, by row, that gave a contradiction lately.
    hot: [u128; 128],
    /// Weight of each row and column: how often, and how lately, it gave a contradiction.
    heat: [[f64; 128]; 2],
    inc: f64,
}

impl Found {
    fn new(limit: usize) -> Found {
        Found {
            sols: vec![],
            limit,
            nodes: 0,
            probes: 0,
            budget: 0,
            pause: u64::MAX,
            done: false,
            race: None,
            hot: [0; 128],
            heat: [[0.0; 128]; 2],
            inc: 1.0,
        }
    }

    /// Keep a solution. True when there are enough.
    fn add(&mut self, rows: Vec<u128>) -> bool {
        if let Some(race) = &self.race {
            if race.add(&rows, self.limit) {
                return true;
            }
        }
        self.sols.push(rows);
        self.sols.len() >= self.limit
    }

    /// Another search has the result.
    fn over(&self) -> bool {
        self.race.as_ref().is_some_and(|r| r.over.load(Relaxed))
    }

    /// Raise the weight of a line. Growing the step makes old contradictions count less.
    fn bump(&mut self, axis: usize, line: usize) {
        self.heat[axis][line] += self.inc;
        self.inc *= 1.02;
        if self.inc > 1e100 {
            self.heat.iter_mut().flatten().for_each(|x| *x *= 1e-100);
            self.inc *= 1e-100;
        }
    }
}

type Clues = [Vec<Vec<u32>>; 2];

/// Solve with the narrowest word that holds the longest line.
fn solve([rows, cols]: &Clues, limit: usize) -> Result<Found, String> {
    let n = rows.len().max(cols.len());
    if n <= w32::MAX {
        w32::Puzzle::new(rows, cols).map(|p| p.solve(limit))
    } else if n <= w64::MAX {
        w64::Puzzle::new(rows, cols).map(|p| p.solve(limit))
    } else {
        w128::Puzzle::new(rows, cols).map(|p| p.solve(limit))
    }
}

/// Block lengths of a finished line.
fn clue_of(mut x: u128) -> Vec<u32> {
    let mut v = vec![];
    while x != 0 {
        x >>= x.trailing_zeros();
        v.push(x.trailing_ones());
        x >>= x.trailing_ones();
    }
    v
}

fn clues_of(g: &[u128], w: usize) -> Clues {
    let col = |c| {
        g.iter()
            .enumerate()
            .fold(0, |x, (r, row)| x | (row >> c & 1) << r)
    };
    [
        g.iter().map(|&r| clue_of(r)).collect(),
        (0..w).map(|c| clue_of(col(c))).collect(),
    ]
}

fn rng(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// Simpson `.non` format, as exported by webpbn: `rows` / `columns` sections, comma-separated clues.
/// Also reads a plain grid of 0s and 1s, and takes its clues.
fn parse(text: &str) -> Result<Clues, String> {
    let ls: Vec<&str> = text.split_whitespace().collect();
    if ls.iter().all(|l| {
        l.len() == ls[0].len() && l.len() <= 126 && l.bytes().all(|b| b == b'0' || b == b'1')
    }) && !ls.is_empty()
    {
        let row = |l: &&str| l.bytes().rev().fold(0, |x, b| x << 1 | (b - b'0') as u128);
        return Ok(clues_of(
            &ls.iter().map(row).collect::<Vec<_>>(),
            ls[0].len(),
        ));
    }
    let mut lines = [vec![], vec![]];
    let mut cur = None;
    for l in text.lines().map(str::trim) {
        match l {
            "rows" => cur = Some(0),
            "columns" => cur = Some(1),
            _ if l.starts_with(|c: char| c.is_ascii_digit()) && cur.is_some() => {
                let ks: Result<Vec<u32>, _> = l.split(',').map(|x| x.trim().parse()).collect();
                let mut ks = ks.map_err(|e| format!("bad clue {l:?}: {e}"))?;
                ks.retain(|&k| k != 0);
                lines[cur.unwrap()].push(ks);
            }
            "" => {}
            _ => cur = None,
        }
    }
    Ok(lines)
}

fn report(name: &str, mut t: Vec<(f64, String)>) {
    t.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (n, sum) = (t.len(), t.iter().map(|x| x.0).sum::<f64>());
    println!(
        "{n} {name}: total {:.3} s, median {:.3} ms, p99 {:.3} ms, max {:.1} ms ({})",
        sum / 1e3,
        t[n / 2].0,
        t[n * 99 / 100].0,
        t[n - 1].0,
        t[n - 1].1
    );
}

/// Solve, check every solution against the clues, and return the time in ms.
fn timed(clues: &Clues, limit: usize) -> (f64, Found) {
    let t0 = Instant::now();
    let r = solve(clues, limit).unwrap();
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    assert!(
        r.sols.iter().all(|s| clues_of(s, clues[1].len()) == *clues),
        "wrong solution"
    );
    assert!(
        r.sols.len() < 2 || r.sols[0] != r.sols[1],
        "same solution twice"
    );
    (ms, r)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, d: u64| args.get(i).map_or(d, |s| s.parse().expect("not a number"));
    match args.first().map(String::as_str) {
        Some("bench") => {
            let (count, n, mut seed) = (
                num(1, 1000).max(1),
                num(2, 25).clamp(1, 62) as usize,
                num(3, 1).max(1),
            );
            let (mut t, mut nodes, mut probes) = (vec![], 0, 0);
            for i in 0..count {
                let g: Vec<u128> = (0..n)
                    .map(|_| (rng(&mut seed) >> (64 - n)) as u128)
                    .collect();
                let (ms, r) = timed(&clues_of(&g, n), 1);
                assert!(!r.sols.is_empty(), "no solution for #{i}");
                nodes += r.nodes;
                probes += r.probes;
                t.push((ms, format!("#{i}")));
            }
            report(
                &format!("random {n}x{n}, {nodes} nodes, {probes} probes"),
                t,
            );
        }
        Some("files") => {
            let mut t = vec![];
            for f in &args[2..] {
                let clues = parse(&std::fs::read_to_string(f).unwrap()).unwrap();
                let (ms, r) = timed(&clues, num(1, 1) as usize);
                let name = f.rsplit('/').next().unwrap().to_string();
                if args.len() < 100 {
                    println!(
                        "{name} {}x{}: {} solution(s), {ms:.3} ms, {} nodes, {} probes{}",
                        clues[1].len(),
                        clues[0].len(),
                        r.sols.len(),
                        r.nodes,
                        r.probes,
                        if r.done { " (learned)" } else { "" }
                    );
                }
                t.push((ms, name));
            }
            report("files", t);
        }
        _ => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .expect("cannot read stdin");
            let t0 = Instant::now();
            let res =
                parse(&text).and_then(|c| Ok((c[1].len(), solve(&c, num(0, 1).max(1) as usize)?)));
            let (w, found) = res.unwrap_or_else(|e| {
                eprintln!("error: {e}");
                std::process::exit(2)
            });
            for s in &found.sols {
                for r in s {
                    println!(
                        "{}",
                        (0..w)
                            .map(|c| if r >> c & 1 == 1 { '#' } else { '.' })
                            .collect::<String>()
                    );
                }
                println!();
            }
            eprintln!(
                "{} solution(s) in {:.3} ms",
                found.sols.len(),
                t0.elapsed().as_secs_f64() * 1e3
            );
            std::process::exit(found.sols.is_empty() as i32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Line solver against brute force, for every line length up to 9 and at the size limit.
    macro_rules! line_test {
        ($name:ident, $m:ident, $w:ty) => {
            #[test]
            fn $name() {
                let mut s = 7;
                for n in 1..=9usize {
                    for _ in 0..3000 {
                        let full = ((1 as $w) << n) - 1;
                        let ks = clue_of((rng(&mut s) as $w & full) as u128);
                        let know = rng(&mut s) as $w & rng(&mut s) as $w & full;
                        let val = rng(&mut s) as $w;
                        let (f, e) = (know & val, know & !val);
                        let (mut af, mut ae, mut any) = (full, full, false);
                        for x in 0..=full {
                            if x & f == f && x & e == 0 && clue_of(x as u128) == ks {
                                (af, ae, any) = (af & x, ae & !x, true);
                            }
                        }
                        assert_eq!(
                            $m::solve_line(&$m::Clue::new(&ks), n, f, e),
                            any.then_some((af, ae))
                        );
                    }
                }
                let n = $m::MAX;
                assert_eq!(
                    $m::solve_line(&$m::Clue::new(&[n as u32]), n, 0, 0),
                    Some((((1 as $w) << n) - 1, 0))
                );
                assert_eq!(
                    $m::solve_line(&$m::Clue::new(&vec![1; n / 2]), n, 1, 0)
                        .unwrap()
                        .0,
                    1
                );
            }
        };
    }
    line_test!(line32, w32, u32);
    line_test!(line64, w64, u64);
    line_test!(line128, w128, u128);

    /// Both engines find the same solutions on small puzzles that need many guesses.
    #[test]
    fn engines_agree() {
        let mut s = 5;
        for n in 5..=9 {
            for _ in 0..300 {
                let g: Vec<u128> = (0..n)
                    .map(|_| (rng(&mut s) & rng(&mut s)) as u128 & ((1 << n) - 1))
                    .collect();
                let c = clues_of(&g, n);
                let p = w32::Puzzle::new(&c[0], &c[1]).unwrap();
                let (mut a, mut b) = (p.solve(3000).sols, p.solve_by_learning(3000).sols);
                assert_eq!(a.len(), b.len());
                if a.len() < 3000 {
                    a.sort();
                    b.sort();
                    assert!(a == b && a.contains(&g));
                }
            }
        }
    }

    /// Full solver finds exactly the solutions that brute force finds.
    #[test]
    fn counts_match_brute_force() {
        let mut all = std::collections::HashMap::<_, usize>::new();
        let grid = |x: u128| -> Vec<u128> { (0..4).map(|r| x >> (4 * r) & 15).collect() };
        for x in 0..1 << 16 {
            *all.entry(clues_of(&grid(x), 4)).or_default() += 1;
        }
        for (c, n) in all {
            for (which, r) in [
                w32::Puzzle::new(&c[0], &c[1]).unwrap().solve(usize::MAX),
                w64::Puzzle::new(&c[0], &c[1]).unwrap().solve(usize::MAX),
                w128::Puzzle::new(&c[0], &c[1]).unwrap().solve(usize::MAX),
                w32::Puzzle::new(&c[0], &c[1])
                    .unwrap()
                    .solve_by_learning(usize::MAX),
                w128::Puzzle::new(&c[0], &c[1])
                    .unwrap()
                    .solve_by_learning(usize::MAX),
                w64::Puzzle::new(&c[0], &c[1])
                    .unwrap()
                    .solve_by_learning(usize::MAX),
            ]
            .into_iter()
            .enumerate()
            {
                let mut s = r.sols;
                s.sort();
                s.dedup();
                assert_eq!(s.len(), n, "word {which}");
                assert!(s.iter().all(|g| clues_of(g, 4) == c));
            }
        }
    }
}
