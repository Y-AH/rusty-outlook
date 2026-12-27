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
    Worker -->|Inbox arrivals| Events[Memory replay window]
    Events --> HTTP
    Worker <--> Cache[Verified SQLCipher cache]
    Worker --> Demo[Synthetic provider]
  end
  Worker <-->|typed reads in live mode| Outlook[Outlook Web]
```

The worker checks identity before publishing results. The HTTP task has no
service credentials or write commands. Stream heartbeats run independently of
Outlook reads. Demo mode keeps its credentials and mailbox separate.
