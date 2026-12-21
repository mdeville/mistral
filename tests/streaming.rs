//! The typed streaming methods decode the events of the raw ones.

use std::io::{Read, Write};
use std::net::TcpListener;

use futures_util::TryStreamExt;
use mistral_rs::sse::StreamingError;
use mistral_rs::{ChatCompletionRequest, Client, DeltaMessageContent, UserMessage};

/// Answers one HTTP request with `events` as an event stream and returns the
/// request, body included.
fn serve_events(events: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        let complete = |request: &[u8]| {
            let text = String::from_utf8_lossy(request).to_ascii_lowercase();
            let Some((head, body)) = text.split_once("\r\n\r\n") else {
                return false;
            };
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |length| length.parse().unwrap());
            body.len() >= length
        };
        while !complete(&request) {
            let read = stream.read(&mut buffer).unwrap();
            assert_ne!(read, 0, "connection closed before the end of the request");
            request.extend_from_slice(&buffer[..read]);
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{events}",
            events.len()
        )
        .unwrap();
        String::from_utf8(request).unwrap()
    });
    (base_url, server)
}

fn request() -> ChatCompletionRequest {
    let message = UserMessage {
        content: Some("Hello".into()),
        role: None,
    };
    ChatCompletionRequest::new(vec![message.into()], "mistral-small-latest".to_string())
}

fn chunk(text: &str) -> String {
    format!(
        r#"data: {{"id": "1", "model": "m", "choices": [{{"index": 0, "delta": {{"content": "{text}"}}, "finish_reason": null}}]}}"#
    )
}

#[tokio::test]
async fn stream_yields_the_chunks_and_asks_for_a_stream() {
    let events = format!("{}\n\n{}\n\ndata: [DONE]\n\n", chunk("Bon"), chunk("jour"));
    let (base_url, server) = serve_events(events.leak());
    let client = Client::new().with_base_url(base_url);

    let chunks: Vec<_> = client
        .chat()
        .complete_stream(request())
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();

    // The `[DONE]` that ends the stream is not a chunk.
    let text: String = chunks
        .iter()
        .flat_map(|chunk| &chunk.choices)
        .map(|choice| match &choice.delta.content {
            Some(Some(DeltaMessageContent::String(text))) => text.as_str(),
            other => panic!("unexpected content: {other:?}"),
        })
        .collect();
    assert_eq!(text, "Bonjour");

    let request = server.join().unwrap();
    assert!(request.contains(r#""stream":true"#), "{request}");
}

#[tokio::test]
async fn builder_yields_the_chunks_and_asks_for_a_stream() {
    let events = format!("{}\n\ndata: [DONE]\n\n", chunk("Bonjour"));
    let (base_url, server) = serve_events(events.leak());
    let client = Client::new().with_base_url(base_url);
    let ChatCompletionRequest {
        messages, model, ..
    } = request();

    let chunks: Vec<_> = client
        .chat()
        .complete_sse_builder(messages, model)
        .max_tokens(10)
        .send_typed()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();

    assert_eq!(chunks.len(), 1);
    let request = server.join().unwrap();
    assert!(request.contains(r#""stream":true"#), "{request}");
    assert!(request.contains(r#""max_tokens":10"#), "{request}");
}

#[tokio::test]
async fn an_event_that_is_not_a_chunk_is_an_error() {
    let (base_url, _server) = serve_events("data: {\"unexpected\": true}\n\n");
    let client = Client::new().with_base_url(base_url);

    let mut chunks = client.chat().complete_stream(request()).await.unwrap();

    let error = chunks.try_next().await.unwrap_err();
    assert!(matches!(error, StreamingError::Json(_)), "{error:?}");
}
