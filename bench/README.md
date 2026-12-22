# Benchmarks

Run these inside `nix develop`.

```sh
cargo benchmark                                    # list them
cargo benchmark run timeline text                  # run some
cargo benchmark run all --runs 5 --out target/before
cargo benchmark compare target/before/text.jsonl target/after/text.jsonl
```

Each run builds in release mode, prints its numbers and saves them, one JSON line per run. An earlier result is never overwritten.

`LEMON_BENCH_SECONDS` sets how long each `codecs` and `window` case measures. The default is 10.

## Where things are

| Folder | Holds |
| --- | --- |
| `src/runner/` | building, running, saving and comparing |
| `src/` | what the benchmarks share: `report`, CPU and GPU usage, a scrolling test picture |
| `examples/window/` | the call window that the `window` benchmark drives |

A benchmark lives in a `bench.rs` next to the code it measures, so it can use private items.

## Adding one

1. Write an ignored test in `bench.rs` that ends with `lemon_bench::report(json!({ "name_ms": time }))`.
2. Add a line for it in `src/runner/mod.rs`.

Results are only worth comparing when both sides ran on the same machine, one after the other, with nothing else busy.
