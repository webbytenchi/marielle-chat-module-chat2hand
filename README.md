# marielle-chat-module-chat2hand

Private backend tool module for Marielle Chat.

## Status

Design phase.

This repository is intended to become the first **Marielle Module** targeting the planned **Marielle Chat v0.2.0** backend module architecture.

Chat2Hand will let Marielle/provider request controlled local jobs through RemoteHand while keeping intermediate tool-control traffic hidden from the normal chat transcript.

## Design

See [docs/design.md](docs/design.md).

## Initial command direction

User commands:

```text
!chat2hand
!chat2hand off
```

Provider commands:

```text
!job shell <parameter/s>
!job date
!job time
!job curl
!job memory [save/search keys]
```

The exact `curl` and `memory` grammars are still open design items.

## Architecture boundary

Marielle Chat should provide a generic provider-independent Module Host/API.

Chat2Hand-specific behavior belongs in this repository, not in the public Marielle Chat core.
