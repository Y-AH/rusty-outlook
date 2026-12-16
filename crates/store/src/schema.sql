CREATE TABLE snapshots (
    id INTEGER PRIMARY KEY,
    account TEXT NOT NULL, mailbox TEXT NOT NULL, view TEXT NOT NULL,
    active TEXT NOT NULL, synced INTEGER,
    UNIQUE(account,mailbox,view)
);
CREATE TABLE folders (
    scope INTEGER NOT NULL REFERENCES snapshots ON DELETE CASCADE,
    folder TEXT NOT NULL, name TEXT, parent TEXT, unread INTEGER,
    checkpoint TEXT NOT NULL,
    UNIQUE(scope,folder)
);
CREATE TABLE summaries (
    scope INTEGER NOT NULL, folder TEXT NOT NULL, conversation TEXT NOT NULL,
    subject TEXT NOT NULL, sender TEXT NOT NULL, received INTEGER NOT NULL,
    preview TEXT NOT NULL, unread INTEGER NOT NULL, global_unread INTEGER NOT NULL,
    attachments INTEGER NOT NULL,
    UNIQUE(scope,folder,conversation),
    FOREIGN KEY(scope,folder) REFERENCES folders(scope,folder) ON DELETE CASCADE
);
CREATE TABLE threads (
    scope INTEGER NOT NULL REFERENCES snapshots ON DELETE CASCADE,
    conversation TEXT NOT NULL, unsupported INTEGER NOT NULL, truncated INTEGER NOT NULL,
    UNIQUE(scope,conversation)
);
CREATE TABLE items (
    scope INTEGER NOT NULL, conversation TEXT NOT NULL, item TEXT NOT NULL,
    folder TEXT, sender TEXT, preview TEXT,
    UNIQUE(scope,conversation,item),
    FOREIGN KEY(scope,conversation) REFERENCES threads(scope,conversation) ON DELETE CASCADE
);
CREATE TABLE bodies (
    scope INTEGER NOT NULL, conversation TEXT NOT NULL, item TEXT NOT NULL,
    representation TEXT NOT NULL, format TEXT NOT NULL, content TEXT NOT NULL,
    UNIQUE(scope,conversation,item,representation),
    FOREIGN KEY(scope,conversation,item) REFERENCES items(scope,conversation,item) ON DELETE CASCADE
);
PRAGMA user_version = 1;
