//! Chat completion, first buffered and then streamed.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example chat
//! ```

use futures_util::StreamExt;
use mistral_sdk::{
    AssistantMessageContent, ChatCompletionRequestMessagesItemUnion, CompletionChunk,
    DeltaMessageContent, HttpClient, UserMessage, UserMessageContent,
};

const MODEL: &str = "mistral-small-latest";

fn user(text: &str) -> ChatCompletionRequestMessagesItemUnion {
    ChatCompletionRequestMessagesItemUnion::UserMessage(UserMessage {
        content: Some(UserMessageContent::String(text.to_string())),
        role: None,
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = HttpClient::new().with_api_key(std::env::var("MISTRAL_API_KEY")?);

    // Buffered: one typed response.
    let response = client
        .chat_completion_v1_chat_completions_post_builder(
            vec![user("Name three French cheeses.")],
            MODEL.to_string(),
        )
        .max_tokens(200)
        .send()
        .await?;
    for choice in &response.choices {
        if let Some(AssistantMessageContent::String(text)) = choice
            .message
            .as_ref()
            .and_then(|message| message.content.clone().flatten())
        {
            println!("{text}");
        }
    }

    // Streamed: server-sent events carrying `CompletionChunk` JSON, ended by "[DONE]".
    let mut events = client
        .chat_completion_v1_chat_completions_post_sse_builder(
            vec![user("Now describe one of them in a sentence.")],
            MODEL.to_string(),
        )
        .stream(true)
        .send()
        .await?;
    while let Some(event) = events.next().await {
        let event = event?;
        if event.data == "[DONE]" {
            break;
        }
        let chunk: CompletionChunk = serde_json::from_str(&event.data)?;
        for choice in chunk.choices {
            if let Some(Some(DeltaMessageContent::String(text))) = choice.delta.content {
                print!("{text}");
            }
        }
    }
    println!();

    Ok(())
}
