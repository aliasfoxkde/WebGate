# WG-009 - Generic and provider-specific web-chat adapters

Priority: P1 · Status: planned · Depends on WG-006 and WG-008.

Implement generic and provider-specific web-chat adapters that use the agent-browser supervisor to interact with web-chat applications. Adapters must handle session management, message submission, response extraction, and error handling.

Acceptance:
- Generic adapter implements ProviderAdapter trait.
- Provider-specific adapters for major web-chat platforms.
- Session lifecycle management via agent-browser supervisor.
- Message submission and response extraction.
- Error handling for timeouts, failures, and completion-unknown states.
- Tests cover successful chat, timeout, and error scenarios.
- No credential storage or profile persistence in adapters.