use diesel::sql_types::{Nullable, Text};
use diesel::{QueryResult, SqliteConnection};

diesel::define_sql_function! {
    fn syntra_search_excerpt(content: Text, query: Text) -> Nullable<Text>;
}

pub(super) fn register(conn: &mut SqliteConnection) -> QueryResult<()> {
    syntra_search_excerpt_utils::register_impl(conn, |content: String, query: String| {
        excerpt(&content, &query)
    })
}

fn excerpt(content: &str, query: &str) -> Option<String> {
    let byte_index = content.find(query).or_else(|| {
        let folded_index = content.to_lowercase().find(&query.to_lowercase())?;
        // Lowercasing can change byte lengths. Map the folded match back
        // to an original character boundary before slicing the snippet.
        let mut folded_offset = 0;
        content.char_indices().find_map(|(index, ch)| {
            folded_offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
            (folded_index < folded_offset).then_some(index)
        })
    })?;
    let start = content[..byte_index]
        .char_indices()
        .rev()
        .nth(40)
        .map_or(0, |(index, _)| index);
    let end = content[byte_index..]
        .char_indices()
        .nth(120)
        .map_or(content.len(), |(index, _)| byte_index + index);
    let excerpt = &content[start..end];
    Some(format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        excerpt,
        if end < content.len() { "…" } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn snippets_use_content_matches_without_breaking_utf8() {
        let content = format!("{}关键字{}", "前".repeat(80), "后".repeat(160));
        let snippet = excerpt(&content, "关键字").unwrap();
        assert!(snippet.contains("关键字"));
        assert!(snippet.starts_with('…'));
        assert!(snippet.ends_with('…'));
        assert_eq!(
            excerpt("İstanbul ÜBER", "über").as_deref(),
            Some("İstanbul ÜBER")
        );
    }
}
