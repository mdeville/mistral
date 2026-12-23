//! The grouped client reaches the same operations as the flat one.

use std::io::{Read, Write};
use std::net::TcpListener;

use mistral_rs::{
    ChatCompletionRequestMessagesItemUnion, Client, FilesApiRoutesUploadFileRequest, MultipartFile,
    RetryConfig, UserMessage, UserMessageContent,
};

/// Answers one HTTP request with `body` and returns the request head.
fn serve_once(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).unwrap();
            assert_ne!(
                read, 0,
                "connection closed before the end of the request head"
            );
            request.extend_from_slice(&buffer[..read]);
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8(request).unwrap()
    });
    (base_url, server)
}

#[tokio::test]
async fn group_method_sends_the_operation_request() {
    let (base_url, server) = serve_once(r#"{"data": [], "object": "list", "total": 0}"#);
    let client = Client::new().with_base_url(base_url).with_api_key("secret");

    let files = client
        .files()
        .list(
            Some(2),
            None,
            None,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None::<&str>,
        )
        .await
        .unwrap();

    assert!(files.data.is_empty());
    let request = server.join().unwrap().to_ascii_lowercase();
    assert!(
        request.starts_with("get /v1/files?page=2 http/1.1\r\n"),
        "{request}"
    );
    assert!(
        request.contains("authorization: bearer secret\r\n"),
        "{request}"
    );
}

#[test]
fn builders_and_groups_outlive_the_accessor_call() {
    let client = Client::new();

    // A group borrows the client, not the temporary returned by `beta()`.
    let documents = client.beta().libraries().documents();
    let _list = documents.list_builder("library-id");

    // A builder can be kept and completed later.
    let builder = client.chat().complete_builder(
        vec![ChatCompletionRequestMessagesItemUnion::UserMessage(
            UserMessage {
                content: Some(UserMessageContent::String("Hello".into())),
                role: None,
            },
        )],
        "mistral-small-latest".to_string(),
    );
    let _builder = builder.max_tokens(10);
}

#[tokio::test]
async fn default_client_uploads_a_file() {
    uploads_a_file(Client::new()).await;
}

/// The retry middleware rejects a multipart body, which it cannot replay: the
/// upload must not go through it.
#[tokio::test]
async fn client_with_retries_uploads_a_file() {
    uploads_a_file(Client::with_config(Some(RetryConfig::default()), false)).await;
}

async fn uploads_a_file(client: Client) {
    let (base_url, server) = serve_once("{}");
    let client = client.with_base_url(base_url);

    let file = MultipartFile {
        content: "hello".into(),
        file_name: Some("hello.txt".to_string()),
        content_type: None,
    };
    // The answer is not a valid upload response; only the request matters.
    let _ = client
        .files()
        .upload(FilesApiRoutesUploadFileRequest::new(file))
        .await;

    let request = server.join().unwrap().to_ascii_lowercase();
    assert!(
        request.starts_with("post /v1/files http/1.1\r\n"),
        "{request}"
    );
    assert!(
        request.contains("content-type: multipart/form-data; boundary="),
        "{request}"
    );
}
