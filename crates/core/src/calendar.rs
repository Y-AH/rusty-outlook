//! Pure calendar domain types shared across adapters and desktop views.

use crate::{FolderId, ItemId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFolder {
    pub id: FolderId,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EventResponse {
    #[default]
    Unknown,
    Organizer,
    Tentative,
    Accept,
    Decline,
    NoResponseReceived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rsvp {
    Accept,
    Tentative,
    Decline,
}

impl Rsvp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Accept => "Accept",
            Self::Tentative => "Tentative",
            Self::Decline => "Decline",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub id: ItemId,
    pub folder_id: FolderId,
    pub subject: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub cancelled: bool,
    pub is_meeting: bool,
    pub is_organizer: bool,
    pub response: EventResponse,
    pub location: Option<String>,
    pub organizer: Option<String>,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCalendarEvent {
    pub folder_id: FolderId,
    pub subject: String,
    pub start: String,
    pub end: String,
    pub location: String,
    pub body: String,
}

impl NewCalendarEvent {
    pub fn valid(&self) -> bool {
        !self.subject.trim().is_empty()
            && self.start.len() >= 19
            && self.end.len() >= 19
            && self.end > self.start
    }
}
