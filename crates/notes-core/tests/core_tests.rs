use notes_core::{
    Block, BlockType, CoreError, Mark, RichDoc, Span, byte_to_char_index, char_len,
    char_range_to_byte_range, sanitize_fts5_query, slice_chars,
};

#[test]
fn utf8_char_offsets_handle_emojis_devanagari_cjk() {
    // Mix of ASCII, ZWJ family emoji (7 chars), Devanagari (6 chars), and CJK
    let text = "Hi 👨‍👩‍👧‍👦 नमस्ते 世界!";
    assert_eq!(char_len(text), 21);

    // Slice "नमस्ते" (char indices 11..17)
    assert_eq!(slice_chars(text, 11, 17).unwrap(), "नमस्ते");
    // Slice "世界!" (char indices 18..21)
    assert_eq!(slice_chars(text, 18, 21).unwrap(), "世界!");

    // Byte range conversion round-trip
    let range = char_range_to_byte_range(text, 3, 10).unwrap();
    assert_eq!(&text[range.clone()], "👨‍👩‍👧‍👦");
    assert_eq!(byte_to_char_index(text, range.start).unwrap(), 3);
    assert_eq!(byte_to_char_index(text, range.end).unwrap(), 10);

    // Out-of-bounds char range must error, never panic
    assert!(matches!(
        char_range_to_byte_range(text, 5, 99),
        Err(CoreError::InvalidCharRange { .. })
    ));

    // Mid-codepoint byte index must error
    let mid_emoji = range.start + 1;
    assert!(matches!(
        byte_to_char_index(text, mid_emoji),
        Err(CoreError::InvalidByteBoundary { .. })
    ));
}

#[test]
fn rich_doc_roundtrip_and_validation() {
    let doc = RichDoc {
        version: 1,
        blocks: vec![
            Block {
                block_type: BlockType::Heading,
                level: Some(1),
                checked: None,
                indent: 0,
                text: "Quick Notes 🚀".to_string(),
                spans: vec![Span {
                    start: 6,
                    end: 13,
                    marks: vec![Mark::Bold],
                    fg: None,
                    bg: Some("#FEF08A".to_string()),
                }],
            },
            Block::checklist("Buy groceries 🛒", false),
        ],
    };

    let json = doc.to_json().unwrap();
    let parsed = RichDoc::from_json(&json).unwrap();
    assert_eq!(parsed, doc);
    assert_eq!(parsed.to_plain_text(), "Quick Notes 🚀\nBuy groceries 🛒");
    assert!(parsed.has_checklist());

    // Invalid span range (> char_len) must fail validation
    let mut bad = doc.clone();
    bad.blocks[0].spans[0].end = 999;
    assert!(matches!(
        bad.validate(),
        Err(CoreError::InvalidCharRange { .. })
    ));

    // Unsupported version must fail
    let mut bad_ver = doc;
    bad_ver.version = 99;
    assert_eq!(bad_ver.validate(), Err(CoreError::UnsupportedVersion(99)));
}

#[test]
fn fts5_query_sanitizer_handles_edge_cases() {
    assert_eq!(sanitize_fts5_query(""), None);
    assert_eq!(sanitize_fts5_query("   \t\n  "), None);
    assert_eq!(
        sanitize_fts5_query("c++ not"),
        Some("\"c++\" \"not\"*".to_string())
    );
    assert_eq!(
        sanitize_fts5_query("don't \"unclosed"),
        Some("\"don't\" \"\"\"unclosed\"*".to_string())
    );
    assert_eq!(
        sanitize_fts5_query("rust"),
        Some("\"rust\"*".to_string())
    );
}
