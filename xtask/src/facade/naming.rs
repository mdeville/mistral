//! The method names of the facade, derived from the operationIds.

use std::collections::BTreeSet;

use crate::spec::{fastapi_path, snake};

/// Tokens that carry no meaning in an operationId.
const NOISE: [&str; 3] = ["api", "routes", "v1"];

/// A group word after one of these is not a repetition of the group.
const PREPOSITIONS: [&str; 7] = ["to", "from", "by", "for", "of", "in", "with"];

/// A word with its singular and plural spellings: `libraries` also gives `library`.
fn word_forms(word: &str) -> BTreeSet<String> {
    let mut forms = BTreeSet::from([word.to_owned(), format!("{word}s")]);
    if let Some(stem) = word.strip_suffix("ies") {
        forms.insert(format!("{stem}y"));
    }
    if let Some(stem) = word.strip_suffix('y') {
        forms.insert(format!("{stem}ies"));
    }
    if let Some(stem) = word.strip_suffix("es") {
        forms.insert(stem.to_owned());
    }
    if let Some(stem) = word.strip_suffix('s') {
        forms.insert(stem.to_owned());
    }
    forms
}

/// `usage_get_usage`, `batch_cancel_batch_job`: drops a leading resource name
/// that the rest of the name repeats.
fn without_repeated_lead<'a>(mut words: &'a [&'a str]) -> &'a [&'a str] {
    while words.len() > 2
        && words[1..]
            .iter()
            .any(|word| word_forms(words[0]).contains(*word))
    {
        words = &words[1..];
    }
    words
}

/// Method names for an operation inside a group, best first.
///
/// The last one is the full operationId, which is unique in the whole spec.
pub fn candidates(
    operation_id: &str,
    http_method: &str,
    path: &str,
    group_path: &[String],
) -> Vec<String> {
    let full = snake(operation_id);

    // FastAPI's default operationId is `{function}_{path}_{method}`. Only the
    // function matters.
    let path_part = fastapi_path(path);
    let base = [format!("{path_part}_{http_method}"), path_part]
        .iter()
        .find_map(|suffix| {
            operation_id
                .strip_suffix(suffix.as_str())
                .filter(|base| !base.is_empty())
        })
        .unwrap_or(operation_id);
    let base = snake(base);
    let mut tokens = base.split('_').collect::<Vec<_>>();

    // `files_api_routes_upload_file`, `agents_api_v1_agents_list`: what comes
    // before `api` names the backend service, not the operation.
    if let Some(index) = tokens.iter().take(3).position(|token| *token == "api") {
        tokens.drain(..=index);
    }
    tokens.retain(|token| !NOISE.contains(token));

    // Inside `client.beta().libraries().documents()`, the words `libraries`
    // and `documents` (and their singular) repeat the group. After a
    // preposition they say something else: `import_from_dataset`.
    let group_words = group_path
        .iter()
        .flat_map(|segment| {
            snake(segment)
                .split('_')
                .flat_map(word_forms)
                .collect::<Vec<_>>()
        })
        .collect::<BTreeSet<_>>();
    let repeats_group = |index: usize| {
        group_words.contains(tokens[index])
            && (index == 0 || !PREPOSITIONS.contains(&tokens[index - 1]))
    };

    let positions = 0..tokens.len();
    let mut short = positions
        .clone()
        .filter(|index| !repeats_group(*index))
        .map(|index| tokens[index])
        .collect::<Vec<_>>();
    // Same, keeping the final noun: tells `create_user` from `create_users`.
    let keep_last = positions
        .filter(|index| index + 1 == tokens.len() || !repeats_group(*index))
        .map(|index| tokens[index])
        .collect::<Vec<_>>();
    // `get_files` on the top-level collection lists it.
    if short == ["get"]
        && http_method == "get"
        && tokens.last().is_some_and(|last| last.ends_with('s'))
        && !path.contains('{')
    {
        short = vec!["list"];
    }

    let mut candidates = Vec::new();
    for words in [&short, &keep_last, &tokens] {
        let candidate = without_repeated_lead(words).join("_");
        let named = candidate
            .chars()
            .next()
            .is_some_and(|first| !first.is_ascii_digit());
        if named && !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    if !candidates.contains(&full) {
        candidates.push(full);
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::candidates;

    fn group(path: &[&str]) -> Vec<String> {
        path.iter().map(|segment| (*segment).to_owned()).collect()
    }

    #[test]
    fn drops_the_service_and_the_group() {
        assert_eq!(
            candidates(
                "files_api_routes_upload_file",
                "post",
                "/v1/files",
                &group(&["files"])
            ),
            ["upload", "upload_file", "files_api_routes_upload_file"]
        );
        assert_eq!(
            candidates(
                "files_api_routes_list_files",
                "get",
                "/v1/files",
                &group(&["files"])
            )[0],
            "list"
        );
    }

    #[test]
    fn drops_the_fastapi_suffix() {
        let names = candidates(
            "get_file_v1_files__file_id__get",
            "get",
            "/v1/files/{file_id}",
            &group(&["files"]),
        );
        assert_eq!(names[0], "get");
        assert_eq!(names.last().unwrap(), "get_file_v1_files_file_id_get");
    }

    #[test]
    fn a_get_on_a_collection_lists_it() {
        assert_eq!(
            candidates("get_files", "get", "/v1/files", &group(&["files"]))[0],
            "list"
        );
        assert_eq!(
            candidates("get_files", "get", "/v1/files/{id}", &group(&["files"]))[0],
            "get"
        );
    }

    #[test]
    fn keeps_a_group_word_after_a_preposition() {
        let names = candidates(
            "import_from_dataset",
            "post",
            "/v1/datasets/import",
            &group(&["datasets"]),
        );
        assert_eq!(names[0], "import_from_dataset");
    }

    #[test]
    fn drops_a_repeated_lead() {
        assert_eq!(
            candidates("usage_get_usage", "get", "/v1/usage", &group(&["billing"]))[0],
            "get_usage"
        );
    }
}
