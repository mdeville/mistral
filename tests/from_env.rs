//! `Client::from_env` reads the API key from `MISTRAL_API_KEY`.
//!
//! One test only: it changes the environment of the process, which no other
//! thread may read meanwhile.

use std::env::VarError;
use std::io::{Read, Write};
use std::net::TcpListener;

use mistral_sdk::Client;

#[tokio::test]
async fn from_env_reads_the_api_key() {
    // SAFETY: this test is alone in its binary and runs on a current-thread
    // runtime, so no other thread reads the environment.
    unsafe { std::env::remove_var("MISTRAL_API_KEY") };
    assert!(matches!(Client::from_env(), Err(VarError::NotPresent)));
    unsafe { std::env::set_var("MISTRAL_API_KEY", "") };
    assert!(matches!(Client::from_env(), Err(VarError::NotPresent)));
    unsafe { std::env::set_var("MISTRAL_API_KEY", "from-env") };
    let client = Client::from_env().unwrap();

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
        let body = r#"{"data": [], "object": "list"}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8(request).unwrap()
    });

    client
        .with_base_url(base_url)
        .models()
        .list(None::<&str>, None::<&str>)
        .await
        .unwrap();

    let request = server.join().unwrap().to_ascii_lowercase();
    assert!(
        request.contains("authorization: bearer from-env\r\n"),
        "{request}"
    );
}
