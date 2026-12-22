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

## Finding what is slow

Start with the performance overlay in Settings, Advanced. It lists the latest slow moments and what caused them, and its download button saves them all as text.

To see which functions the time went to, record with [samply](https://github.com/mstange/samply):

```sh
cargo profile-app                 # use Lemon, then close it
cargo benchmark profile timeline
```

The profile opens in the browser and stays in `target/profiles`, as a `.json.gz` file with a `.syms.json` file of function names beside it. The first run builds Lemon again with function names kept. `codecs` and `window` record their first case only.

Linux has to allow it first, once per restart:

```sh
sudo sysctl kernel.perf_event_paranoid=1 kernel.perf_event_mlock_kb=2048
```

samply sees work on the CPU. Waiting for the network, the disk or the graphics card shows as a gap.

## Where things are

| Folder | Holds |
| --- | --- |
| `src/runner/` | building, running, saving, comparing and profiling |
| `src/` | what the benchmarks share: `report`, CPU and GPU usage, a scrolling test picture |
| `examples/window/` | the call window that the `window` benchmark drives |

A benchmark lives in a `bench.rs` next to the code it measures, so it can use private items.

## Adding one

1. Write an ignored test in `bench.rs` that ends with `lemon_bench::report(json!({ "name_ms": time }))`.
2. Add a line for it in `src/runner/mod.rs`.

Results are only worth comparing when both sides ran on the same machine, one after the other, with nothing else busy.
