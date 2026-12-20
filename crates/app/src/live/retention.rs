//! Bound live conversation content independently of the synthetic store.
//! Snapshots share immutable threads. Evict whole threads together with
//! their sync state so the next opening requests a complete replacement.
use super::*;
use outlook_core::{Body, Thread};
use std::collections::VecDeque;

const THREAD_LIMIT: usize = 32;
const BODY_BUDGET: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Retention(VecDeque<ConversationId>);

fn body_bytes(thread: &Thread) -> usize {
    thread
        .items()
        .iter()
        .flat_map(|item| [item.unique_body(), item.normalized_body()])
        .flatten()
        .map(|body| match body {
            Body::Text(s) | Body::Html(s) => s.len(),
        })
        .sum()
}

impl Retention {
    pub(super) fn apply(&mut self, candidate: &mut Mailbox, action: &Action) {
        let id = match action {
            Action::Thread(id) | Action::Retry(id, _) | Action::Refresh(Some(id)) => id,
            _ => return,
        };
        self.retain_recent(candidate, id, THREAD_LIMIT, BODY_BUDGET);
    }

    fn retain_recent(
        &mut self,
        mail: &mut Mailbox,
        current: &ConversationId,
        limit: usize,
        budget: usize,
    ) {
        self.0
            .retain(|id| id != current && mail.thread(id).is_some());
        if mail.thread(current).is_some() {
            self.0.push_back(current.clone());
        }
        let mut total: usize = mail.threads().map(|(_, t)| body_bytes(t)).sum();
        // Leave the current conversation readable even if it alone is larger
        // than the budget. Superseded views drop their references on publish.
        while self.0.len() > 1 && (self.0.len() > limit || total > budget) {
            let id = self.0.pop_front().unwrap();
            if let Some(thread) = mail.thread(&id) {
                total -= body_bytes(thread);
                mail.invalidate_thread(&id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evict_old_content_and_checkpoints_but_keep_rows_and_the_visible_thread() {
        let source = demo::mailbox(false);
        let mut mail = source.clone();
        let ids: Vec<_> = source.threads().map(|(id, _)| id.clone()).collect();
        for id in &ids {
            mail.invalidate_thread(id);
        }
        let mut cache = Retention::default();
        let mut open = |mail: &mut Mailbox, i: usize, limit: usize, budget: usize| {
            let id = &ids[i];
            *mail.thread_mut(id.clone()) = source.thread(id).unwrap().clone();
            mail.thread_mut(id.clone()).sync_state = Some("synthetic".into());
            cache.retain_recent(mail, id, limit, budget);
        };
        open(&mut mail, 0, 2, usize::MAX);
        open(&mut mail, 1, 2, usize::MAX);
        open(&mut mail, 0, 2, usize::MAX);
        open(&mut mail, 2, 2, usize::MAX);
        assert!(mail.thread(&ids[1]).is_none());
        assert_eq!(
            mail.thread(&ids[0]).unwrap().sync_state.as_deref(),
            Some("synthetic")
        );
        let large = ids
            .iter()
            .position(|id| body_bytes(source.thread(id).unwrap()) > 0)
            .unwrap();
        let old = mail.clone();
        open(&mut mail, large, 2, 0);
        assert!(mail.thread(&ids[large]).is_some());
        assert_eq!(mail.threads().count(), 1);
        assert_eq!(old.threads().count(), 2);
        assert_eq!(
            source.active_folder().unwrap().rows(),
            mail.active_folder().unwrap().rows()
        );
    }
}
