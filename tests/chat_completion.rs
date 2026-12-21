//! Wire-format checks for the generated chat completion types.

use mistral_rs::{
    AssistantMessageContent, ChatCompletionRequest, ChatCompletionRequestMessagesItemUnion,
    ChatCompletionResponse, UserMessage, UserMessageContent,
};

#[test]
fn request_serializes_to_the_documented_shape() {
    let request = ChatCompletionRequest::new(
        vec![ChatCompletionRequestMessagesItemUnion::UserMessage(
            UserMessage {
                content: Some(UserMessageContent::String("Hello".into())),
                role: None,
            },
        )],
        "mistral-small-latest".to_string(),
    );

    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        serde_json::json!({
            "model": "mistral-small-latest",
            "messages": [{ "role": "user", "content": "Hello" }],
        })
    );
}

#[test]
fn a_union_converts_from_the_type_of_a_variant() {
    let message = UserMessage {
        // From `&str`, for the variant that is a `String`.
        content: Some("Hello".into()),
        role: None,
    };
    let message: ChatCompletionRequestMessagesItemUnion = message.into();

    assert_eq!(
        serde_json::to_value(&message).unwrap(),
        serde_json::json!({ "role": "user", "content": "Hello" })
    );
}

#[test]
fn response_deserializes_without_a_data_field() {
    let body = serde_json::json!({
        "id": "cmpl-e5cc70bb28c444948073e77776eb30ef",
        "object": "chat.completion",
        "created": 1702256327,
        "model": "mistral-small-latest",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "Hi there!", "tool_calls": null },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 16, "completion_tokens": 34, "total_tokens": 50 }
    });

    let response: ChatCompletionResponse = serde_json::from_value(body).unwrap();
    let message = response.choices[0].message.as_ref().unwrap();
    match message.content.as_ref().unwrap().as_ref().unwrap() {
        AssistantMessageContent::String(text) => assert_eq!(text, "Hi there!"),
        other => panic!("unexpected content: {other:?}"),
    }
    assert_eq!(response.usage.total_tokens, 50);
}
