# ADR 0421 — ObservableList gets no range append and no capacity bound

- **Status:** Rejected
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (no chapter change)
- **Related:** [ADR-0026](0026-granular-observable-list.md), [ADR-0089](0089-observable-list-replace-all.md), [ADR-0141](0141-rust-opt-in-bounded-hub-recorder.md), #1633, #1632.

## 1. Context

- `ObservableList<T>` (chapter 21 §3) sends one granular event for each single-item change, then `Count` when the length changes.
- A view-model that keeps a bounded log tail appends and trims one line at a time. It sends one event and one `Count` for each line. #1633 asked for a range append and a capacity bound to fix this.
- A batch scope (§3.5) suppresses granular events. Its members are C# `BatchUpdate()`, Python `batch_update()`, TypeScript `withBatch(callback)`, Swift `withBatch(_:)` and Rust `batch_update(callback)`. The outermost exit sends one `Reset`, then `Count` if the length changed.
- `ReplaceAll` (§3.6, ADR-0089) replaces the whole contents from a snapshot with one `Reset`. Inside a batch it only marks the batch dirty.
- No flavor has a range append. `ReplaceAll` exists in all five flavors.
- aws-tui keeps a 5,000-line tail, slices it per chunk, and reports its dropped head separately in `matches_capped` (cited from #1633). A private TypeScript consumer took 14 ms before its cap and 413 ms after it on a 50,000-line replay (supplied observation; not reproduced).

## 2. Decision

Do not add a range append or a capacity bound to `ObservableList`. Document two recipes: append a chunk inside one batch scope (one `Reset`, at most one `Count`), and keep a bounded tail with one `replace_all` per chunk.

### 2.1 Measurement

Python 3.12 at `38e86db7`, best of three runs, 50,000 lines, a tail of 5,000, chunks of 100:

| Pattern                                                       | Time     | Notifications |
| ------------------------------------------------------------- | -------- | ------------- |
| `append` + `remove_at(0)` per line (today's consumer pattern) | 461.0 ms | 190,000       |
| `batch_update()` around each chunk of appends and trims       | 68.2 ms  | 550           |
| one `replace_all` of the tail window per chunk                | 41.5 ms  | 550           |

All three end with 5,000 lines, and the first is `"line 45000"`. Times vary by machine; the notification counts do not. A rerun at `4bacb6f8` gave the same counts and the same order.

The script counts each emission of `on_item_added`, `on_item_removed`, `on_reset` and `on_property_changed`. Run it with `uv run python` in `langs/python`:

```python
import time
from collections.abc import Callable

from vmx import ObservableList

N, CAP, CHUNK = 50_000, 5_000, 100
LINES = [f"line {i}" for i in range(N)]


def per_line(lst: ObservableList[str], batch: list[str]) -> None:
    for line in batch:
        lst.append(line)
        if len(lst) > CAP:
            lst.remove_at(0)


def batched(lst: ObservableList[str], batch: list[str]) -> None:
    with lst.batch_update():
        per_line(lst, batch)


def replaced(lst: ObservableList[str], batch: list[str]) -> None:
    items = [*lst, *batch]
    lst.replace_all(items[max(len(items) - CAP, 0) :])


def run(pattern: Callable[[ObservableList[str], list[str]], None]) -> tuple[float, int, str]:
    lst: ObservableList[str] = ObservableList()
    seen = [0]

    def count(_: object) -> None:
        seen[0] += 1

    for stream in (lst.on_item_added, lst.on_item_removed, lst.on_reset, lst.on_property_changed):
        stream.subscribe(count)
    start = time.perf_counter()
    for i in range(0, N, CHUNK):
        pattern(lst, LINES[i : i + CHUNK])
    elapsed = (time.perf_counter() - start) * 1000
    assert len(lst) == CAP
    return elapsed, seen[0], lst[0]


for name, pattern in (("per line", per_line), ("batch", batched), ("replace_all", replaced)):
    results = [run(pattern) for _ in range(3)]
    best = min(ms for ms, _, _ in results)
    _, notifications, first = results[0]
    print(f"{name}: {best:.1f} ms, {notifications:,} notifications, first {first!r}")
```

### 2.2 Reasons

- A range append would send what the batch recipe sends: one `Reset` and one `Count`.
- `replace_all` is already the fastest tail.
- A bound on the list would hide the dropped items. ADR-0141 warns that a bounded window "would look like complete history". aws-tui reports its dropped head separately.

## 3. Consequences

- No flavor, package or conformance ID changes.
- The docs page `docs/content/primitives/builders-collections-tree-utilities.md` §6.7.9.1 shows both recipes. `langs/python/tests/unit/collections/test_observable_list_tail_recipe.py` runs them, and `make docs-check` keeps the page equal to its regions.
- The chunk recipe sends one `Reset`, then `Count` if the length changed. The tail recipe sends one `Reset` per chunk, then `Count` only while the length grows. An empty chunk sends nothing.
- A bounded tail drops old lines. An app whose users need complete history shows that the head was dropped.
- Chapter 21 §3.2 keeps its permission for a future range insertion that emits one `Reset`, so a later ADR can add one.
- #1632 (an any-change stream for collections) is unaffected.

## 4. Rejected alternatives

- A range append (`AddRange`, `extend`, `pushRange`, `append(contentsOf:)`, `extend`): the same notifications as the batch recipe, and five new members for ergonomics only.
- A capacity bound with drop-oldest on `ObservableList`: the `replace_all` recipe is faster, and a dropped count needs new state and events in five flavors.
- A separate append-only bounded type: no consumer in this repository needs it, and the recipe covers the evidence.
