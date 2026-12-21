//! Uploads a file, finds it in the list of files, downloads it and deletes
//! it.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example files
//! ```

use futures_util::TryStreamExt;
use mistral_rs::{Client, FilePurpose, FilesApiRoutesUploadFileRequest, MultipartFile};

const NAME: &str = "mistral-rs-example.jsonl";
/// One request of a batch job, the kind of file the `batch` purpose expects.
const CONTENT: &str = r#"{"custom_id": "1", "body": {"max_tokens": 10, "messages": [{"role": "user", "content": "Hello"}]}}
"#;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::from_env()?;
    let files = client.files();

    // An upload is a multipart request: the content, with the name and the
    // type the API should record for it.
    let mut request = FilesApiRoutesUploadFileRequest::new(MultipartFile {
        content: CONTENT.into(),
        file_name: Some(NAME.to_string()),
        content_type: Some("application/jsonl".to_string()),
    });
    request.purpose = Some(FilePurpose::Batch);
    let uploaded = files.upload(request).await?;
    let id = uploaded.id.to_string();
    println!(
        "uploaded {} ({} bytes) as {id}",
        uploaded.filename, uploaded.bytes
    );

    // Every page of the list, requested as the stream is read.
    let mut pages = files
        .list_paginated_builder()
        .search(NAME)
        .page_size(10)
        .send();
    let mut found = 0;
    while let Some(page) = pages.try_next().await? {
        found += page
            .data
            .iter()
            .filter(|file| file.filename == NAME)
            .count();
    }
    println!("{found} file(s) called {NAME}");

    let content = files.download(&id).await?;
    println!("downloaded {} bytes", content.len());
    if content != CONTENT.as_bytes() {
        return Err("the downloaded file is not the uploaded one".into());
    }

    let deleted = files.delete(&id).await?;
    println!("deleted: {}", deleted.deleted);
    Ok(())
}
