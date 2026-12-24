use notes_core::{
    Block, BlockType, CoreError, Folder, Mark, Note, NoteStyle, RichDoc, Span, byte_to_char_index,
    char_len, char_range_to_byte_range, export_notes_to_zip, markdown_to_rich_doc,
    rich_doc_to_markdown, rich_doc_to_plain_text, sanitize_fts5_query, slice_chars,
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
                    link: None,
                }],
                ..Default::default()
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

#[test]
fn markdown_and_zip_export_import_roundtrip() {
    let doc = RichDoc {
        version: 1,
        blocks: vec![
            Block {
                block_type: BlockType::Heading,
                level: Some(2),
                checked: None,
                indent: 0,
                text: "Section 🚀".into(),
                spans: vec![],
                ..Default::default()
            },
            Block {
                block_type: BlockType::Paragraph,
                level: None,
                checked: None,
                indent: 0,
                text: "Hello world!".into(),
                spans: vec![Span {
                    start: 6,
                    end: 11,
                    marks: vec![Mark::Bold],
                    fg: None,
                    bg: None,
                    link: None,
                }],
                ..Default::default()
            },
            Block::checklist("Buy milk", true),
            Block::checklist("Write tests", false),
        ],
    };

    let md = rich_doc_to_markdown("My Note", &doc);
    assert!(md.contains("# My Note"));
    assert!(md.contains("**world**"));
    assert!(md.contains("- [x] Buy milk"));
    assert!(md.contains("- [ ] Write tests"));

    let (parsed_title, parsed_doc) = markdown_to_rich_doc(&md);
    assert_eq!(parsed_title, "My Note");
    assert_eq!(parsed_doc.blocks.len(), 4);
    assert_eq!(parsed_doc.blocks[0].block_type, BlockType::Heading);
    assert_eq!(parsed_doc.blocks[1].spans[0].marks, vec![Mark::Bold]);
    assert_eq!(parsed_doc.blocks[2].checked, Some(true));
    assert_eq!(parsed_doc.blocks[3].checked, Some(false));

    let txt = rich_doc_to_plain_text("My Note", &doc);
    assert!(txt.contains("[x] Buy milk"));

    // Bulk ZIP export
    let tmp = std::env::temp_dir().join("quicknotes_test_export.zip");
    let note = Note {
        id: 1,
        uuid: "u1".into(),
        folder_id: Some(10),
        title: "My Note".into(),
        body_json: doc.to_json().unwrap(),
        plain_text: doc.to_plain_text(),
        style: NoteStyle::default(),
        is_pinned: true,
        is_sticky_open: false,
        sticky_width: 320,
        sticky_height: 340,
        is_trashed: false,
        is_locked: false,
        created_at: 100,
        updated_at: 200,
    };
    let folder = Folder {
        id: 10,
        name: "Work".into(),
        color_hex: None,
        sort_order: 0,
        is_locked: false,
        is_trashed: false,
        created_at: 100,
    };
    let count = export_notes_to_zip(&tmp, &[note.clone()], &[folder]).unwrap();
    assert_eq!(count, 1);
    assert!(tmp.exists());
    let _ = std::fs::remove_file(&tmp);

    // Locked notes and notes inside locked folders must be excluded from bulk ZIP export
    let mut locked_note = note.clone();
    locked_note.id = 2;
    locked_note.is_locked = true;
    let locked_folder = Folder {
        id: 20,
        name: "..".into(),
        color_hex: None,
        sort_order: 0,
        is_locked: true,
        is_trashed: false,
        created_at: 100,
    };
    let mut folder_locked_note = note;
    folder_locked_note.id = 3;
    folder_locked_note.folder_id = Some(20);
    let locked_count = export_notes_to_zip(
        &tmp,
        &[locked_note, folder_locked_note],
        &[locked_folder],
    )
    .unwrap();
    assert_eq!(locked_count, 0);
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn markdown_image_roundtrip_preserves_image_block() {
    let doc = RichDoc {
        version: notes_core::RICH_DOC_VERSION,
        blocks: vec![
            Block::paragraph("Before image"),
            Block {
                block_type: BlockType::Image,
                media_path: Some("/home/user/.local/share/quicknotes/media/img-123.png".into()),
                ..Default::default()
            },
            Block::paragraph("After image"),
        ],
    };
    let md = rich_doc_to_markdown("Img Test", &doc);
    let body = md.strip_prefix("# Img Test\n\n").unwrap_or(&md);
    let parsed = notes_core::export::markdown_body_to_rich_doc(body);
    let img_block = parsed
        .blocks
        .iter()
        .find(|b| b.block_type == BlockType::Image)
        .expect("image block must survive Markdown roundtrip");
    assert_eq!(
        img_block.media_path.as_deref(),
        Some("/home/user/.local/share/quicknotes/media/img-123.png")
    );
}

#[test]
fn rich_doc_move_block_reorders_preserving_content() {
    let mut doc = RichDoc {
        version: notes_core::RICH_DOC_VERSION,
        blocks: vec![
            Block::paragraph("First"),
            Block::checklist("Second", true),
            Block::image("/tmp/a.png"),
            Block::paragraph("Fourth"),
        ],
    };
    assert!(doc.move_block(0, 2));
    assert_eq!(doc.blocks[0].text, "Second");
    assert_eq!(doc.blocks[1].block_type, BlockType::Image);
    assert_eq!(doc.blocks[2].text, "First");
    assert_eq!(doc.blocks[3].text, "Fourth");
    assert!(!doc.move_block(1, 1));
    assert!(!doc.move_block(0, 99));
}
