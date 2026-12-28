use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::CoreError;
use crate::models::{Folder, Note};
use crate::rich_doc::{Block, BlockType, Mark, RICH_DOC_VERSION, RichDoc, Span, TableCell, TableData};
use crate::utf8::char_len;

/// Exports a `RichDoc` to clean Markdown, preserving headings, checklists,
/// bulleted/ordered lists, code blocks, and inline marks (`**bold**`, `*italic*`, `` `code` ``, `~~strike~~`).
pub fn rich_doc_to_markdown(title: &str, doc: &RichDoc) -> String {
    let mut out = String::new();
    if !title.trim().is_empty() {
        out.push_str("# ");
        out.push_str(title.trim());
        out.push_str("\n\n");
    }

    for (idx, block) in doc.blocks.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let indent_prefix = "  ".repeat(usize::from(block.indent));
        out.push_str(&indent_prefix);

        match block.block_type {
            BlockType::Heading => {
                let hashes = "#".repeat(usize::from(block.level.unwrap_or(1).clamp(1, 3)));
                out.push_str(&hashes);
                out.push(' ');
                out.push_str(&render_inline_markdown(&block.text, &block.spans));
            }
            BlockType::Checklist => {
                let mark = if block.checked.unwrap_or(false) {
                    "x"
                } else {
                    " "
                };
                out.push_str(&format!("- [{mark}] "));
                out.push_str(&render_inline_markdown(&block.text, &block.spans));
            }
            BlockType::Bullet => {
                out.push_str("- ");
                out.push_str(&render_inline_markdown(&block.text, &block.spans));
            }
            BlockType::Ordered => {
                out.push_str("1. ");
                out.push_str(&render_inline_markdown(&block.text, &block.spans));
            }
            BlockType::Code => {
                out.push_str("```\n");
                if block.block_type == BlockType::Table {
            if let Some(table) = &block.table {
                for (r_idx, row) in table.rows.iter().enumerate() {
                    if r_idx > 0 {
                        out.push('\n');
                    }
                    let line: Vec<&str> = row
                        .iter()
                        .filter(|c| !c.merged_hidden)
                        .map(|c| c.text.as_str())
                        .collect();
                    out.push_str(&line.join("\t"));
                }
            }
            continue;
        }
        out.push_str(&block.text);
                out.push_str("\n```");
            }
            BlockType::Paragraph => {
                out.push_str(&render_inline_markdown(&block.text, &block.spans));
            }
            BlockType::Image => {
                if let Some(path) = &block.media_path {
                    if let Some(w) = block.media_width {
                        let clamped = w.clamp(120, 1400);
                        out.push_str(&format!("![image]({path})<!-- qn-width:{clamped} -->"));
                    } else {
                        out.push_str(&format!("![image]({path})"));
                    }
                }
            }
            BlockType::Table => {
                if let Some(table) = &block.table {
                    let mut has_rich_meta = false;
                    for (r_idx, row) in table.rows.iter().enumerate() {
                        if r_idx > 0 {
                            out.push('\n');
                        }
                        out.push('|');
                        for cell in row {
                            if cell.bold
                                || cell.italic
                                || cell.fg.is_some()
                                || cell.align != crate::CellAlign::Left
                                || cell.rowspan > 1
                                || cell.colspan > 1
                                || cell.merged_hidden
                            {
                                has_rich_meta = true;
                            }
                            if !cell.merged_hidden {
                                out.push(' ');
                                out.push_str(&cell.text.replace('|', "\\|").replace('\n', " "));
                                out.push_str(" |");
                            }
                        }
                        if r_idx == 0 {
                            out.push('\n');
                            out.push('|');
                            for cell in row {
                                if !cell.merged_hidden {
                                    out.push_str(" --- |");
                                }
                            }
                        }
                    }
                    if has_rich_meta && let Ok(meta_json) = serde_json::to_string(table) {
                        out.push_str(&format!("\n<!-- qn-table:{meta_json} -->"));
                    }
                }
            }
        }
    }
    out.push('\n');
    out
}

