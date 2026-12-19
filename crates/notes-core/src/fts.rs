/// Sanitizes a raw user search string into a safe SQLite FTS5 `MATCH` expression.
///
/// Splits on whitespace, escapes internal double quotes (`"` -> `""`), wraps each
/// token in double quotes, and appends `*` to the final token for live prefix
/// matching (e.g. `c++ not` -> `"c++" "not"*`).
///
/// Returns `None` if the input contains only whitespace.
pub fn sanitize_fts5_query(raw: &str) -> Option<String> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    let last_idx = tokens.len() - 1;
    let mut out = String::new();

    for (idx, token) in tokens.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let escaped = token.replace('"', "\"\"");
        out.push('"');
        out.push_str(&escaped);
        out.push('"');
        if idx == last_idx {
            out.push('*');
        }
    }

    Some(out)
}
