# Fixes and improvements from the workspace rewrite

This file lists every bug fixed and every measured improvement that came out of the refactor. Each entry has its milestone, a regression test or measurement, and a commit. A known issue that is not fixed yet lives in [current.md](current.md).

## Bug fixes

| Milestone | Fix | Evidence |
| --- | --- | --- |
| D3 | Dropping the task from `spawn_request` used to leave its Tokio request running. A search replaced on every keystroke, a jump to an older message, a server probe or a view that closed mid-load kept its HTTP request going until it finished, and the result was then thrown away. Reads now stop when their task is dropped. Changes the server must see through (closing a DM, friend actions, emoji upload, rename and delete, reactions) moved to `spawn_mutation`, which keeps the old run-to-completion behaviour on purpose. The same leak sat in GPUI tasks that awaited a bare `RUNTIME.spawn`: a guild role fetch replaced by a gateway snapshot, the Open VSX theme search and download, the stream preview poll, the channel fetch after a voice move and the instance limits refresh. They now await `spawn_cancellable`. Saving an image to disk and sending a message still finish on purpose. | `runtime::tests::dropping_a_request_task_cancels_the_request` fails before the fix, `a_mutation_finishes_after_its_task_is_dropped` guards the mutation path |

## Improvements

| Milestone | Change | Before | After |
| --- | --- | --- | --- |
| D3 | The image memory cache evicts its least recently used item in O(1) instead of scanning every entry under its lock. `hashlink` was already in the build through sqlx. | 3.012 µs per put with 4 096 small items resident, 32.9 ns per hit | 0.068 µs per put, 17.6 ns per hit ([benchmarks](benchmarks.md)) |
