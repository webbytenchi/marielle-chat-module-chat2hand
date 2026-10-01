# Chat2Hand Module Design

**Repository:** `webbytenchi/marielle-chat-module-chat2hand`  
**Status:** Design phase  
**Target host:** Marielle Chat v0.2.0+  
**Initial module version:** v0.1.0 (planned)

## Purpose

Chat2Hand is a private backend module for Marielle Chat.

Its purpose is to give Marielle/provider a controlled local tool interface without baking Chat2Hand-specific behavior into the public Marielle Chat codebase.

Marielle Chat remains the conversation/provider host. Chat2Hand acts as a backend tool module that can:

- inspect or transform outgoing user messages
- intercept provider replies
- suppress intermediate tool-control replies from the visible transcript
- execute approved local jobs through RemoteHand
- return job results to the provider as hidden continuations
- allow the provider to continue reasoning until it produces a final visible answer
- maintain module-specific per-turn state and memory

## Architectural boundary

The public Marielle Chat core should know only about generic **Marielle Modules**.

It should not know the meaning of:

- `!chat2hand`
- `!job`
- Chat2Hand bootstrap instructions
- Chat2Hand memory semantics
- Chat2Hand job types

Those belong entirely to this module.

Conceptually:

```text
RemoteHand
└── Marielle Chat
    └── Marielle Module Host
        └── Chat2Hand Module
```

## Module installation

Preferred user experience:

```text
Marielle Chat
→ Settings
→ Modules
→ Install Module…
```

Chat2Hand should be distributed as a versioned ZIP package, for example:

```text
marielle-chat-module-chat2hand-v0.1.0.zip
```

Marielle Chat should validate:

- module manifest
- Module API version
- minimum/compatible Marielle version
- requested permissions

Installed modules should support:

- Enable
- Disable
- Uninstall

The exact physical module storage path is intentionally not locked yet.

## Runtime isolation

Preferred design:

```text
Marielle backend
      │
      │ controlled IPC / Module API
      ▼
Chat2Hand module process
```

A separate process is preferred over directly loading arbitrary native module code into Marielle's process.

Benefits include:

- a module crash does not have to crash Marielle
- permissions can be enforced at the boundary
- module lifecycle can be controlled explicitly
- dangerous capabilities such as local job execution remain isolated

The exact IPC protocol remains an open design item.

## Message model

Marielle should distinguish three message layers:

1. **Visible transcript** — what the user sees in chat
2. **Provider context** — what is actually sent to/retained for the provider
3. **Hidden module/control messages** — tool commands and tool results used only for orchestration

This distinction is required so Chat2Hand can augment provider context without cluttering the visible conversation.

## Scenario 1: load Chat2Hand

User enters:

```text
!chat2hand
```

Visible transcript keeps:

```text
User:
!chat2hand
```

Chat2Hand recognizes the command and substitutes a full hidden bootstrap as the provider-bound content.

The bootstrap should end with an instruction causing the provider to respond:

```text
Chat2Hand module loaded!
```

The bootstrap itself is not shown in the visible chat.

The provider-context form should remain available for subsequent turns so the provider continues to understand the Chat2Hand tool protocol.

The bootstrap should live inside the Chat2Hand module package so it can evolve independently of Marielle Chat.

## Scenario 2: provider uses a tool

User asks:

```text
please get the full hostname
```

Chat2Hand sees no user-side control command and passes the message through unchanged.

Because the provider already has the Chat2Hand bootstrap, it may answer with:

```text
!job shell hostname
```

Chat2Hand intercepts this provider response.

The control reply:

- is not shown in chat
- is not committed as a normal visible Marielle reply

Chat2Hand executes the local job through the RemoteHand/job layer.

Example local result:

```text
DESKTOP-RINGO
```

Chat2Hand sends the result back to the provider as a hidden continuation.

The provider then produces a normal response such as:

```text
The full hostname is DESKTOP-RINGO.
```

Because this is not a control command, it is shown normally.

Visible transcript:

```text
User:
please get the full hostname

Marielle:
The full hostname is DESKTOP-RINGO.
```

## Hidden tool loop

One user turn may require more than one tool operation.

```text
User
  ↓
Provider
  ↓
!job ...
  ↓
Chat2Hand executes
  ↓
hidden result
  ↓
Provider
  ↓
!job ...
  ↓
Chat2Hand executes
  ↓
hidden result
  ↓
Provider
  ↓
final visible Marielle reply
```

