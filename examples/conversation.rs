//! Starts a conversation (beta) and prints the answer as it is written, from
//! the typed events of the stream.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example conversation
//! ```

use futures_util::TryStreamExt;
use mistral_rs::{Client, ConversationEventsData, MessageOutputEventContent};

const MODEL: &str = "mistral-small-latest";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::from_env()?;

    // `send_typed` decodes the events: a union with one variant per kind.
    let mut events = client
        .beta()
        .conversations()
        .start_stream_sse_builder("Describe the Mont Saint-Michel in two sentences.".into())
        .model(MODEL.to_string())
        // Not kept on the server: there is nothing to continue or delete.
        .store(false)
        .send_typed()
        .await?;

    while let Some(event) = events.try_next().await? {
        match event {
            ConversationEventsData::Started(started) => {
                eprintln!("conversation {}", started.conversation_id);
            }
            // The answer, a piece at a time.
            ConversationEventsData::MessageOutput(output) => {
                if let MessageOutputEventContent::String(text) = output.content {
                    print!("{text}");
                }
            }
            ConversationEventsData::Done(done) => {
                println!();
                eprintln!("{} tokens", done.usage.total_tokens.unwrap_or_default());
            }
            ConversationEventsData::Error(error) => {
                return Err(format!("{error:?}").into());
            }
            // Tool executions, handoffs, and kinds this SDK does not know yet.
            _ => {}
        }
    }
    Ok(())
}
