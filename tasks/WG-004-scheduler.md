# WG-004 — Scheduler, cancellation, timeouts, circuit state

Priority: P0 · Status: done · Depends on WG-003.

## Scope

Implement bounded scheduler with per-backend concurrency, cancellation, timeouts, and circuit breaker states.

## Work

- Scheduler with `acquire` method returning a permit for each job kind.
- Per-backend concurrency limits (chat, research, browser, image generation).
- Cancellation support for long-running jobs.
- Timeout enforcement for provider and connector operations.
- Circuit breaker with success/failure tracking and open/closed states.

## Acceptance

- Scheduler enforces concurrency limits per job kind.
- Cancellation stops local work when safe.
- Timeouts prevent indefinite hangs.
- Circuit breaker opens on repeated failures and closes on success.
- Tests cover concurrency, cancellation, timeouts, and circuit states.

## Implementation

- `crates/webgate-runtime/src/lib.rs`: Scheduler, RuntimeLimits.
- `crates/webgate-runtime/src/orchestrator.rs`: circuit breaker integration.
- Tests cover scheduler behavior and circuit breaker states.