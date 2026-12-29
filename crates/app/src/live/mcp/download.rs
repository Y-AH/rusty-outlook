//! A download is always a separate tool call. Neither the client nor a
//! message can choose the output directory or replace an existing file.
use super::*;
use outlook_web::{Transfer, TransferResult, safe_name};
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub(super) const UNAVAILABLE: &str =
    "Attachment downloads require a connected mailbox with full reads or a supported demo.";
const MISSING: &str =
    "File unavailable. Read the message again and select a downloadable attachment.";
const SAVE: &str = "Could not save the file in Downloads.";
const SIZE: &str = "Attachment exceeds the 25 MiB limit.";

impl ReadContext<'_> {
    pub(super) fn can_download(&self) -> bool {
        let access = match &*self.source {
            Source::Browser(session) => session.capabilities(),
            Source::Synthetic(_) => self.access,
            Source::OfflineCache => return false,
        };
        !self.stale
            && !self.mode.startup_page
            && access.lists == Access::Verified
            && access.threads != Access::Unavailable
            && access.items != Access::Unavailable
            && self.downloads.is_some()
    }

    pub(super) fn download(
        &mut self,
        snapshot: &Mailbox,
        conversation: &ConversationId,
        item: &Item,
        id: AttachmentId,
        current: impl Fn() -> bool,
    ) -> Result<Value, Failure> {
        if !self.can_download() {
            return Err(UNAVAILABLE.into());
        }
        let mut matching = item
            .details
            .attachments
            .iter()
            .flatten()
            .filter(|file| file.id.as_ref() == Some(&id));
        let file = matching.next().ok_or(MISSING)?;
        if matching.next().is_some() || item.folder.is_none() {
            return Err(MISSING.into());
        }
        if file.size.is_some_and(|n| n > MAX_ATTACHMENT_BYTES) {
            return Err(SIZE.into());
        }
        if !current() {
            return Err(Error::Cancelled.into());
        }
        let root = self.downloads.as_deref().ok_or(SAVE)?;
        fs::create_dir_all(root).map_err(|_| SAVE)?;
        let dir = tempfile::Builder::new()
            .prefix("Rusty-Outlook-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(root)
            .map_err(|_| SAVE)?;
        let name = safe_name(&file.name);
        let path = dir.path().join(&name);
        let local = path.to_str().ok_or(SAVE)?;
        match &mut *self.source {
            Source::Browser(session) => {
                let request = Transfer::Download(
                    conversation.clone(),
                    item.id.clone(),
                    id.clone(),
                    path.clone(),
                );
                match session.transfer(snapshot, &request, || !current())? {
                    TransferResult::Downloaded => (),
                    TransferResult::Size => return Err(SIZE.into()),
                    TransferResult::Cancelled => return Err(Error::Cancelled.into()),
                    TransferResult::Exists => return Err(SAVE.into()),
                    TransferResult::Failed
                    | TransferResult::Uncertain
                    | TransferResult::Changed(_) => return Err(MISSING.into()),
                }
            }
            Source::Synthetic(_) if item.id.as_str() == "p1" && id.as_str() == "proof-notes" => {
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .map_err(|_| SAVE)?;
                output.write_all(demo::PROOF_FILE).map_err(|_| SAVE)?;
                output.sync_all().map_err(|_| SAVE)?;
            }
            Source::Synthetic(_) | Source::OfflineCache => return Err(UNAVAILABLE.into()),
        }
        let size = path.metadata().map_err(|_| SAVE)?.len();
        if !current() {
            return Err(Error::Cancelled.into());
        }
        // Keeping the directory is the commit point. Any earlier error or
        // cancellation drops the directory and its contents.
        let _ = dir.keep();
        Ok(json!({
            "item_id": item.id.as_str(), "attachment_id": id.as_str(),
            "path": local, "name": name, "size": size, "content_type": file.content_type
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::path::Path;

    #[test]
    fn attachment_downloads_are_explicit_private_and_bound_to_the_item() {
        let root = tempfile::tempdir().unwrap();
        let provider = Provider::open(Config::parse(false, "mcp").unwrap()).unwrap();
        let mut mail = provider.fixture();
        mail.select_folder(&"archive".parse().unwrap());
        let mut source = Source::Synthetic(provider);
        let mut mode = Mode::default();
        mode.access.lists = Access::Verified;
        let mut reader = Reader::new(crate::mcp::Hub::new().0.start());
        reader.downloads = Some(root.path().to_owned());
        let mut call =
            |name: &str, args| reader.call(name, args, &mut source, &mail, &mode, || true);
        let item = call("mail_read", json!({"item_id":"p1"})).unwrap();
        let thread = call("mail_thread", json!({"conversation_id":"proof"})).unwrap();
        assert_eq!(thread["messages"][0]["attachments"], item["attachments"]);
        let file = &item["attachments"][0];
        assert_eq!(file["downloadable"], true);
        let args = json!({"item_id":item["item_id"],"attachment_id":file["attachment_id"]});
        let tool = "mail_download_attachment";
        for invalid in [
            json!({"item_id":"p1","attachment_id":"proof-notes","path":"../escape"}),
            json!({"item_id":"p1","attachment_id":"PROOF-NOTES"}),
            json!({"item_id":"d1","attachment_id":"proof-notes"}),
            json!({"item_id":"p1","attachment_id":""}),
            json!({"item_id":"p1","url":"https://files.example.invalid/"}),
        ] {
            assert!(call(tool, invalid).is_err());
        }
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
        let first = call(tool, args.clone()).unwrap();
        let second = call(tool, args).unwrap();
        assert_ne!(first["path"], second["path"]);
        for saved in [first, second] {
            let path = Path::new(saved["path"].as_str().unwrap());
            let parent = path.parent().unwrap();
            assert_eq!(parent.parent(), Some(root.path()));
            assert_eq!(saved["name"], "proof-notes.txt");
            assert_eq!(saved["size"], demo::PROOF_FILE.len());
            assert_eq!(fs::read(path).unwrap(), demo::PROOF_FILE);
            assert_eq!(parent.metadata().unwrap().permissions().mode() & 0o077, 0);
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o177, 0);
            assert!(saved.get("body").is_none() && saved.get("content").is_none());
        }
        assert_eq!(mail.active_folder().unwrap().id.as_str(), "archive");
        assert_eq!(
            mail.folder(&"inbox".parse().unwrap()).unwrap().unread,
            Some(3)
        );
    }

    #[test]
    fn attachment_downloads_never_publish_on_cancellation_or_limited_access() {
        let root = tempfile::tempdir().unwrap();
        let provider = Provider::open(Config::parse(false, "mcp").unwrap()).unwrap();
        let mail = provider.fixture();
        let mut source = Source::Synthetic(provider);
        let mut mode = Mode::default();
        mode.access.lists = Access::Verified;
        let mut reader = Reader::new(crate::mcp::Hub::new().0.start());
        reader.downloads = Some(root.path().to_owned());
        let args = json!({"item_id":"p1","attachment_id":"proof-notes"});
        let tool = "mail_download_attachment";
        let first = Cell::new(true);
        let cancelled = reader.call(tool, args.clone(), &mut source, &mail, &mode, || {
            first.replace(false)
        });
        assert!(matches!(cancelled, Err(Failure::Web(Error::Cancelled))));
        for limited in ["startup", "items", "offline"] {
            mode.startup_page = limited == "startup";
            mode.access.items = if limited == "items" {
                Access::Unavailable
            } else {
                Access::Verified
            };
            if limited == "offline" {
                source = Source::OfflineCache;
            }
            let status = reader
                .call("mail_status", json!({}), &mut source, &mail, &mode, || true)
                .unwrap();
            assert_eq!(status["attachment_downloads"], false);
            assert!(matches!(
                reader.call(tool, args.clone(), &mut source, &mail, &mode, || true),
                Err(Failure::Tool(UNAVAILABLE))
            ));
        }
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }
}
