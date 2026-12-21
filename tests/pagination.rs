//! The `*_paginated` methods request page after page, in the three ways the
//! API has of pointing to the next one.

use std::io::{Read, Write};
use std::net::TcpListener;

use futures_util::TryStreamExt;
use mistral_rs::Client;

/// Answers one request per body, in order, and returns the request lines.
fn serve(bodies: Vec<&'static str>) -> (Client, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut request_lines = Vec::new();
        for body in bodies {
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
            let request = String::from_utf8(request).unwrap();
            request_lines.push(request.lines().next().unwrap().to_string());
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        request_lines
    });
    (Client::new().with_base_url(base_url), server)
}

const FILE: &str = r#"{"bytes": 1, "created_at": 0, "filename": "a.jsonl",
    "id": "e85980c9-409e-4a46-9304-36588f6292b0", "object": "file",
    "purpose": "fine-tune", "sample_type": "instruct", "source": "upload"}"#;

#[tokio::test]
async fn page_number_stops_at_the_first_empty_page() {
    let first: &'static str = Box::leak(
        format!(r#"{{"data": [{FILE}], "object": "list", "total": 1}}"#).into_boxed_str(),
    );
    let (client, server) = serve(vec![first, r#"{"data": [], "object": "list", "total": 1}"#]);

    let pages: Vec<_> = client
        .files()
        .list_paginated(
            None,
            Some(1),
            None,
            None::<&str>,
            None::<&str>,
            Some("a"),
            None::<&str>,
            None::<&str>,
        )
        .try_collect()
        .await
        .unwrap();

    // The empty page ends the stream and is not part of it.
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].data.len(), 1);
    assert_eq!(
        server.join().unwrap(),
        [
            "GET /v1/files?page=0&page_size=1&search=a HTTP/1.1",
            "GET /v1/files?page=1&page_size=1&search=a HTTP/1.1",
        ]
    );
}

#[tokio::test]
async fn builder_sends_the_same_requests() {
    let first: &'static str = Box::leak(
        format!(r#"{{"data": [{FILE}], "object": "list", "total": 1}}"#).into_boxed_str(),
    );
    let (client, server) = serve(vec![first, r#"{"data": [], "object": "list", "total": 1}"#]);

    let pages: Vec<_> = client
        .files()
        .list_paginated_builder()
        .page_size(1)
        .search("a")
        .send()
        .try_collect()
        .await
        .unwrap();

    assert_eq!(pages.len(), 1);
    assert_eq!(
        server.join().unwrap(),
        [
            "GET /v1/files?page=0&page_size=1&search=a HTTP/1.1",
            "GET /v1/files?page=1&page_size=1&search=a HTTP/1.1",
        ]
    );
}

#[tokio::test]
async fn token_is_followed_until_there_is_none() {
    let (client, server) = serve(vec![
        r#"{"workflows": [], "next_cursor": "second"}"#,
        r#"{"workflows": [], "next_cursor": null}"#,
    ]);

    let pages: Vec<_> = client
        .workflows()
        .list_paginated(
            None::<&str>,
            None,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None::<&str>,
            None,
            None::<&str>,
            Some(10),
            None,
            None::<&str>,
        )
        .try_collect()
        .await
        .unwrap();

    assert_eq!(pages.len(), 2);
    assert_eq!(
        server.join().unwrap(),
        [
            "GET /v1/workflows?limit=10 HTTP/1.1",
            "GET /v1/workflows?cursor=second&limit=10 HTTP/1.1",
        ]
    );
}

#[tokio::test]
async fn offset_moves_by_the_size_of_each_page() {
    let workspace = r#"{"id": "w", "name": "n", "organization_id": "o"}"#;
    let two: &'static str =
        Box::leak(format!(r#"{{"workspaces": [{workspace}, {workspace}]}}"#).into_boxed_str());
    let one: &'static str =
        Box::leak(format!(r#"{{"workspaces": [{workspace}]}}"#).into_boxed_str());
    let (client, server) = serve(vec![two, one, r#"{"workspaces": []}"#]);

    let pages: Vec<_> = client
        .beta()
        .users()
        .list_workspaces_paginated(None::<&str>, None, Some(2))
        .try_collect()
        .await
        .unwrap();

    assert_eq!(pages.len(), 2);
    assert_eq!(
        server.join().unwrap(),
        [
            "GET /v1/users/me/workspaces?offset=0&limit=2 HTTP/1.1",
            "GET /v1/users/me/workspaces?offset=2&limit=2 HTTP/1.1",
            "GET /v1/users/me/workspaces?offset=3&limit=2 HTTP/1.1",
        ]
    );
}

#[tokio::test]
async fn an_error_ends_the_stream() {
    // Not a list of files: the first page fails to deserialize.
    let (client, server) = serve(vec![r#"{"unexpected": true}"#]);

    let mut pages = client.files().list_paginated(
        None,
        None,
        None,
        None::<&str>,
        None::<&str>,
        None::<&str>,
        None::<&str>,
        None::<&str>,
    );

    assert!(pages.try_next().await.is_err());
    assert!(pages.try_next().await.unwrap().is_none());
    assert_eq!(server.join().unwrap(), ["GET /v1/files?page=0 HTTP/1.1"]);
}
