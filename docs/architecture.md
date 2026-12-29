# Desktop mail and MCP

Follow the [source-of-truth order](README.md#source-of-truth-order) and
[ADR 0021](adr/0021-embedded-mail-mcp.md).

```mermaid
flowchart LR
  OC[OpenCode] <-->|POST /mcp · JSON or SSE| HTTP
  subgraph Rusty Outlook
    UI[Account settings] -->|enable or stop| HTTP[Authenticated loopback listener]
    HTTP -->|bounded reads| Worker[Serial mailbox worker]
    Desktop[Desktop navigation] <--> Worker
    Worker -->|Inbox arrivals| Events[Bounded replay window]
    Events <-->|live grant only| Journal[Encrypted event journal]
    Events --> HTTP
    Worker <--> Cache[Verified SQLCipher cache]
    Worker --> Demo[Synthetic provider]
  end
  Worker <-->|typed reads in live mode| Outlook[Outlook Web]
  Worker -->|explicit attachment save| Files[Private file in Downloads]
```

The worker checks identity before publishing results. The HTTP task has no
service credentials or mailbox write commands. Stream heartbeats run independently of
Outlook reads. During recovery the worker compares current Inbox items with
the [saved scan checkpoint](contracts/mcp.md#restart-and-recovery). The
journal has a key scoped to MCP access, independent of the mailbox cache
that clears on session expiry. Demo credentials and replay stay in memory.
