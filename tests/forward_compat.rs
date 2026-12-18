//! Values the spec does not list yet are preserved instead of rejected.

use mistral_sdk::{ChatCompletionChoiceFinishReason, ContentChunk};

#[test]
fn unknown_enum_value_becomes_custom() {
    let known: ChatCompletionChoiceFinishReason = serde_json::from_str(r#""stop""#).unwrap();
    assert_eq!(known, ChatCompletionChoiceFinishReason::Stop);

    let unknown: ChatCompletionChoiceFinishReason =
        serde_json::from_str(r#""content_filter""#).unwrap();
    assert_eq!(
        unknown,
        ChatCompletionChoiceFinishReason::Custom("content_filter".to_string())
    );
    assert_eq!(
        serde_json::to_string(&unknown).unwrap(),
        r#""content_filter""#
    );
}

#[test]
fn unknown_union_tag_becomes_unknown() {
    let known: ContentChunk =
        serde_json::from_value(serde_json::json!({ "type": "text", "text": "hi" })).unwrap();
    assert!(matches!(known, ContentChunk::TextChunk(chunk) if chunk.text == "hi"));

    let body = serde_json::json!({ "type": "hologram", "frames": 3 });
    let unknown: ContentChunk = serde_json::from_value(body.clone()).unwrap();
    assert!(matches!(&unknown, ContentChunk::Unknown(value) if *value == body));
    assert_eq!(serde_json::to_value(&unknown).unwrap(), body);
}
