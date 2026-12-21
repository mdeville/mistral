//! Lists the available models, then runs a chat completion, first buffered
//! and then streamed. Each call goes through a group of the client:
//! `client.models()`, `client.chat()`.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example chat
//! ```

use futures_util::TryStreamExt;
use mistral_rs::{
    AssistantMessageContent, ChatCompletionRequestMessagesItemUnion, Client, DeltaMessageContent,
    ModelListDataItemUnion, UserMessage,
};

const MODEL: &str = "mistral-small-latest";

// A union converts from the type of each of its variants: the content from a
// `&str`, the message of the request from a `UserMessage`.
fn user(text: &str) -> ChatCompletionRequestMessagesItemUnion {
    UserMessage {
        content: Some(text.into()),
        role: None,
    }
    .into()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::from_env()?;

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

    // Streamed: `send_typed` asks for a stream and decodes its events, here
    // into `CompletionChunk`s. `client.chat().complete_stream(request)` does
    // the same from a `ChatCompletionRequest`.
    let mut chunks = client
        .chat()
        .complete_sse_builder(
            vec![user("Now describe one of them in a sentence.")],
            MODEL.to_string(),
        )
        .send_typed()
        .await?;
    while let Some(chunk) = chunks.try_next().await? {
        for choice in chunk.choices {
            if let Some(Some(DeltaMessageContent::String(text))) = choice.delta.content {
                print!("{text}");
            }
        }
    }
    println!();

    Ok(())
}