The module therefore needs per-turn execution state.

Required safeguards should include:

- maximum tool iterations per user turn
- maximum cumulative tool runtime
- maximum tool-result/output size
- cancellation support

Exact limits remain to be defined.

## Command execution rule

Provider commands must execute only when the **entire provider response** matches a valid Chat2Hand control command.

Executable:

```text
!job shell hostname
```

Not executable:

```text
You can use !job shell hostname to retrieve the hostname.
```

The bootstrap should instruct the provider that a tool request must be emitted as only the control command, with no surrounding explanation.

This rule prevents accidental command execution when a command is merely discussed or quoted.

# Initial command protocol

## User commands

### Enable/load Chat2Hand

```text
!chat2hand
```

Purpose:

- activate Chat2Hand behavior for the current provider context
- replace the provider-bound form of the visible command with the hidden Chat2Hand bootstrap

### Disable Chat2Hand

```text
!chat2hand off
```

Purpose:

- stop Chat2Hand tool behavior for the relevant context/session

The exact persistence semantics of enabled/disabled state remain open.

## Provider commands

### Shell

```text
!job shell <parameter/s>
```

Examples:

```text
!job shell hostname
!job shell whoami
!job shell ipconfig /all
```

The remainder of the command is treated as the requested shell command/parameters.

Return structured information where practical:

```text
exit_code
stdout
stderr
```

Shell is a powerful capability and should receive the strictest permission and execution controls.

### Date

```text
!job date
```

Returns the date from the machine where RemoteHand is running.

This should be implemented directly rather than spawning a shell merely to retrieve the date.

### Time

```text
!job time
```

Returns the local time from the machine where RemoteHand is running.

This should be implemented directly rather than spawning a shell merely to retrieve the time.

### Curl / HTTP request

Initial command direction:

```text
!job curl <url>
```

Example:

```text
!job curl https://example.com/api/status
```

For the first version, prefer a controlled HTTP request implementation over blindly exposing all native `curl` command-line options.

Potential result fields:

```text
status
content-type
body
```

The exact grammar, supported HTTP methods, headers, request bodies, redirect behavior, size limits, and network restrictions remain open.

### Memory

Initial requirement:

```text
!job memory [save/search keys]
```

Proposed refined grammar:

```text
!job memory save <key> <value>
!job memory get <key>
!job memory search <query>
```

The memory store belongs to Chat2Hand rather than ordinary Marielle conversation history.

Open questions include:

- storage mechanism
- encryption requirements
- indexing/search method
- key naming rules
- overwrite semantics
- delete support
- value size limits
- whether memory is global, profile-scoped, or conversation-scoped

# Responsibility boundaries

## Marielle Chat

Responsible for:

- chat UI
- conversation persistence
- provider abstraction
- generic Module Host
- generic Module API
- module installation
- compatibility checking
- permission approval/enforcement
- outgoing-message hook plumbing
- provider-response hook plumbing
- hidden continuation plumbing

## Chat2Hand module

Responsible for:

- `!chat2hand`
- `!chat2hand off`
- Chat2Hand bootstrap
- `!job` protocol
- provider-response interception
- hidden tool-call loop
- job request construction
- tool-result handling
- per-turn Chat2Hand state
- Chat2Hand-specific memory behavior

## RemoteHand / job engine

Responsible for:

- actual local execution
- process isolation where applicable
- stdout/stderr/result capture
- cancellation
- execution limits
- permission enforcement

# Version direction

## Marielle Chat

Target milestone:

```text
v0.2.0
```

Major architectural feature:

```text
Marielle Modules / backend Module Host
```

## Chat2Hand

Repository:

```text
webbytenchi/marielle-chat-module-chat2hand
```

Initial module release can begin independently as:

```text
v0.1.0
```

# Open design items

Before implementation is locked, decide:

- module manifest schema
- Module API versioning rules
- IPC transport/protocol
- module process lifecycle
- module installation/storage path
- permission names and approval UX
- enable/disable persistence
- final `curl` grammar and restrictions
- final memory grammar and storage
- local job execution API
- shell choice/semantics on Windows
- per-turn iteration/runtime/output limits
- cancellation UX
- error/result envelope returned to the provider
- logging/debugging behavior for hidden tool traffic
