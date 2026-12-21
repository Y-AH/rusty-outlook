//! Only this step dispatches a mutation. The worker retries reconciliation
//! reads independently of the result of this step.
use super::*;
use outlook_web::{MoveConversation, SetFlag, SetRead};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Mutation {
    SetRead(SetRead),
    Move(MoveConversation),
    SetFlag(SetFlag),
}

impl Mutation {
    pub(super) fn dispatch(&self, session: &mut Session, mail: &Mailbox) -> Result<(), Error> {
        match self {
            Self::SetRead(change) => session.set_read(mail, change),
            Self::Move(change) => session.move_conversation(mail, change),
            Self::SetFlag(change) => session.set_flag(mail, change),
        }
    }

    pub(super) fn invalidate(&self, mail: &mut Mailbox) -> Action {
        match self {
            Self::SetRead(change) => {
                if let [id] = change.conversations() {
                    if mail.thread(id).is_some() {
                        mail.thread_mut(id.clone()).sync_state = None;
                    }
                    Action::Refresh(Some(id.clone()))
                } else {
                    for id in change.conversations() {
                        mail.invalidate_thread(id);
                    }
                    Action::Refresh(None)
                }
            }
            Self::Move(change) => {
                mail.invalidate_thread(&change.conversation);
                mail.restore_view(&change.destination, Vec::new(), Default::default());
                Action::Refresh(None)
            }
            Self::SetFlag(change) => {
                if mail.thread(&change.conversation).is_some() {
                    mail.thread_mut(change.conversation.clone()).sync_state = None;
                }
                Action::Refresh(Some(change.conversation.clone()))
            }
        }
    }

    pub(super) fn reconcile(
        &self,
        mail: &mut Mailbox,
        source: &mut Source,
    ) -> Result<&'static str, Error> {
        let unknown = "Change not confirmed. Check the refreshed mailbox.";
        match self {
            Self::SetRead(change) => Ok(if change.confirmed(mail) {
                "Read status updated"
            } else {
                unknown
            }),
            Self::SetFlag(change) => Ok(if change.confirmed(mail) {
                "Flag updated"
            } else {
                unknown
            }),
            Self::Move(change) => {
                let origin = mail.active_folder().ok_or(Error::Identity)?;
                let absent = origin.index_of(&change.conversation).is_none();
                let id = origin.id.clone();
                let page = source.page(&change.destination, &Position::Offset(0))?;
                let present = page.rows.iter().any(|r| r.id == change.conversation);
                if !mail.select_folder(&change.destination) {
                    return Err(Error::Identity);
                }
                mail.replace_page(page.rows, page.next);
                mail.select_folder(&id);
                // A long destination might not show the moved row on page
                // one. Never fabricate confirmation or reuse old identifiers.
                Ok(if absent && present {
                    "Conversation moved"
                } else {
                    unknown
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_drop_obsolete_thread_and_destination_checkpoints() {
        let mut mail = demo::mailbox(false);
        let destination = "archive".parse().unwrap();
        let conversation = mail.active_folder().unwrap().rows()[0].id.clone();
        assert!(mail.thread(&conversation).is_some());
        assert!(!mail.folder(&destination).unwrap().rows().is_empty());
        let action = Mutation::Move(MoveConversation {
            conversation: conversation.clone(),
            destination: destination.clone(),
            role: outlook_web::FolderRole::Archive,
        });
        assert_eq!(action.invalidate(&mut mail), Action::Refresh(None));
        assert!(mail.thread(&conversation).is_none());
        let folder = mail.folder(&destination).unwrap();
        assert!(folder.rows().is_empty());
        assert_eq!(folder.checkpoint().next, Some(Position::Offset(0)));
    }
}
