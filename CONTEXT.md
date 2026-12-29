# Rusty Outlook

The client targets everyday mail and calendar use. See the
[project context](docs/context.md) for the investigation and the
[mailbox contract](docs/contracts/mailbox.md) for behavioral examples.

## Language

### Account

The signed-in identity. Under [ADR 0016](docs/adr/0016-native-rust-http-and-token-vault.md),
an OS-keyring-encrypted local vault stores OAuth tokens and session cookies so
the native Rust HTTP client can resume without keeping a browser running.
Cache access must still be tied to the intended account and mailbox.

### Mailbox

The container for folders, items and calendar data. Start with the signed-in
user's primary mailbox. Shared and delegated mailboxes need separate decisions.

### Folder

A node in the mailbox hierarchy. Its identifier survives display-name changes.
Use the server's folder identity when available. A translated label such as
“Inbox” is presentation.

### Conversation

A group of related items which may span several folders. A conversation list
row describes the group from the selected folder's perspective. The reading
pane can include messages from other folders.

### Item

One mailbox object, such as a message, meeting invitation or cancellation.
A conversation ID cannot identify one particular item.

### Folder unread count

`UnreadCount` on a conversation row counts unread items in the selected
folder. `GlobalUnreadCount` covers the wider conversation. A read Inbox row
can therefore appear alongside unread items in another folder.

### Preview, unique body and normalized body

A preview is a short excerpt. A unique body represents a message's contribution
to its thread. A normalized body is a separate representation for reading an
item. Preserve the representation when storing or rendering content.

### Page position

A position within an ordered folder view. An indexed offset and a condition on
a conversation instance key are two observed ways to request a page.

### Sync state

An opaque value associated with a conversation refresh. It lets Outlook request
changes relative to previous data. A response can omit previously fetched bodies.

### Inline attachment

A resource referenced inside a message, often through a `cid:` URL. A regular
attachment is offered separately for download. A remote image can contact an
external server and needs a separate loading policy.

### Draft and send

Saving a draft can change the server mailbox. Sending requests delivery to
recipients. Treat save and delivery as separate writes. Never retry uncertain delivery automatically.

### Inbox arrival

A newly delivered Inbox item, including a reply within a known conversation.
An unread count or a changed conversation alone cannot establish delivery.

### MCP event cursor

A position in one mailbox's local replay window. It survives restarts
while the same MCP grant remains enabled. Keep it separate from Outlook
page positions and thread synchronization state.

### Inbox scan checkpoint

The time range already checked for arrivals. A complete scan advances
the lower bound for the next check. The latest delivery time alone cannot
prove coverage because a newer item can appear on an earlier page.
