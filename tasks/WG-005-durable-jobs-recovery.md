# WG-005 — Durable jobs/sessions and recovery state machine

Priority: P0 · Status: done · Depends on WG-004.

Implement persistent job and session storage with recovery semantics. Jobs must survive process restarts and distinguish between operation states: accepted, submitted, streaming, completed, failed-before-submit, failed, canceled, and completion-unknown. Sessions must track browser/provider state and support recovery without replaying uncertain operations.

Acceptance:
- Job store persists job state, correlation IDs, and operation outcomes.
- Session store tracks browser/provider sessions with lifecycle state.
- Recovery logic distinguishes between safe-to-retry and completion-unknown operations.
- Never auto-replays non-idempotent remote turns when completion is uncertain.
- Tests cover persistence, recovery, and state transitions.
- No external database dependencies in core; use embedded storage or file-based persistence.

## Implementation

`webgate-runtime` persists jobs/sessions with an operation state machine (accepted, submitted, streaming, completed, failed-before-submit, failed, canceled, completion-unknown); recovery classifies outcomes as retry-safe vs completion-unknown and never replays uncertain remote turns. File-backed store, no external database. Tests cover persistence, recovery, and transitions.