use outlook_core::{Body, Change, ItemId, ItemUpdate, ReadingText, Thread};

fn update(id: &str) -> ItemUpdate {
    ItemUpdate {
        id: id.parse().unwrap(),
        folder: None,
        sender: None,
        preview: None,
        unique_body: Change::Omitted,
        normalized_body: Change::Omitted,
    }
}

#[test]
fn replay_preserves_omitted_fields_and_removes_only_the_explicit_body() {
    let mut thread = Thread::default();
    thread.merge([Ok(ItemUpdate {
        folder: Some("Inbox".parse().unwrap()),
        sender: Some("Lee".into()),
        unique_body: Change::Set(Body::Text("Latest reply".into())),
        normalized_body: Change::Set(Body::Text("Full message".into())),
        ..update("A")
    })]);
    for _ in 0..2 {
        thread.merge([Ok(ItemUpdate {
            preview: Some("Short excerpt".into()),
            ..update("A")
        })]);
    }
    assert_eq!(thread.items().len(), 1);
    let item = &thread.items()[0];
    assert_eq!(item.folder.as_ref().unwrap().as_str(), "Inbox");
    assert_eq!(item.sender.as_deref(), Some("Lee"));
    assert_eq!(item.preview.as_deref(), Some("Short excerpt"));
    assert_eq!(item.reading_text(), ReadingText::Unique("Latest reply"));
    thread.merge([Ok(ItemUpdate {
        unique_body: Change::Remove,
        ..update("A")
    })]);
    assert_eq!(
        thread.items()[0].reading_text(),
        ReadingText::Normalized("Full message")
    );
    thread.merge([Ok(ItemUpdate {
        normalized_body: Change::Remove,
        ..update("A")
    })]);
    assert_eq!(
        thread.items()[0].reading_text(),
        ReadingText::Preview("Short excerpt")
    );
}

#[test]
fn a_mixed_batch_retries_failed_items_without_discarding_previous_successes() {
    let mut thread = Thread::default();
    let b: ItemId = "B".parse().unwrap();
    for _ in 0..2 {
        thread.merge([Ok(update("A")), Err(b.clone())]);
    }
    assert_eq!(thread.items().len(), 1);
    assert_eq!(thread.failed(), [b]);
    thread.merge([Err("A".parse().unwrap()), Ok(update("B"))]);
    assert_eq!(thread.items().len(), 2);
    assert_eq!(thread.failed(), ["A".parse().unwrap()]);
    thread.merge([Ok(update("A"))]);
    assert!(thread.failed().is_empty());
    assert_eq!(thread.items().len(), 2);
}

#[test]
fn html_tracking_urls_never_reach_the_reader_and_plain_urls_stay_text() {
    let html = r#"<img src="https://track.invalid/open?id=42">
        <style>@import "//track.invalid/font";</style>
        <img src="cid:logo"><script src="https://track.invalid/js"></script>"#;
    let mut thread = Thread::default();
    thread.merge([Ok(ItemUpdate {
        unique_body: Change::Set(Body::Html(html.into())),
        normalized_body: Change::Set(Body::Html(html.into())),
        ..update("A")
    })]);
    assert_eq!(thread.items()[0].reading_text(), ReadingText::Unavailable);
    thread.merge([Ok(ItemUpdate {
        preview: Some("Excerpt".into()),
        ..update("A")
    })]);
    assert_eq!(
        thread.items()[0].reading_text(),
        ReadingText::Preview("Excerpt")
    );
    let text = "See https://track.invalid/unique-link";
    thread.merge([Ok(ItemUpdate {
        normalized_body: Change::Set(Body::Text(text.into())),
        ..update("A")
    })]);
    assert_eq!(
        thread.items()[0].reading_text(),
        ReadingText::Normalized(text)
    );
}

#[test]
fn blank_text_and_html_do_not_mask_readable_text_or_count_as_cached_bodies() {
    let mut t = Thread::default();
    t.merge([Ok(ItemUpdate {
        unique_body: Change::Set(Body::Text(" \r\n".into())),
        normalized_body: Change::Set(Body::Html("<p>text</p>".into())),
        preview: Some("Excerpt".into()),
        ..update("one")
    })]);
    assert!(t.cached_bodies().is_empty());
    assert_eq!(t.items()[0].reading_text(), ReadingText::Preview("Excerpt"));
    t.merge([Ok(ItemUpdate {
        normalized_body: Change::Set(Body::Text("Full".into())),
        ..update("one")
    })]);
    assert_eq!(t.items()[0].reading_text(), ReadingText::Normalized("Full"));
}
