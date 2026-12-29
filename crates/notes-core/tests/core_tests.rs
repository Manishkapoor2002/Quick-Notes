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

    // Bulk ZIP export follows the moved sequence.
    let mut doc = doc;
    doc.move_block(3, 0);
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
    {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&tmp).unwrap()).unwrap();
        let mut md = String::new();
        zip.by_index(0).unwrap().read_to_string(&mut md).unwrap();
        assert!(md.find("Write tests").unwrap() < md.find("Section 🚀").unwrap());
    }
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
    let img_path = "/home/user/.local/share/quicknotes/media/sample.png";
    let doc = RichDoc {
        version: notes_core::RICH_DOC_VERSION,
        blocks: vec![
            Block::paragraph("Before"),
            Block {
                block_type: BlockType::Image,
                media_path: Some(img_path.to_string()),
                ..Default::default()
            },
            Block::paragraph("After"),
        ],
    };

    let md = rich_doc_to_markdown("Img Note", &doc);
    let body = md
        .strip_prefix("# Img Note\n\n")
        .unwrap_or(&md);
    let parsed = notes_core::export::markdown_body_to_rich_doc(body);
    assert_eq!(parsed.blocks.len(), 3);
    assert_eq!(parsed.blocks[1].block_type, BlockType::Image);
    assert_eq!(parsed.blocks[1].media_path.as_deref(), Some(img_path));

    // Also normalizes file:// URIs and leaves empty targets as plain text
    let uri_parsed = notes_core::export::markdown_body_to_rich_doc(&format!(
        "![shot](file://{img_path})\n![empty]()"
    ));
    assert_eq!(uri_parsed.blocks[0].block_type, BlockType::Image);
    assert_eq!(uri_parsed.blocks[0].media_path.as_deref(), Some(img_path));
    assert_eq!(uri_parsed.blocks[1].block_type, BlockType::Paragraph);
}

#[test]
fn markdown_rich_features_roundtrip() {
    let mut table = Block::table(2, 2).table.expect("table data");
    table.rows[0][0].text = "Item".into();
    table.rows[0][0].bold = true;
    table.rows[0][0].fg = Some("#e95420".into());

    let doc = RichDoc {
        version: notes_core::RICH_DOC_VERSION,
        blocks: vec![
            Block {
                block_type: BlockType::Paragraph,
                text: "Underlined Color Highlight".into(),
                spans: vec![
                    Span {
                        start: 0,
                        end: 10,
                        marks: vec![Mark::Underline],
                        fg: None,
                        bg: None,
                        link: None,
                    },
                    Span {
                        start: 11,
                        end: 16,
                        marks: vec![],
                        fg: Some("#cc0000".into()),
                        bg: None,
                        link: None,
                    },
                    Span {
                        start: 17,
                        end: 26,
                        marks: vec![],
                        fg: None,
                        bg: Some("#fff3b0".into()),
                        link: None,
                    },
                ],
                ..Default::default()
            },
            Block {
                block_type: BlockType::Image,
                media_path: Some("/home/user/.local/share/quicknotes/media/pic.png".into()),
                media_width: Some(520),
                ..Default::default()
            },
            Block {
                block_type: BlockType::Table,
                table: Some(table),
                ..Default::default()
            },
        ],
    };

    let md = rich_doc_to_markdown("Rich MD", &doc);
    assert!(md.contains("<u>Underlined</u>"));
    assert!(md.contains("<span style=\"color:#cc0000\">Color</span>"));
    assert!(md.contains("<mark style=\"background:#fff3b0\">Highlight</mark>"));
    assert!(md.contains("<!-- qn-width:520 -->"));
    assert!(md.contains("<!-- qn-table:"));

    let body = md.strip_prefix("# Rich MD\n\n").unwrap_or(&md);
    let parsed = notes_core::export::markdown_body_to_rich_doc(body);
    assert_eq!(parsed.blocks[0].spans[0].marks, vec![Mark::Underline]);
    assert_eq!(parsed.blocks[0].spans[1].fg.as_deref(), Some("#cc0000"));
    assert_eq!(parsed.blocks[0].spans[2].bg.as_deref(), Some("#fff3b0"));
    assert_eq!(parsed.blocks[1].media_width, Some(520));
    let ptbl = parsed.blocks[2].table.as_ref().expect("table preserved");
    assert!(ptbl.rows[0][0].bold);
    assert_eq!(ptbl.rows[0][0].fg.as_deref(), Some("#e95420"));
}

#[test]
fn every_block_and_original_gap_preserves_the_other_blocks() {
    use notes_core::MoveResult;
    for n in 0..=9 {
        let mut original = RichDoc::empty();
        original.blocks = (0..n).map(|i| Block::paragraph(i.to_string())).collect();
        for from in 0..=n {
            for gap in 0..=n + 1 {
                let mut doc = original.clone();
                let result = doc.move_block(from, gap);
                if from == n || gap > n {
                    assert_eq!(result, MoveResult::Invalid);
                } else if gap == from || gap == from + 1 {
                    assert_eq!(result, MoveResult::Unchanged);
                } else {
                    let MoveResult::Moved(m) = result else {
                        panic!("missing move")
                    };
                    let mut expected = original.blocks.clone();
                    expected.insert(gap, original.blocks[from].clone());
                    expected.remove(from + usize::from(gap <= from));
                    assert_eq!(doc.blocks, expected);
                    for i in 0..n {
                        assert_eq!(doc.blocks[m.map_index(i)], original.blocks[i]);
                    }
                    let inverse_gap = from + usize::from(from > m.to);
                    doc.move_block(m.to, inverse_gap);
                }
                assert_eq!(doc, original);
            }
        }
    }
}

#[test]
fn moving_identical_labels_preserves_metadata_and_export_order() {
    let mut first = Block::checklist("same", true);
    first.spans.push(Span {
        start: 0,
        end: 4,
        marks: vec![Mark::Bold],
        fg: None,
        bg: None,
        link: None,
    });
    let second = Block::checklist("same", false);
    let mut doc = RichDoc::empty();
    doc.blocks = vec![first.clone(), Block::paragraph("界🙂"), second.clone()];
    doc.move_block(0, 3);
    assert_eq!(doc.blocks[1], second);
    assert_eq!(doc.blocks[2], first);
    assert_eq!(RichDoc::from_json(&doc.to_json().unwrap()).unwrap(), doc);
    for export in [
        rich_doc_to_markdown("", &doc),
        rich_doc_to_plain_text("", &doc),
    ] {
        assert!(export.find("界🙂").unwrap() < export.find("same").unwrap());
    }
}
