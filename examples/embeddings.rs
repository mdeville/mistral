//! Embeds a few sentences and ranks them by similarity to a question.
//!
//! ```sh
//! MISTRAL_API_KEY=... cargo run --example embeddings
//! ```

use mistral_rs::Client;

const MODEL: &str = "mistral-embed";

const QUESTION: &str = "Which cheese comes from Normandy?";
const SENTENCES: [&str; 3] = [
    "Camembert is a soft cheese first made in Normandy.",
    "The Loire is the longest river in France.",
    "Roquefort is aged in the caves of the Aveyron.",
];

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = |vector: &[f64]| vector.iter().map(|x| x * x).sum::<f64>().sqrt();
    dot / (norm(a) * norm(b))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::from_env()?;

    // One request for all the texts: the input is a string or a list of them.
    let texts: Vec<String> = std::iter::once(QUESTION)
        .chain(SENTENCES)
        .map(str::to_string)
        .collect();
    let response = client
        .embeddings()
        .create_builder(texts.into(), MODEL.to_string())
        .send()
        .await?;

    // One embedding per text, in the order of the input.
    let embeddings: Vec<Vec<f64>> = response
        .data
        .into_iter()
        .map(|item| item.embedding.unwrap_or_default())
        .collect();
    let (question, sentences) = embeddings.split_first().ok_or("no embedding")?;

    let mut ranked: Vec<(f64, &str)> = sentences
        .iter()
        .map(|sentence| cosine(question, sentence))
        .zip(SENTENCES)
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));

    println!("{QUESTION}");
    for (similarity, sentence) in ranked {
        println!("{similarity:.3}  {sentence}");
    }
    eprintln!("{} tokens", response.usage.total_tokens);
    Ok(())
}
