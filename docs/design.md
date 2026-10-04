# Chat2Hand v0.2.0 Design

**Repository:** `webbytenchi/marielle-chat-module-chat2hand`  
**Status:** v0.2.0 release design  
**Host:** Marielle Chat v0.3.0+  
**Module API:** v2

## Purpose

Chat2Hand is a private backend module for Marielle Chat.

It adds a controlled provider-facing tool protocol without embedding Chat2Hand-specific behavior into the public Marielle Chat core.

Marielle owns generic module hosting, permission enforcement, hidden provider continuation, generic jobs, and module-scoped storage. Chat2Hand owns the `!chat2hand` bootstrap, `!job` grammar, environment discovery policy, tool-use guidance, and interpretation of provider control traffic.

## Architecture boundary

```text
RemoteHand
└── Marielle Chat
    ├── conversation/provider engine
    └── Marielle Module Host
        └── Chat2Hand
```

The Module Host remains generic. It does not know the meaning of Chat2Hand control commands and does not proactively send machine-environment data to modules.

Chat2Hand requests generic host jobs only through permissions granted in `module.json`.

## Runtime model

Chat2Hand is a separate native executable launched for a module hook call.

The process:

1. emits `module.hello`
2. receives `host.ready` with module identity, Module API version, and granted permissions
3. receives one `host.request`
4. returns one `module.response`
5. exits

IPC is length-prefixed JSON and bounded by the Marielle Module Host.

## Bootstrap flow

Visible user input:

```text
!chat2hand
```

remains visible and stored as typed.

For `messages.before_send`, Chat2Hand first requests a generic shell discovery job. After the job result returns to a repeated before-send hook, the module builds the provider-facing bootstrap from:

- package-owned `bootstrap.md`
- platform and shell reported by the generic shell result
- architecture
- working directory
- home directory
- temp directory
- hostname
- a verified, curated command-line-tool list

On Windows, tool discovery runs harmless version probes and only includes commands whose probe exits successfully. This avoids treating Windows App Execution Aliases as usable tools.

The discovered list is informative, not a whitelist. The provider may check and use other available commands when needed.

## Provider control grammar

v0.2.0 supports:

```text
!job date
!job time
!job memory save <key> <value>
!job memory get <key>
!job memory search <query>
!job memory history <key>
!job file exists <json>
!job file list <json>
!job file read <json>
!job file mkdir <json>
!job file write <json>
!job file append <json>
!job file patch <json>
!job shell <command>
```

Native text-file work uses the dedicated file-job path so source bodies do not need to travel through shell quoting. Git, cargo, npm, syntax checks, networking/system utilities, and other genuine CLI workflows remain under `!job shell`.

`!chat2hand off` is not implemented in v0.2.0.

## Exact-match execution rule

A provider job executes only when the entire trimmed response is one valid control command.

Executable:

```text
!job shell hostname
```

Not executable:

```text
I'll check that now.
!job shell hostname
```

Not executable:

```text
You could use !job shell hostname.
```

This prevents accidental execution when control syntax is discussed or mixed with ordinary prose.

## Malformed-control recovery

If provider output contains `!job` control traffic but fails the exact command grammar, Chat2Hand:

1. suppresses the malformed output
2. does not execute the malformed command
3. returns a private continuation instructing the provider to emit exactly one valid single-line `!job` command or answer naturally
4. lets the hidden provider loop continue

This specifically protects against multiline prose-plus-command leakage and malformed recognized commands.

## Tool-loop discipline

The bootstrap instructs the provider to:

- use only the calls needed to complete the task
- avoid repeated or substantially equivalent checks
- stop once the requested outcome is established
- prefer short purposeful sequences
- stop and explain after a small number of failed corrective attempts
- rely on natural completion and Chat2Hand pacing rather than a fixed host iteration ceiling

Marielle's Module Host allows the hidden loop to continue until the provider naturally finishes the task. Chat2Hand owns the pacing of sustained autonomous execution through its continuous-job burst throttle. Per conversation, the first six valid executable `!job` commands dispatch immediately. If the provider actually requests a seventh continuous job, Chat2Hand waits ten seconds before returning that job request to the host, then starts a new six-job burst beginning with that seventh job. The counter is reset by a new visible user message or by a natural provider response that ends the hidden tool chain. Hidden provider continuations remain part of the same chain, and an executed job counts even if the host later reports that the job failed.

Because Marielle launches a fresh module process for each hook call, Chat2Hand persists only this small mechanical burst counter in its installed module directory. The state is per conversation and is removed when the chain resets. It contains no message content, commands, job results, credentials, or semantic state.

## Shell semantics

`!job shell <command>` is a general local capability.

On Windows, Marielle executes it directly in:

```text
powershell.exe -NoLogo -NoProfile -NonInteractive -Command
```

On non-Windows hosts:

```text
/bin/sh -c
```

The host returns structured fields including success, exit code, stdout, stderr, platform, shell, and truncation flags.

Chat2Hand guidance requires checking the actual structured result before claiming success. For file changes and other practical side effects, the provider should verify the result when reasonable.

## Persistent memory

Chat2Hand uses generic module memory jobs owned by Marielle's Module Host.

Supported operations:

- save
- get
- search
- history

Memory is encrypted through RemoteHand Vault under the module namespace.

History returns the current value plus retained prior values when a key changes. Current get/search results must not be used to infer that no prior value existed.

## Permissions

`module.json` requests:

```text
messages.inspect
messages.transform
responses.intercept
provider.continue
provider.errors.inspect
turn.defer
jobs.execute
memory.read
memory.write
files.read
files.write
```

No `network.fetch` permission is requested in v0.2.0.

## Responsibility boundaries

### RemoteHand

Owns:

- generic Plugin API host services
- Vault infrastructure
- OS process permissions
- generic clipboard/file/link services used by Marielle

### Marielle Chat

Owns:

- conversation/provider engine
- generic Module Host and Module API
- module install/enable/disable/remove
- permission enforcement
- generic shell/date/time/HTTP/memory/file jobs
- backend-owned hidden continuation loop and deferred callbacks
- module activity/timing/debug-trace surfaces

### Chat2Hand

Owns:

- `!chat2hand`
- bootstrap instructions
- environment/tool discovery request and interpretation
- `!job` command grammar
- exact-match execution policy
- malformed-control recovery
- native-file/shell/memory usage guidance
- action restraint and tool-loop discipline

## Known limitations

- no per-conversation `!chat2hand off` state
- no OS sandbox for native modules
- no package signing/trust chain
- no explicit cancellation UI for a long hidden tool turn
- shell is intentionally broad and therefore powerful
