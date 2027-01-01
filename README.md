# nonograms

A fast solver for black-and-white nonograms, written in Rust with no dependencies.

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

- `src/solver.rs` solves lines with bit operations, then tries cells and backtracks.
- `src/learn.rs` takes over on hard puzzles. It learns a rule from every contradiction.
- `src/odds.rs` estimates how likely each cell is to be filled, and gives `learn.rs` its first guesses.
- On hard puzzles, several searches run at the same time and share solutions and short rules.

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
