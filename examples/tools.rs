//! Function calling: the model asks for a function of this program to be
//! called, and answers with its result.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example tools
//! ```

use mistral_rs::{
    AssistantMessageContent, ChatCompletionRequestMessagesItemUnion, Client, Function,
    FunctionCallArguments, Tool, ToolChoiceEnum, ToolMessage, UserMessage,
};
use serde_json::{Value, json};

const MODEL: &str = "mistral-small-latest";

/// The function the model can call. A real one would ask a weather service.
fn weather(city: &str) -> Value {
    json!({ "city": city, "temperature_celsius": 18, "sky": "cloudy" })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::from_env()?;

    // The function as the model sees it: a name, what it does, and the JSON
    // schema of its arguments.
    let tool = Tool {
        function: Function {
            name: "weather".to_string(),
            description: Some("Current weather in a city".to_string()),
            parameters: serde_json::from_value(json!({
                "type": "object",
                "properties": { "city": { "type": "string" } },
                "required": ["city"],
            }))?,
            strict: None,
        },
        r#type: None,
    };

    let mut messages: Vec<ChatCompletionRequestMessagesItemUnion> = vec![
        UserMessage {
            content: Some("What is the weather like in Paris?".into()),
            role: None,
        }
        .into(),
    ];

    // First request: the model answers with the calls it wants, not with text.
    let response = client
        .chat()
        .complete_builder(messages.clone(), MODEL.to_string())
        .tools(vec![tool.clone().into()])
        // `Any` forces a call; the default `Auto` lets the model decide.
        .tool_choice(ToolChoiceEnum::Any.into())
        .send()
        .await?;
    let message = response
        .choices
        .into_iter()
        .next()
        .and_then(|choice| choice.message)
        .ok_or("no message in the response")?;
    let calls = message.tool_calls.clone().flatten().unwrap_or_default();

    // The conversation goes on with the message of the model, then one
    // message per call with its result.
    messages.push(message.into());
    for call in calls {
        // The arguments come as JSON, in a string or already decoded.
        let arguments: Value = match &call.function.arguments {
            FunctionCallArguments::String(text) => serde_json::from_str(text)?,
            FunctionCallArguments::FunctionCallVariant(object) => serde_json::to_value(object)?,
        };
        println!("the model calls {}({arguments})", call.function.name);
        let result = match call.function.name.as_str() {
            "weather" => weather(arguments["city"].as_str().unwrap_or_default()),
            other => json!({ "error": format!("unknown function {other}") }),
        };
        messages.push(
            ToolMessage {
                content: Some(result.to_string().into()),
                name: Some(Some(call.function.name)),
                role: None,
                tool_call_id: Some(call.id),
            }
            .into(),
        );
    }

    // Second request: the model writes its answer from the results.
    let response = client
        .chat()
        .complete_builder(messages, MODEL.to_string())
        .tools(vec![tool.into()])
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
    Ok(())
}
