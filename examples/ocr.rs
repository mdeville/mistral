//! Extracts the text of a PDF, given by URL, as Markdown.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example ocr -- https://arxiv.org/pdf/2201.04234
//! ```

use mistral_rs::{Client, DocumentURLChunk, OCRRequestDocument, OCRRequestPages};

const MODEL: &str = "mistral-ocr-latest";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::args()
        .nth(1)
        .ok_or("usage: cargo run --example ocr -- <url of a PDF>")?;
    let client = Client::from_env()?;

    // The document can also be an image (`ImageURLChunk`) or a file uploaded
    // with `client.files().upload(..)` (`FileChunk`).
    let document = OCRRequestDocument::DocumentURLChunk(DocumentURLChunk {
        document_name: None,
        document_url: url,
        r#type: None,
    });

    let response = client
        .ocr()
        .process_builder(document, Some(MODEL.to_string()))
        // Only the first two pages; pages are numbered from 0.
        .pages(OCRRequestPages::OCRRequestPagesArray(vec![0, 1]))
        .send()
        .await?;

    for page in &response.pages {
        println!("--- page {} ---", page.index);
        println!("{}", page.markdown);
    }
    eprintln!("{} page(s) processed", response.usage_info.pages_processed);
    Ok(())
}