fn render_inline_markdown(text: &str, spans: &[Span]) -> String {
    if spans.is_empty() || text.is_empty() {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut sorted = spans.to_vec();
    sorted.sort_by_key(|s| (s.start, s.end));

    let mut out = String::new();
    let mut cursor = 0usize;

    for span in sorted {
        if span.start < cursor || span.end > chars.len() || span.start >= span.end {
            continue;
        }
        for &c in &chars[cursor..span.start] {
            out.push(c);
        }
        let slice: String = chars[span.start..span.end].iter().collect();
        let mut wrapped = slice;
        if span.marks.contains(&Mark::Code) {
            wrapped = format!("`{wrapped}`");
        }
        if span.marks.contains(&Mark::Underline) {
            wrapped = format!("<u>{wrapped}</u>");
        }
        if span.marks.contains(&Mark::Strikethrough) {
            wrapped = format!("~~{wrapped}~~");
        }
        if span.marks.contains(&Mark::Italic) {
            wrapped = format!("*{wrapped}*");
        }
        if span.marks.contains(&Mark::Bold) {
            wrapped = format!("**{wrapped}**");
        }
        if let Some(bg) = &span.bg
            && is_safe_color_token(bg)
        {
            wrapped = format!("<mark style=\"background:{bg}\">{wrapped}</mark>");
        }
        if let Some(fg) = &span.fg
            && is_safe_color_token(fg)
        {
            wrapped = format!("<span style=\"color:{fg}\">{wrapped}</span>");
        }
        if let Some(url) = &span.link {
            wrapped = format!("[{wrapped}]({url})");
        }
        out.push_str(&wrapped);
        cursor = span.end;
    }

    for &c in &chars[cursor..] {
        out.push(c);
    }
    out
}

/// Exports a note to plain text (`Title\n\nBody`).
pub fn rich_doc_to_plain_text(title: &str, doc: &RichDoc) -> String {
    let mut out = String::new();
    if !title.trim().is_empty() {
        out.push_str(title.trim());
        out.push_str("\n\n");
    }
    for (idx, block) in doc.blocks.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if block.block_type == BlockType::Checklist {
            let mark = if block.checked.unwrap_or(false) {
                "[x] "
            } else {
                "[ ] "
            };
            out.push_str(mark);
        }
        if block.block_type == BlockType::Table {
            if let Some(table) = &block.table {
                for (r_idx, row) in table.rows.iter().enumerate() {
                    if r_idx > 0 {
                        out.push('\n');
                    }
                    let line: Vec<&str> = row
                        .iter()
                        .filter(|c| !c.merged_hidden)
                        .map(|c| c.text.as_str())
                        .collect();
                    out.push_str(&line.join("\t"));
                }
            }
            continue;
        }
        out.push_str(&block.text);
    }
    out.push('\n');
    out
}

/// Parses Markdown (or plain text) into `(title, RichDoc)`.
pub fn markdown_to_rich_doc(raw: &str) -> (String, RichDoc) {
    markdown_to_rich_doc_inner(raw, true)
}

/// Parses Markdown body content into `RichDoc` without stripping a leading `# Heading` as title.
pub fn markdown_body_to_rich_doc(raw: &str) -> RichDoc {
    markdown_to_rich_doc_inner(raw, false).1
}

