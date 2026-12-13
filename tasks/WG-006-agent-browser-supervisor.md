# WG-006 — agent-browser supervisor and session lifecycle

Priority: P1 · Status: done · Depends on WG-002 and WG-004.

Implement binary discovery/version checks, subprocess supervision, safe argument construction, per-session identifiers, health, timeouts, output limits, cancellation, and cleanup. Start with documented agent-browser commands; do not call private daemon APIs.

Add session create/select/close, navigation, accessibility snapshot, safe semantic interaction, download, and upload operations. Isolate provider profiles and files.

Acceptance: fake-process tests cover exit codes, timeout, oversized output, malformed output, and cancellation. Never expose browser control ports. Session ownership is deterministic. Engine capabilities are checked.

## Implementation

`webgate-browser` supervisor: binary discovery, version check, subprocess supervision, sessions, navigation, snapshot, click/type/get_text/wait_for; fake-process tests cover exit codes, timeouts, oversized output, malformed output, cancellation.
