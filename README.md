# Chat2Hand

Private backend tool module for RemoteHand Marielle Chat.

Repository: `webbytenchi/marielle-chat-module-chat2hand`

## Status

**Latest release: v0.2.2. Development target: v0.2.3.**

Chat2Hand v0.2.2 requires **Marielle Chat v0.3.0+** and **Marielle Module API v2**.

Chat2Hand extends Marielle through the generic Marielle Module Host. Tool-control traffic is intercepted in the backend so the normal conversation shows the user's messages and Marielle's natural replies rather than intermediate `!job` commands or structured tool results.

Each emitted job request now includes a safe `traceLabel` (for example, `!job shell` or `!job file read`) for the host to display in Live Trace. Shell command contents are deliberately not copied into this label.

## Bootstrap

The visible user command:

```text
!chat2hand
```

is preserved in the conversation transcript.

For provider-bound content, Chat2Hand performs its own environment discovery through a permission-gated generic shell job, then replaces the provider-facing text with `bootstrap.md` plus the discovered host details and verified command-line tools.

The Marielle Module Host does **not** proactively disclose machine environment information to modules. Chat2Hand explicitly requests and interprets the discovery job itself.

A successful bootstrap asks Marielle to reply exactly:

```text
Chat2Hand module loaded!
```

## v0.2.2 provider commands

Tool commands execute only when the **entire provider response** is one valid single-line command.

```text
!job date
!job time
!job memory save <key> <value>
!job memory get <key>
!job memory search <query>
!job memory history <key>
!job shell <command>
```

`!job shell` remains the general-purpose command-line capability, but text-file work now has a native file-job path so source code does not need to be transported through PowerShell quoting.

Native file commands use one-line JSON payloads:

```text
!job file exists {"path":"C:\\temp\\project\\index.html"}
!job file list {"path":"C:\\temp\\project"}
!job file read {"path":"C:\\temp\\project\\app.js"}
!job file mkdir {"path":"C:\\temp\\project"}
!job file write {"path":"C:\\temp\\project\\app.js","content":"line 1\nline 2"}
!job file append {"path":"C:\\temp\\project\\app.js","content":"\nmore"}
!job file patch {"path":"C:\\temp\\project\\app.js","old":"before","new":"after"}
```

Write/append/patch mutations return host-side verification metadata. File payloads are bounded; large files should be written in ordered chunks. On Windows, shell jobs are still executed directly through Windows PowerShell. On non-Windows hosts, the current shell path is `/bin/sh`.

## Hidden tool loop

Conceptually:

```text
visible user request
      ↓
provider
      ↓
exact !job command
      ↓
Chat2Hand intercepts
      ↓
Marielle Module Host executes generic job
      ↓
structured result returned privately
      ↓
provider continues
      ↓
natural final reply
      ↓
visible conversation
```

Marielle no longer uses a fixed hidden-tool iteration ceiling for autonomous module work. The loop can continue until the provider naturally finishes the requested task. Chat2Hand's bootstrap still instructs the provider to use only the calls needed, avoid equivalent retries, and stop after a small number of failed corrective attempts.

To pace sustained autonomous execution, Chat2Hand applies a burst cooldown to continuous provider-issued `!job` traffic:

- jobs 1–6 in a continuous chain dispatch without an artificial delay
- if a seventh job is actually requested, Chat2Hand waits 10 seconds before dispatching it
- after that cooldown, the seventh job starts a new six-job burst
- a new visible user message resets the burst
- a natural provider completion resets the burst
- hidden provider continuations do not reset it
- jobs that execute and fail still count because the throttle is applied before dispatch
- malformed control text is not counted because it is not executed

The cooldown is owned by Chat2Hand rather than Marielle core. The current defaults are six jobs and ten seconds.

## Malformed control recovery

The exact-match execution rule is a safety boundary.

A response such as:

```text
I'll check that now.
!job shell hostname
```

is **not** executed.

Ordinary natural-language replies may safely mention or list `!job` commands without being intercepted. Markdown command lists, indented examples, fenced examples, and multi-command documentation remain visible prose.

A response that begins with `!job` is treated as Chat2Hand control traffic. In addition, if otherwise-natural prose contains exactly one raw standalone `!job` line, Chat2Hand treats that as an attempted mixed tool invocation. The mixed response is suppressed, the embedded command is not executed directly, and the provider receives a private continuation asking it to retry with exactly one valid single-line `!job` command or answer naturally without a tool command.

This keeps strict whole-response execution semantics while recovering the common provider mistake of writing an explanation and then appending a raw control line.

## Persistent memory

Chat2Hand can use Marielle's module-scoped Vault memory jobs:

- save a durable value
- get the current value
- search current saved values
- inspect current plus prior values with history

Changed values preserve prior states through the host's bounded memory-history mechanism. Chat2Hand never receives the Vault passphrase, Vault master/session keys, or Gemini API key.

## Permissions

v0.2.2 requests:

- `messages.inspect`
- `messages.transform`
- `responses.intercept`
- `provider.continue`
- `provider.errors.inspect`
- `turn.defer`
- `jobs.execute`
- `memory.read`
- `memory.write`
- `files.read`
- `files.write`

It does **not** request `network.fetch`; network work can still be performed through the general shell capability when appropriate.

## Trust and safety boundary

Chat2Hand is a native module executable. Marielle validates its package, manifest, Module API compatibility, permissions, and IPC framing, but this is not an OS sandbox.

Shell jobs run with the permissions of the RemoteHand/Marielle process and do not gain automatic elevation.

Only install trusted module packages.

## Build on Windows

```powershell
cd C:\Users\Ringo\marielle-chat-module-chat2hand
cargo test
powershell.exe -ExecutionPolicy Bypass -File .\scripts\build-windows.ps1
```

The build script produces:

```text
dist\marielle-chat-module-chat2hand
dist\marielle-chat-module-chat2hand-v0.2.2.zip
```

## Design reference

See [docs/design.md](docs/design.md) for the implemented v0.2.0 architecture and responsibility boundaries.
