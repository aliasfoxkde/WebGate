# WG-020 - Workload-specific resource budgets and adaptive concurrency

Priority: P2. Status: done.

Scope: replace fixed semaphores in the scheduler with per-workload adaptive
limiters:

- `AdaptiveLimiter`: bounded concurrency per workload class (chat, research,
  browser/image). Shrinks toward the configured minimum on failures/timeouts;
  grows back toward the maximum after a sustained success streak.
- `AdaptivePermit`: RAII permit with `succeed()`/`fail()` outcome recording.
- `WorkloadBudgets`/`WorkloadLimiters`: (min, max) bounds per class.
- `RuntimeLimits::from_budgets` and `Scheduler::for_kind` routing; the
  scheduler records job outcomes against the limiter.
- CLI: `WEBGATE_BUDGET_CHAT_MIN`, `WEBGATE_BUDGET_RESEARCH_MIN`,
  `WEBGATE_BUDGET_BROWSER_MIN` alongside existing `WEBGATE_MAX_*` maxima.

## Acceptance

- [x] `cargo fmt --all -- --check` passes.
- [x] `cargo clippy -p webgate-runtime -p webgate-cli --all-targets -- -D warnings` passes.
- [x] `cargo test -p webgate-runtime -p webgate-api -p webgate-cli` passes.
- [x] Limiter shrinks on failure, never below the minimum.
- [x] Limiter grows after a sustained success streak, capped at the maximum.
- [x] Permits block at the limit and release on drop.

## Non-goals

- Cross-process coordination (single-process runtime only).
- Latency-based (as opposed to outcome-based) adaptation.