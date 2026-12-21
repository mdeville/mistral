//! Structured output: the answer follows a JSON schema and is read into a
//! Rust type.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example structured
//! ```

use mistral_rs::{
    AssistantMessageContent, Client, JsonSchema, ResponseFormat, ResponseFormats, UserMessage,
};
use serde::Deserialize;
use serde_json::json;

const MODEL: &str = "mistral-small-latest";

#[derive(Debug, Deserialize)]
struct Book {
    title: String,
    author: String,
    year: i64,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::from_env()?;

    // The schema the answer must follow. `strict` makes the model unable to
    // write anything else.
    let format = ResponseFormat {
        r#type: Some(ResponseFormats::JsonSchema),
        json_schema: Some(Some(JsonSchema {
            name: "book".to_string(),
            description: None,
            schema: serde_json::from_value(json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "author": { "type": "string" },
                    "year": { "type": "integer" },
                },
                "required": ["title", "author", "year"],
                "additionalProperties": false,
            }))?,
            strict: Some(true),
        })),
    };

    let message = UserMessage {
        content: Some("Which novel made Victor Hugo famous in 1831?".into()),
        role: None,
    };
    let response = client
        .chat()
        .complete_builder(vec![message.into()], MODEL.to_string())
        .response_format(format)
        .send()
        .await?;

    let content = response
        .choices
        .first()
        .and_then(|choice| choice.message.as_ref())
        .and_then(|message| message.content.clone().flatten());
    let Some(AssistantMessageContent::String(text)) = content else {
        return Err("no text in the response".into());
    };
    let book: Book = serde_json::from_str(&text)?;
    println!("{} by {}, {}", book.title, book.author, book.year);
    Ok(())
}
