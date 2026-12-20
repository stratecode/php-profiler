# 0010. Ordered call log (`timeline` message)

## Context
The stream carries exact folded stacks: time per distinct call path. That is enough for flame graphs and class graphs, but it discards **order**: which call ran first and when. A receiver cannot draw a flame chart (x = time) or answer "what happened between 120 ms and 180 ms". PHP runs a request sequentially, so order is meaningful and users ask for it.

## Decision
- Opt-in (`php_profiler.timeline`), because recording and sending every call is the expensive part. Off: one `Option` check per call.
- Record a call when it **finishes** (`pop`), if its inclusive time is at least `timeline_min_us` (default 200 µs). A parent lasts at least as long as its children, so the kept calls always have their ancestors and form a tree.
- Memory is bounded: at most 200,000 candidate calls while running (past that the request is marked truncated); at the end only the `timeline_max_calls` longest are kept (default 2,000, longest first, ties broken by depth) and sorted by start time.
- Wire format: `timeline` messages with calls `[start_ns, dur_ns, depth, fn, line]` and a per-message name table, so every datagram is self-contained like the others. `request.timeline` announces calls, messages and truncation for loss detection.
- Start times are relative to the first call of the request, so no wall clock is trusted.

## Consequences
Size: roughly 30 calls per 1400-byte datagram, so 2,000 calls are ~70 datagrams over UDP; TCP or `file` are the right transports for large values. Calls shorter than the minimum are invisible individually (their time is inside the parent). With fibers, a frame's duration is the time its context ran, not the wall time between its start and end.
