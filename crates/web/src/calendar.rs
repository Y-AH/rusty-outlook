//! Typed Exchange calendar reads, RSVPs and personal event creation.
//! Matches the 2026-12-21 `outlook.cloud.microsoft` and `outlook.office.com`
//! calendar service shapes.

use outlook_core::{
    FolderId, ItemId,
    calendar::{CalendarEvent, CalendarFolder, EventResponse, NewCalendarEvent, Rsvp},
};
use serde_json::{Value, json};

use crate::{Error, Result, Service, Session, Transport};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalendarCommand {
    LoadRange {
        start: String,
        end: String,
    },
    Respond {
        event: ItemId,
        rsvp: Rsvp,
        notify: bool,
    },
    Create(NewCalendarEvent),
}

pub enum CalendarResult {
    Loaded {
        folders: Vec<CalendarFolder>,
        events: Vec<CalendarEvent>,
    },
    Responded,
    Created(ItemId),
}

fn cal_request(action: &str, body: Value) -> Value {
    json!({
        "action": action,
        "path": format!("/owa/service.svc?action={action}&app=Mail"),
        "body": {
            "__type": format!("{action}JsonRequest:#Exchange"),
            "Header": {
                "__type": "JsonRequestHeaders:#Exchange",
                "RequestServerVersion": "V2018_01_08",
                "TimeZoneContext": {
                    "__type": "TimeZoneContext:#Exchange",
                    "TimeZoneDefinition": {
                        "__type": "TimeZoneDefinitionType:#Exchange",
                        "Id": "UTC"
                    }
                }
            },
            "Body": body
        }
    })
}

fn folders_request() -> Value {
    json!({
        "action": "GetCalendarFoldersV2",
        "path": "/owa/service.svc?action=GetCalendarFoldersV2&app=Mail",
        "body": {
            "__type": "GetCalendarFoldersV2JsonRequest:#Exchange",
            "Header": {
                "__type": "JsonRequestHeaders:#Exchange",
                "RequestServerVersion": "V2018_01_08",
                "TimeZoneContext": {
                    "__type": "TimeZoneContext:#Exchange",
                    "TimeZoneDefinition": {
                        "__type": "TimeZoneDefinitionType:#Exchange",
                        "Id": "UTC"
                    }
                }
            },
            "Body": {}
        }
    })
}

fn view_request(folder: &FolderId, start: &str, end: &str) -> Value {
    cal_request(
        "GetCalendarView",
        json!({
            "__type": "GetCalendarViewRequest:#Exchange",
            "CalendarId": {
                "__type": "TargetFolderId:#Exchange",
                "BaseFolderId": {
                    "__type": "FolderId:#Exchange",
                    "Id": folder.as_str()
                }
            },
            "RangeStart": start,
            "RangeEnd": end,
            "ClientSupportsIrm": false,
            "OptimizeExtendedPropertyLoading": true
        }),
    )
}

fn respond_request(event: &ItemId, rsvp: Rsvp, notify: bool) -> Value {
    let response = match rsvp {
        Rsvp::Accept => "Accept",
        Rsvp::Tentative => "Tentative",
        Rsvp::Decline => "Decline",
    };
    cal_request(
        "RespondToCalendarEvent",
        json!({
            "__type": "RespondToCalendarEventRequest:#Exchange",
            "EventId": {
                "__type": "ItemId:#Exchange",
                "Id": event.as_str()
            },
            "Response": response,
            "SendResponse": notify,
            "ProposedStartTime": "",
            "ProposedEndTime": "",
            "Attendance": 0,
            "Mode": 0
        }),
    )
}

fn create_request(event: &NewCalendarEvent) -> Value {
    let mut item = json!({
        "__type": "CalendarItem:#Exchange",
        "Subject": event.subject.trim(),
        "Start": event.start,
        "End": event.end,
        "StartTimeZoneId": "UTC",
        "EndTimeZoneId": "UTC",
        "IsAllDayEvent": false,
        "Sensitivity": "Normal",
        "Body": {
            "__type": "BodyContentType:#Exchange",
            "BodyType": "Text",
            "Value": event.body
        }
    });
    if !event.location.trim().is_empty() {
        item["Locations"] = json!([{
            "__type": "EnhancedLocationType:#Exchange",
            "DisplayName": event.location.trim()
        }]);
    }
    cal_request(
        "CreateCalendarEvent",
        json!({
            "__type": "CreateItemRequest:#Exchange",
            "SavedItemFolderId": {
                "__type": "TargetFolderId:#Exchange",
                "BaseFolderId": {
                    "__type": "FolderId:#Exchange",
                    "Id": event.folder_id.as_str()
                }
            },
            // Personal event only; never email external attendees automatically.
            "SendMeetingInvitations": "SendToNone",
            "ClientSupportsIrm": false,
            "ItemShape": {
                "__type": "ItemResponseShape:#Exchange",
                "BaseShape": "IdOnly"
            },
            "Items": [item]
        }),
    )
}