fn markdown_to_rich_doc_inner(raw: &str, extract_leading_h1_title: bool) -> (String, RichDoc) {
    let mut lines = raw.lines().peekable();
    let mut title = String::new();

    // Optional YAML frontmatter skip
    if lines.peek().is_some_and(|l| l.trim() == "---") {
        lines.next();
        for l in lines.by_ref() {
            if l.trim() == "---" {
                break;
            }
            if let Some(rest) = l.strip_prefix("title:") {
                let t = rest.trim().trim_matches('"');
                if !t.is_empty() {
                    title = t.to_string();
                }
            }
        }
    }

    let mut blocks = Vec::new();
    let mut in_code_block = false;
    let mut code_lines = Vec::new();

    let lines_vec: Vec<&str> = lines.collect();
    let mut line_idx = 0usize;
    while line_idx < lines_vec.len() {
        let line = lines_vec[line_idx];
        line_idx += 1;
        let t = line.trim_start();
        if t.starts_with("```") {
            if in_code_block {
                blocks.push(Block {
                    block_type: BlockType::Code,
                    level: None,
                    checked: None,
                    indent: 0,
                    text: code_lines.join("\n"),
                    spans: Vec::new(),
                    ..Default::default()
                });
                code_lines.clear();
                in_code_block = false;
            } else {
                in_code_block = true;
            }
            continue;
        }
        if in_code_block {
            code_lines.push(line.to_string());
            continue;
        }

        // GFM pipe table: | col1 | col2 | followed by | --- | --- |
        let t_trim = line.trim();
        if t_trim.starts_with('|')
            && line_idx < lines_vec.len()
            && is_md_table_sep(lines_vec[line_idx].trim())
        {
            let mut tbl_lines = vec![t_trim];
            line_idx += 1;
            while line_idx < lines_vec.len() && lines_vec[line_idx].trim().starts_with('|') {
                tbl_lines.push(lines_vec[line_idx].trim());
                line_idx += 1;
            }
            blocks.push(parse_md_table(&tbl_lines));
            if line_idx < lines_vec.len()
                && let Some(meta_raw) = lines_vec[line_idx]
                    .trim()
                    .strip_prefix("<!-- qn-table:")
                    .and_then(|s| s.strip_suffix("-->"))
                && let Ok(tbl_meta) = serde_json::from_str::<TableData>(meta_raw.trim())
                && !tbl_meta.rows.is_empty()
                && let Some(last) = blocks.last_mut()
            {
                last.table = Some(tbl_meta);
                line_idx += 1;
            }
            continue;
        }

        // Standalone Markdown image: ![alt](path) with optional <!-- qn-width:NNN -->
        let (img_part, media_width) = if let Some(comment_idx) = t_trim.find("<!-- qn-width:") {
            let before = t_trim[..comment_idx].trim();
            let rest_c = &t_trim[comment_idx + "<!-- qn-width:".len()..];
            let parsed_w = rest_c
                .find("-->")
                .and_then(|end| rest_c[..end].trim().parse::<i32>().ok())
                .map(|w| w.clamp(120, 1400));
            (before, parsed_w)
        } else {
            (t_trim, None)
        };
        if let Some(rest) = img_part.strip_prefix("![") {
            if let Some(mid) = rest.find("](") {
                if let Some(close) = rest[mid + 2..].rfind(')') {
                    let raw_target = rest[mid + 2..mid + 2 + close].trim();
                    let normalized = raw_target
                        .strip_prefix("file://")
                        .unwrap_or(raw_target)
                        .trim();
                    if !normalized.is_empty() && mid + 2 + close + 1 == rest.len() {
                        blocks.push(Block {
                            block_type: BlockType::Image,
                            media_path: Some(normalized.to_string()),
                            media_width,
                            ..Default::default()
                        });
                        continue;
                    }
                }
            }
        }

        let leading_spaces = line.len() - line.trim_start_matches(' ').len();
        let indent = (leading_spaces / 2).min(4) as u8;
        let trimmed = line.trim_start();

        if let Some(rest) = trimmed.strip_prefix("### ") {
            let (text, spans) = parse_inline_markdown(rest);
            blocks.push(Block {
                block_type: BlockType::Heading,
                level: Some(3),
                checked: None,
                indent,
                text,
                spans,
                ..Default::default()
            });
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            let (text, spans) = parse_inline_markdown(rest);
            blocks.push(Block {
                block_type: BlockType::Heading,
                level: Some(2),
                checked: None,
                indent,
                text,
                spans,
                ..Default::default()
            });
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            if extract_leading_h1_title && title.is_empty() && blocks.is_empty() {
                title = rest.trim().to_string();
                continue;
            }
            let (text, spans) = parse_inline_markdown(rest);
            blocks.push(Block {
                block_type: BlockType::Heading,
                level: Some(1),
                checked: None,
                indent,
                text,
                spans,
                ..Default::default()
            });
        } else if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
        {
            let (text, spans) = parse_inline_markdown(rest);
            blocks.push(Block {
                block_type: BlockType::Checklist,
                level: None,
                checked: Some(true),
                indent,
                text,
                spans,
                ..Default::default()
            });
        } else if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
            let (text, spans) = parse_inline_markdown(rest);
            blocks.push(Block {
                block_type: BlockType::Checklist,
                level: None,
                checked: Some(false),
                indent,
                text,
                spans,
                ..Default::default()
            });
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let (text, spans) = parse_inline_markdown(rest);
            blocks.push(Block {
                block_type: BlockType::Bullet,
                level: None,
                checked: None,
                indent,
                text,
                spans,
                ..Default::default()
            });
        } else if let Some(dot) = trimmed.find(". ") {
            if dot > 0 && trimmed[..dot].chars().all(|c| c.is_ascii_digit()) {
                let (text, spans) = parse_inline_markdown(&trimmed[dot + 2..]);
                blocks.push(Block {
                    block_type: BlockType::Ordered,
                    level: None,
                    checked: None,
                    indent,
                    text,
                    spans,
                    ..Default::default()
                });
            } else {
                let (text, spans) = parse_inline_markdown(trimmed);
                blocks.push(Block {
                    block_type: BlockType::Paragraph,
                    level: None,
                    checked: None,
                    indent,
                    text,
                    spans,
                    ..Default::default()
                });
            }
        } else {
            let (text, spans) = parse_inline_markdown(trimmed);
            blocks.push(Block {
                block_type: BlockType::Paragraph,
                level: None,
                checked: None,
                indent,
                text,
                spans,
                ..Default::default()
            });
        }
    }

    // Trim leading empty paragraph created right after `# Title\n\n`
    if blocks.first().is_some_and(|b| {
        b.block_type == BlockType::Paragraph && b.text.is_empty() && blocks.len() > 1
    }) {
        blocks.remove(0);
    }

    let doc = if blocks.is_empty() {
        RichDoc::empty()
    } else {
        RichDoc {
            version: RICH_DOC_VERSION,
            blocks,
        }
    };
    (title, doc)
}

