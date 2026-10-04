# Changelog

All notable changes to Chat2Hand are documented here.

## Unreleased

### Added

- Per-conversation continuous `!job` burst throttling.
- Jobs 1–6 dispatch normally; an actually requested seventh job waits 10 seconds before dispatch and begins a new six-job burst.
- Burst reset on new visible user input and natural provider completion.
- Failed executed jobs still count toward the burst; malformed non-executed control traffic does not.
- Small module-owned runtime counter state so throttling survives Chat2Hand's per-hook process lifecycle without adding Chat2Hand semantics to Marielle core.

### Verification

- Added focused regression coverage for six-job pass-through, seventh-job cooldown boundary, post-cooldown burst reset, per-conversation isolation, and explicit chain reset.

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