fn parse_folders(data: &Value) -> Result<Vec<CalendarFolder>> {
    let list = data["CalendarFolders"]
        .as_array()
        .or_else(|| data["Body"]["CalendarFolders"].as_array())
        .ok_or(Error::Protocol)?;
    let mut folders = Vec::new();
    for entry in list {
        let Some(id_str) = entry["FolderId"]["Id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let Ok(id) = id_str.parse::<FolderId>() else {
            continue;
        };
        let name = entry["DisplayName"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Calendar")
            .to_owned();
        folders.push(CalendarFolder { id, name });
    }
    if folders.is_empty() {
        return Err(Error::Protocol);
    }
    Ok(folders)
}

fn parse_events(data: &Value, fallback_folder: &FolderId) -> Result<Vec<CalendarEvent>> {
    let body = &data["Body"];
    if body["ResponseClass"] != "Success" || body["ResponseCode"] != "NoError" {
        return Err(Error::Protocol);
    }
    let items = body["Items"].as_array().ok_or(Error::Protocol)?;
    let mut events = Vec::new();
    for it in items {
        let Some(id) = it["ItemId"]["Id"]
            .as_str()
            .and_then(|s| s.parse::<ItemId>().ok())
        else {
            continue;
        };
        let folder_id = it["ParentFolderId"]["Id"]
            .as_str()
            .and_then(|s| s.parse::<FolderId>().ok())
            .unwrap_or_else(|| fallback_folder.clone());
        let response = match it["ResponseType"].as_str() {
            Some("Organizer") => EventResponse::Organizer,
            Some("Tentative") => EventResponse::Tentative,
            Some("Accept") => EventResponse::Accept,
            Some("Decline") => EventResponse::Decline,
            Some("NoResponseReceived") => EventResponse::NoResponseReceived,
            _ => EventResponse::Unknown,
        };
        let location = it["Location"]["DisplayName"]
            .as_str()
            .or_else(|| it["Locations"][0]["DisplayName"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let organizer = it["Organizer"]["Mailbox"]["Name"]
            .as_str()
            .or_else(|| it["Organizer"]["Mailbox"]["EmailAddress"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        events.push(CalendarEvent {
            id,
            folder_id,
            subject: it["Subject"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("(No title)")
                .to_owned(),
            start: it["Start"].as_str().unwrap_or_default().to_owned(),
            end: it["End"].as_str().unwrap_or_default().to_owned(),
            all_day: it["IsAllDayEvent"].as_bool().unwrap_or(false),
            cancelled: it["IsCancelled"].as_bool().unwrap_or(false),
            is_meeting: it["IsMeeting"].as_bool().unwrap_or(false),
            is_organizer: it["IsOrganizer"].as_bool().unwrap_or(false),
            response,
            location,
            organizer,
            preview: it["Preview"].as_str().unwrap_or_default().to_owned(),
        });
    }
    events.sort_by(|a, b| a.start.cmp(&b.start).then(a.subject.cmp(&b.subject)));
    Ok(events)
}

impl<T: Transport> Service<T> {
    pub(crate) fn calendar(&mut self, command: &CalendarCommand) -> Result<CalendarResult> {
        self.verify()?;
        match command {
            CalendarCommand::LoadRange { start, end } => {
                let raw_folders = self.transport.calendar(folders_request(), false)?;
                let folders = parse_folders(&raw_folders)?;
                let primary = &folders[0].id;
                let raw_view = self
                    .transport
                    .calendar(view_request(primary, start, end), false)?;
                let events = parse_events(&raw_view, primary)?;
                Ok(CalendarResult::Loaded { folders, events })
            }
            CalendarCommand::Respond {
                event,
                rsvp,
                notify,
            } => {
                let reply = self
                    .transport
                    .calendar(respond_request(event, *rsvp, *notify), true)?;
                if reply["Body"]["ResponseClass"] != "Success"
                    || reply["Body"]["ResponseCode"] != "NoError"
                {
                    return Err(Error::WriteUnconfirmed);
                }
                Ok(CalendarResult::Responded)
            }
            CalendarCommand::Create(event) => {
                if !event.valid() {
                    return Err(Error::Checkpoint);
                }
                let reply = self.transport.calendar(create_request(event), true)?;
                let msg = reply["Body"]["ResponseMessages"]["Items"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .ok_or(Error::WriteUnconfirmed)?;
                if msg["ResponseClass"] != "Success" || msg["ResponseCode"] != "NoError" {
                    return Err(Error::WriteUnconfirmed);
                }
                let id = msg["Items"][0]["ItemId"]["Id"]
                    .as_str()
                    .and_then(|s| s.parse::<ItemId>().ok())
                    .ok_or(Error::WriteUnconfirmed)?;
                Ok(CalendarResult::Created(id))
            }
        }
    }
}

impl Session {
    pub fn calendar(&mut self, command: &CalendarCommand) -> Result<CalendarResult> {
        self.service.calendar(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{page, startup};

    struct CalTransport {
        replies: std::collections::VecDeque<Value>,
        seen: Vec<(Value, bool)>,
    }

    impl Transport for CalTransport {
        fn read(&mut self, read: crate::wire::Read<'_>) -> Result<Value> {
            match read {
                crate::wire::Read::Startup => Ok(startup()),
                crate::wire::Read::Page(..) => Ok(page()),
                _ => panic!("unexpected read"),
            }
        }

        fn calendar(&mut self, request: Value, is_write: bool) -> Result<Value> {
            self.seen.push((request, is_write));
            Ok(self.replies.pop_front().expect("expected calendar reply"))
        }
    }

    #[test]
    fn loads_calendar_view_responds_to_invites_and_creates_personal_events() {
        let folders_reply = json!({
            "CalendarFolders": [{
                "DisplayName": "Calendar",
                "FolderId": {"Id": "Cal1"}
            }],
            "WasSuccessful": true
        });
        let view_reply = json!({
            "Body": {
                "ResponseClass": "Success",
                "ResponseCode": "NoError",
                "Items": [{
                    "ItemId": {"Id": "Ev1"},
                    "ParentFolderId": {"Id": "Cal1"},
                    "Subject": "Architecture sync",
                    "Start": "2026-12-21T09:00:00+03:00",
                    "End": "2026-12-21T09:30:00+03:00",
                    "IsAllDayEvent": false,
                    "IsCancelled": false,
                    "IsMeeting": true,
                    "IsOrganizer": false,
                    "ResponseType": "NoResponseReceived",
                    "Location": {"DisplayName": "Room 4"},
                    "Organizer": {"Mailbox": {"Name": "Sam Rivera"}},
                    "Preview": "Agenda attached"
                }]
            }
        });
        let rsvp_reply = json!({
            "Body": {"ResponseClass": "Success", "ResponseCode": "NoError"}
        });
        let create_reply = json!({
            "Body": {
                "ResponseMessages": {
                    "Items": [{
                        "__type": "ItemInfoResponseMessage:#Exchange",
                        "ResponseClass": "Success",
                        "ResponseCode": "NoError",
                        "Items": [{"ItemId": {"Id": "Ev2"}}]
                    }]
                }
            }
        });

        let transport = CalTransport {
            replies: [folders_reply, view_reply, rsvp_reply, create_reply].into(),
            seen: Vec::new(),
        };
        let (mut service, _) = Service::connect(transport).unwrap();

        let CalendarResult::Loaded { folders, events } = service
            .calendar(&CalendarCommand::LoadRange {
                start: "2026-12-21T00:00:00.000".into(),
                end: "2026-12-28T23:59:59.999".into(),
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].id.as_str(), "Cal1");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].subject, "Architecture sync");
        assert_eq!(events[0].location.as_deref(), Some("Room 4"));
        assert_eq!(events[0].response, EventResponse::NoResponseReceived);

        assert!(matches!(
            service.calendar(&CalendarCommand::Respond {
                event: "Ev1".parse().unwrap(),
                rsvp: Rsvp::Accept,
                notify: true,
            }),
            Ok(CalendarResult::Responded)
        ));

        let new_ev = NewCalendarEvent {
            folder_id: "Cal1".parse().unwrap(),
            subject: "Focus block".into(),
            start: "2026-12-22T10:00:00".into(),
            end: "2026-12-22T11:00:00".into(),
            location: "Desk".into(),
            body: "Deep work".into(),
        };
        let CalendarResult::Created(created_id) =
            service.calendar(&CalendarCommand::Create(new_ev)).unwrap()
        else {
            panic!()
        };
        assert_eq!(created_id.as_str(), "Ev2");
        assert!(!service.transport.seen[0].1);
        assert!(!service.transport.seen[1].1);
        assert!(service.transport.seen[2].1);
        assert!(service.transport.seen[3].1);
        assert_eq!(
            service.transport.seen[3].0["body"]["Body"]["SendMeetingInvitations"],
            "SendToNone"
        );
    }
}