fn is_md_table_sep(line: &str) -> bool {
    if !line.starts_with('|') {
        return false;
    }
    let cells: Vec<&str> = line
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect();
    !cells.is_empty()
        && cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '))
}

fn parse_md_table(lines: &[&str]) -> Block {
    let mut raw_rows: Vec<Vec<String>> = lines
        .iter()
        .map(|l| {
            l.trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect()
        })
        .collect();
    let cols = raw_rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    for r in &mut raw_rows {
        r.resize(cols, String::new());
    }
    let rows_len = raw_rows.len().max(1);
    let rows: Vec<Vec<TableCell>> = raw_rows
        .into_iter()
        .enumerate()
        .map(|(r_idx, cells)| {
            cells
                .into_iter()
                .map(|text| TableCell {
                    text,
                    bold: r_idx == 0,
                    ..Default::default()
                })
                .collect()
        })
        .collect();
    Block {
        block_type: BlockType::Table,
        table: Some(TableData {
            rows,
            col_widths: vec![110; cols],
            row_heights: vec![32; rows_len],
        }),
        ..Default::default()
    }
}

fn parse_inline_markdown(input: &str) -> (String, Vec<Span>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut rest = input;

    while !rest.is_empty() {
        if let Some(after_bracket) = rest.strip_prefix('[')
            && let Some(close_bracket) = after_bracket.find("](")
        {
            let after_paren = &after_bracket[close_bracket + 2..];
            if let Some(close_paren) = after_paren.find(')') {
                let label = &after_bracket[..close_bracket];
                let url = after_paren[..close_paren].trim();
                if !label.is_empty()
                    && (url.starts_with("https://")
                        || url.starts_with("http://")
                        || url.starts_with("mailto:"))
                {
                    let start_char = char_len(&text);
                    text.push_str(label);
                    let end_char = char_len(&text);
                    spans.push(Span {
                        start: start_char,
                        end: end_char,
                        marks: Vec::new(),
                        fg: None,
                        bg: None,
                        link: Some(url.to_string()),
                    });
                    rest = &after_paren[close_paren + 1..];
                    continue;
                }
            }
        }

        // Safe inline underline: <u>text</u>
        if let Some(after) = rest.strip_prefix("<u>")
            && let Some(end_u) = after.find("</u>")
        {
            let inner = &after[..end_u];
            let start_char = char_len(&text);
            text.push_str(inner);
            let end_char = char_len(&text);
            if start_char < end_char {
                spans.push(Span {
                    start: start_char,
                    end: end_char,
                    marks: vec![Mark::Underline],
                    fg: None,
                    bg: None,
                    link: None,
                });
            }
            rest = &after[end_u + 4..];
            continue;
        }

        // Safe inline font color: <span style="color:#RRGGBB">text</span>
        if let Some(after) = rest.strip_prefix("<span style=\"color:")
            && let Some(q_end) = after.find("\">")
            && let Some(close_span) = after[q_end + 2..].find("</span>")
        {
            let color = after[..q_end].trim();
            if is_safe_color_token(color) {
                let inner = &after[q_end + 2..q_end + 2 + close_span];
                let start_char = char_len(&text);
                text.push_str(inner);
                let end_char = char_len(&text);
                if start_char < end_char {
                    spans.push(Span {
                        start: start_char,
                        end: end_char,
                        marks: Vec::new(),
                        fg: Some(color.to_string()),
                        bg: None,
                        link: None,
                    });
                }
                rest = &after[q_end + 2 + close_span + 7..];
                continue;
            }
        }

        // Safe inline highlight color: <mark style="background:#RRGGBB">text</mark>
        if let Some(after) = rest.strip_prefix("<mark style=\"background:")
            && let Some(q_end) = after.find("\">")
            && let Some(close_mark) = after[q_end + 2..].find("</mark>")
        {
            let color = after[..q_end].trim();
            if is_safe_color_token(color) {
                let inner = &after[q_end + 2..q_end + 2 + close_mark];
                let start_char = char_len(&text);
                text.push_str(inner);
                let end_char = char_len(&text);
                if start_char < end_char {
                    spans.push(Span {
                        start: start_char,
                        end: end_char,
                        marks: Vec::new(),
                        fg: None,
                        bg: Some(color.to_string()),
                        link: None,
                    });
                }
                rest = &after[q_end + 2 + close_mark + 7..];
                continue;
            }
        }

        let matched = if let Some(after) = rest.strip_prefix("**") {
            after.find("**").map(|end| ("**", Mark::Bold, end))
        } else if let Some(after) = rest.strip_prefix("~~") {
            after.find("~~").map(|end| ("~~", Mark::Strikethrough, end))
        } else if let Some(after) = rest.strip_prefix('*') {
            after.find('*').map(|end| ("*", Mark::Italic, end))
        } else if let Some(after) = rest.strip_prefix('`') {
            after.find('`').map(|end| ("`", Mark::Code, end))
        } else {
            None
        };

        if let Some((delim, mark, end_byte)) = matched {
            let inner = &rest[delim.len()..delim.len() + end_byte];
            let start_char = char_len(&text);
            text.push_str(inner);
            let end_char = char_len(&text);
            if start_char < end_char {
                spans.push(Span {
                    start: start_char,
                    end: end_char,
                    marks: vec![mark],
                    fg: None,
                    bg: None,
                    link: None,
                });
            }
            rest = &rest[delim.len() + end_byte + delim.len()..];
        } else {
            let ch = rest.chars().next().expect("non-empty");
            text.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }

    (text, spans)
}

fn is_safe_color_token(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'#' | b',' | b'.' | b'(' | b')' | b' ' | b'%'))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Bulk-exports all non-trashed, unlocked notes into a `.zip` archive of Markdown files
/// organized by folder name, with YAML frontmatter.
///
/// Notes with `is_locked = true` or inside a locked folder (`folder.is_locked = true`) are
/// excluded so unauthenticated bulk exports never leak private notes.
pub fn export_notes_to_zip(
    dest_zip: &Path,
    notes: &[Note],
    folders: &[Folder],
) -> Result<usize, CoreError> {
    let locked_folders: std::collections::HashSet<i64> =
        folders.iter().filter(|f| f.is_locked).map(|f| f.id).collect();
    let folder_map: HashMap<i64, String> = folders
        .iter()
        .map(|f| (f.id, sanitize_filename(&f.name)))
        .collect();

    let file = std::fs::File::create(dest_zip).map_err(|e| CoreError::Json(e.to_string()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut used_paths: HashMap<String, usize> = HashMap::new();
    let mut exported = 0usize;

    for note in notes.iter().filter(|n| {
        !n.is_trashed
            && !n.is_locked
            && !n
                .folder_id
                .is_some_and(|fid| locked_folders.contains(&fid))
    }) {
        let doc = RichDoc::from_json(&note.body_json)
            .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
        let folder_seg = note
            .folder_id
            .and_then(|fid| folder_map.get(&fid))
            .map(String::as_str)
            .unwrap_or("Unfiled");

        let base_name = sanitize_filename(&note.title);
        let candidate = format!("{folder_seg}/{base_name}.md");
        let count = used_paths.entry(candidate.clone()).or_insert(0);
        *count += 1;
        let final_path = if *count == 1 {
            candidate
        } else {
            format!("{folder_seg}/{base_name}-{}.md", *count)
        };

        let mut content = format!(
            "---\ntitle: \"{}\"\nuuid: {}\npinned: {}\ncreated_at: {}\nupdated_at: {}\n---\n\n",
            note.title.replace('"', "\\\""),
            note.uuid,
            note.is_pinned,
            note.created_at,
            note.updated_at
        );
        content.push_str(&rich_doc_to_markdown("", &doc));

        zip.start_file(&final_path, options)
            .map_err(|e| CoreError::Json(e.to_string()))?;
        zip.write_all(content.as_bytes())
            .map_err(|e| CoreError::Json(e.to_string()))?;
        exported += 1;
    }

    zip.finish().map_err(|e| CoreError::Json(e.to_string()))?;
    Ok(exported)
}
