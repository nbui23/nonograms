# nonograms

A fast solver for black-and-white nonograms, written in Rust with no dependencies.

[See how it works, with live animations](https://nbui23.github.io/nonograms/)

A typical random 25x25 puzzle takes less than 0.1 ms. The solver also finishes Knotty, Meow and Faase. In Jan Wolter's [2013 survey](https://webpbn.com/survey/), no solver finished those three in 30 minutes.

## Use

```
cargo build --release
printf 'width 3\nheight 3\nrows\n1,1\n1\n3\ncolumns\n1,1\n2\n1,1\n' | target/release/nonograms 2
```

The number is the maximum count of solutions to find. Use 2 to learn if a puzzle has only one solution.

```
target/release/nonograms bench 1000 25 1       # 1000 random 25x25 puzzles, seed 1
target/release/nonograms files 1 a.non b.non   # time for each file
```

Hard puzzles use all cores. Set `THREADS=1` to use one core.

## How it works

1. Line logic (`src/solver.rs`). A line is one machine word, so a few bit operations test all positions of a block at once. Solved lines go into a small cache.
2. Trying cells (`src/solver.rs`). When line logic stops, the solver tries both values of a cell. If one value fails, the other one is right. If both values agree on another cell, that cell is certain.
3. Learning (`src/learn.rs`). Hard puzzles need guesses. When guesses lead to a contradiction, the solver finds the guesses that caused it and stores a rule that prevents the same mistake. This is conflict-driven clause learning, the method that SAT solvers use.
4. Odds (`src/odds.rs`). Lines exchange opinions about how likely each cell is to be filled (belief propagation). The odds choose the first guesses. They are never used as proof.
5. All cores. After about 2 ms, more searches start on the other cores with different guesses. They share solutions and short rules.

## Results

Apple M1 Pro. Each time includes the search for a second solution. These are the ten slowest of the 31 black-and-white survey puzzles. The other 21 take less than 5 ms each.

| Puzzle | Size | 1 core | 10 cores |
|---|---|---|---|
| Knotty | 40x40 | 3.85 s | 169 ms |
| Thing | 36x42 | 1.24 s | 616 ms |
| Faase | 80x95 | 430 ms | 371 ms |
| Gettys | 99x59 | 120 ms | 71 ms |
| Meow | 75x50 | 109 ms | 81 ms |
| 9-Dom | 19x19 | 72 ms | 57 ms |
| Marley | 52x63 | 57 ms | 28 ms |
| Lion | 47x47 | 44 ms | 36 ms |
| Sierp | 47x40 | 41 ms | 35 ms |
| Nature | 50x40 | 35 ms | 28 ms |

The times are medians of 3 runs on 1 core and 9 runs on 10 cores. Times on 10 cores change from run to run. Knotty took between 0.1 and 1.6 s.

- Wolter's 5,000 random 30x30 puzzles take 4.7 s in total on 1 core. The slowest one takes 0.23 s.
- On the [robot leaderboard](https://www.puzzle-nonograms.com/hall_robots.php) of puzzle-nonograms.com, the solver was third in all five sizes on 1 January 2027, with 15 to 16 ms. Most of that is network time.

The solver is not proven to be the fastest in the world. [FastNonogramSolver](https://github.com/hyouv/FastNonogramSolver) also solves Knotty, Meow and Faase, and the two did not race on the same computer yet.

## Test

```
cargo test --release
```

The tests compare the solver with brute force on small puzzles.

The scripts in `tools` need Python 3. Each one starts with a description of its arguments.

- `check.py` makes sure that pictures fit the clues. It shares no code with the solver.
- `timing.py` measures the time for a set of puzzles with different thread counts.
- `turn.py` writes a puzzle in its 8 orientations, for fairer timing.
- `same.py` makes sure that one thread and many threads find the same number of solutions.

```
target/release/nonograms 2 < a.non | python3 tools/check.py a.non
python3 tools/timing.py target/release/nonograms 2 1,8 *.non
```

## License

MIT
