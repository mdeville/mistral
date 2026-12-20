//! Lists the available models, then runs a chat completion, first buffered
//! and then streamed. Each call goes through a group of the client:
//! `client.models()`, `client.chat()`.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example chat
//! ```

use futures_util::StreamExt;
use mistral_sdk::{
    AssistantMessageContent, ChatCompletionRequestMessagesItemUnion, Client, CompletionChunk,
    DeltaMessageContent, ModelListDataItemUnion, UserMessage, UserMessageContent,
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
    let client = Client::new().with_api_key(std::env::var("MISTRAL_API_KEY")?);

    // A plain method takes every parameter, optional ones as `Option`.
    let models = client.models().list(None::<&str>, None::<&str>).await?;
    let ids: Vec<&str> = models
        .data
        .iter()
        .flatten()
        .filter_map(|model| match model {
            ModelListDataItemUnion::BaseModelCard(card) => Some(card.id.as_str()),
            ModelListDataItemUnion::FTModelCard(card) => Some(card.id.as_str()),
            // Unions are open: a kind of model this SDK does not know yet.
            _ => None,
        })
        .collect();
    println!(
        "{} models, among them: {}",
        ids.len(),
        ids.iter().take(5).copied().collect::<Vec<_>>().join(", ")
    );

    // A `_builder` method takes the required parameters and has a setter per
    // optional one. Buffered: one typed response.
    let response = client
        .chat()
        .complete_builder(vec![user("Name three French cheeses.")], MODEL.to_string())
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

    // The `_sse` methods stream: server-sent events carrying `CompletionChunk` JSON, ended by "[DONE]".
    let mut events = client
        .chat()
        .complete_sse_builder(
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
