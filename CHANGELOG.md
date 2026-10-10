# Changelog

All notable changes to Chat2Hand are documented here.

## Unreleased

### Added

- Added safe `traceLabel` metadata to emitted job requests so the Marielle host can display Chat2Hand control categories in Live Trace (for example, `!job shell`, `!job file read`, and `!job memory search`).
- Kept labels category-only; raw shell command contents are not included in the trace label.

## `0.2.2` - 2026-10-04

### Fixed

- Added a second control-boundary guard for provider responses that combine natural-language prose with exactly one raw standalone `!job` line.
- Mixed prose plus an attempted standalone tool invocation is now suppressed and privately retried instead of leaking into the visible conversation without executing.
- The embedded `!job` line is never executed directly from the mixed response; the provider must retry with one clean single-line control response.
- Preserved the v0.2.1 prose/list behavior: ordinary mentions, Markdown command lists, indented examples, fenced examples, and multi-command documentation remain visible natural-language output.

### Verification

- Rust tests passed with **51 tests and 0 failures** after adding regression coverage for mixed prose plus one raw `!job` line, indented examples, fenced examples, and multi-line command lists.
- Exact-main optimized Windows packaging passed from commit `6fcd0ffd73fe815048f1b5b3e0691cdc431e5f29` before v0.2.2 release preparation.
- The original real-stack failure was captured in Module Trace. A fresh post-fix mixed-response reproduction was not reliably inducible, so release confidence is based on the captured trace, focused regression tests, and exact-main package validation.

## `0.2.1` - 2026-10-04

### Fixed

- Tightened the Chat2Hand control boundary so ordinary natural-language responses that merely mention `!job` commands are no longer intercepted as malformed control traffic.
- Multiline prose such as command lists now remains visible conversation output instead of triggering the private malformed-command retry path.
- Genuine Chat2Hand control responses still require the trimmed provider response to begin with `!job`; malformed multiline control responses that actually begin with `!job` are still suppressed and retried privately.

### Verification

- Rust tests passed with **48 tests and 0 failures** after adding regression coverage for prose containing `!job`, multiline command lists, and prose followed by a command example.
- Windows optimized release packaging completed successfully from the accepted fix.
- Real-stack Marielle/Chat2Hand acceptance confirmed that asking Marielle to list the available `!job` commands now produces a normal natural-language answer without an unintended tool call or file creation.

## `0.2.0` - 2026-10-04

### Added

- Marielle Module API v2 support with `provider.errors.inspect` and `turn.defer`.
- Private deferred retry handling for supported provider errors, including bounded consecutive retry state.
- Per-conversation continuous `!job` burst throttling: jobs 1–6 dispatch normally; an actually requested seventh job waits 10 seconds and begins a new burst.
- Native file commands for `exists`, `list`, `read`, `mkdir`, `write`, `append`, and `patch`.
- Explicit `files.read` and `files.write` permissions.

### Improved

- Native file jobs are now the default policy for ordinary text-file work; shell remains for genuine CLI execution.
- Large source files should use native `write` plus ordered `append` chunks instead of shell-transported source bodies.
- Native mutation results use host-side `verified:true` metadata before Chat2Hand treats filesystem changes as confirmed.
- Expected native file results such as `notFound` and `targetNotFound` are treated as recoverable tool outcomes.
- Shell commands retain the higher soft ceiling while the bootstrap strongly prefers smaller purposeful CLI calls.
- Whole-command shell quoting is rejected before execution to avoid PowerShell string-expression no-ops.
- Burst state is reset on new visible user input and natural provider completion; failed executed jobs still count while malformed non-executed control traffic does not.

### Compatibility

- Requires Marielle Chat **v0.3.0 or newer**.
- Uses Marielle Module API **v2**.
- Native module execution remains trusted local code rather than an OS sandbox.

### Verification

- Rust tests passed with **47 tests and 0 failures** on the final v0.2.0 feature branch.
- Windows release packaging completed successfully.
- Manual acceptance covered deferred provider retry, continuous-job pacing, native file write/read/patch, structured missing-file recovery, and a multi-file Temple of Shadows browser-game build.
- The generated browser game was opened and played successfully after completion.

## `0.1.0` - 2026-10-02

### Added

- Initial Marielle Module API v1 implementation.
- Visible `!chat2hand` bootstrap command with hidden provider-facing bootstrap replacement.
- Chat2Hand-owned host environment and curated command-line tool discovery through an explicit generic shell job.
- Exact provider tool commands for local date, local time, persistent memory save/get/search/history, and general shell execution.
- Persistent cross-conversation module memory using Marielle's Vault-backed module memory service.
- General shell guidance for local files, system inspection, networking, utilities, and other command-line workflows.
- Action-restraint guidance that prefers the least disruptive change and preserves user work/state.
- Tool-loop discipline that avoids repeated checks and stops after a small number of failed corrective attempts.
- Strict whole-response `!job` execution semantics.
- Private malformed-control recovery so prose-plus-command or malformed tool traffic is suppressed rather than shown or executed.
- Windows PowerShell-aware shell guidance and verified-tool discovery that rejects false-positive App Execution Aliases.
- Windows validation ZIP build script.

### Security and boundaries

- Requires explicit Marielle Module permissions for message inspection/transformation, response interception, provider continuation, job execution, and memory access.
- Chat2Hand receives no Gemini API key, Vault passphrase, or Vault master/session keys.
- `network.fetch` is not requested by v0.1.0.
- Native module execution is not an OS sandbox; only trusted packages should be installed.

### Compatibility

- Requires Marielle Chat **v0.2.0 or newer**.
- Uses Marielle Module API **v1**.

### Verification

- Rust test suite passed with **30 tests and 0 failures** on the completed v0.1.0 feature branch.
- Windows release packaging completed successfully.
- Manual acceptance covered bootstrap discovery, positive and negative shell tool checks, hostname discovery, file side effects with verification, memory save/recall/history, failure restraint, and hidden malformed-control recovery behavior.
