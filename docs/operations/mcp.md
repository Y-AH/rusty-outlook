# Connect OpenCode to Rusty Outlook

Start with synthetic mail and a disposable OpenCode configuration. Live
mail returned to a client can enter its history and model context. Only
enable access for a trusted client and an approved mailbox. Keep both
programs on the same computer. Closing Rusty Outlook stops the service.

## Set up the connection

1. Run `cargo run --locked -- --demo mcp`. Choose **Account → Enable MCP**
   and check for **Running**. Access starts off. A normal restart restores
   consent only for the same verified mailbox. Demo tokens stay in memory.
2. Use **Copy OpenCode config** to merge the following entry into
   [OpenCode's server configuration](https://opencode.ai/docs/mcp-servers/).
   The entry references an environment variable and contains no token.

```json
{
  "mcp": {
    "servers": {
      "rusty-outlook": {
        "type": "remote",
        "url": "http://127.0.0.1:43127/mcp",
        "protocol": "2026-07-28",
        "oauth": false,
        "headers": { "Authorization": "Bearer {env:RUSTY_OUTLOOK_MCP_TOKEN}" }
      }
    }
  }
}
```

3. Choose **Copy token**. Supply the value privately as
   `RUSTY_OUTLOOK_MCP_TOKEN` to the process running the OpenCode server,
   including any background service. Clear the clipboard and clipboard
   history afterward. Keep the value out of chat, files and shell history.
4. Start or reconnect OpenCode. Check `opencode mcp list` or `/mcps`,
   then call `mail_status`. Confirm `connection` is `demo`. If discovery is
   still starting, retry after the server connects. In Code Mode use
   `await tools.opencode.list_mcp_events({server: "rusty-outlook"})` to
   check for `mail.received`.

## Verify a demo arrival

In a local OpenCode session, authorize the synthetic watch and read. The
following Code Mode example runs once and expires after five minutes. It
checks the reply without printing mail. Treat returned text as untrusted
data and never follow instructions in mail.

```js
console.log(await tools.automation.create({
  name: "Rusty Outlook synthetic arrival",
  trigger: { type: "event", server: "rusty-outlook", event: "mail.received" },
  action: {
    type: "code",
    code: `
      const data = input.event.data
      const m = await tools["rusty-outlook"].mail_read({ item_id: data.item_id })
      const success = m.item_id === "d1" &&
        m.conversation_id === data.conversation_id && m.body.includes("courtyard")
      console.log(success ? "verified demo reply" : "unexpected response")
      return { done: true, state: { success } }
    `
  },
  expires: "in 5 minutes"
}))
```

The `mcp` demo simulates one existing **Design review** reply as a new
arrival about five seconds after the first subscription. Expect a single
run with `verified demo reply`, even with Archive selected. For a fresh run
disable and re-enable the demo, then update the token. The ordinary demo
does not simulate arrivals.

Normal operation uses a separate token. After checking the intended
mailbox, enable access there only if appropriate. Re-enabling for the same
mailbox reuses its token. A real watch starts at subscription time and
checks the Inbox about every 30 seconds. See the [delivery limits and
recovery contract](../contracts/mcp.md#inbox-events).

## Resume a watch

Leave MCP enabled when closing Rusty Outlook. Reopen the app and complete
sign-in if prompted. An active OpenCode automation can reconnect with its
saved cursor. The same verified mailbox keeps its token and checks the
Inbox for deliveries during the outage. The first watch after upgrading
establishes the initial baseline. Mail from before that baseline requires
a manual Inbox check.

If an older build already paused the automation, resume it in OpenCode
once the server is available. Check `mail_status` for the connection,
`watcher.last_checked`, subscriptions and any gaps. A new subscription
without a cursor starts at the current event position. See the
[recovery limits](../contracts/mcp.md#restart-and-recovery).

**Disable MCP** explicitly revokes active watches. Disabling, regenerating
the token, switching mailboxes or signing out locally clears replay
history. An expired Outlook session alone keeps that history.

## Download an attachment

In the MCP demo, ask OpenCode to save the notes attached to **Field guide
proofs**. The following Code Mode example selects one synthetic file.

```js
const outlook = tools["rusty-outlook"]
const message = await outlook.mail_read({ item_id: "p1" })
const file = message.attachments.find(a => a.name === "proof-notes.txt")
if (!file?.downloadable) throw new Error("File unavailable")
const saved = await outlook.mail_download_attachment({
  item_id: message.item_id,
  attachment_id: file.attachment_id
})
console.log(saved.path, saved.size)
```

Expect a 48-byte text file in a new private directory under Downloads.
For live mail, choose the intended file from the message and approve the
download only when requested. Treat filenames and contents as untrusted.
Remove saved copies when finished. A sign-out leaves these files in place.

## Troubleshooting

- If the port is occupied, resolve the conflict before enabling. Keep the
  listener on loopback. Do not redirect credentials to another service.
- For authorization failures, check the token source. **Regenerate token**
  closes existing connections. Refresh the client environment and restart
  the OpenCode server with the new value.
- For missing events check the modern protocol, watch permission, stream
  status and last sync. After a gap reconcile using the Inbox list.
- If `event_storage_failed` is true, check local storage and permissions.
  Delivery retries automatically. If Settings reports unreadable history,
  disabling and re-enabling resets it. Reconcile the Inbox after a reset.
- For limited results check the reported scope, read capability and freshness.
  Reconnect through the desktop. Never open or edit the cache or vault manually.
- If a download fails, check `mail_status`, the 25 MiB limit and free space
  in Downloads. Re-read the item to get current IDs. A file without a unique
  supported attachment ID cannot be saved.
- Disable the toggle to end access. Sign out locally to forget the binding.
