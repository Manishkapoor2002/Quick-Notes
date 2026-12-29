use std::time::Instant;

use notes_core::{Block, Mark, NewNote, NoteFilter, RichDoc, Span};
use notes_db::{migrations::open_configured_connection, repo};
use tempfile::TempDir;

const NOTE_COUNT: usize = 2_000;

fn build_rich_doc(idx: usize) -> RichDoc {
    let mut blocks = Vec::with_capacity(12);
    for p in 0..8 {
        let text = format!(
            "Paragraph {p} of note {idx}: local-first crash-safe Linux desktop notes written in Rust with GTK 4, Libadwaita, and SQLite WAL/FTS5. Performance measurement payload with UTF-8: नमस्ते 世界 🚀."
        );
        let spans = if p % 2 == 0 {
            vec![
                Span {
                    start: 0,
                    end: 11,
                    marks: vec![Mark::Bold],
                    fg: None,
                    bg: None,
                    link: None,
                },
                Span {
                    start: 15,
                    end: 25,
                    marks: vec![Mark::Italic, Mark::Underline],
                    fg: Some("#1d4ed8".into()),
                    bg: None,
                    link: None,
                },
            ]
        } else {
            Vec::new()
        };
        blocks.push(Block {
            text,
            spans,
            ..Default::default()
        });
    }
    if idx % 5 == 0 {
        blocks.push(Block::checklist("Review SQLite query plan", true));
        blocks.push(Block::checklist("Profile typing latency", false));
    }
    if idx % 10 == 0 {
        blocks.push(Block::table(4, 4));
    }
    RichDoc { version: 1, blocks }
}

fn time_median<F: FnMut()>(iters: usize, mut f: F) -> std::time::Duration {
    // Warmup
    f();
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let start = Instant::now();
        f();
        samples.push(start.elapsed());
    }
    samples.sort();
    samples[iters / 2]
}

#[test]
#[ignore]
fn perf_baseline_2000_notes() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("notes.db");
    let conn = open_configured_connection(&db_path).unwrap();

    let mut folder_ids = Vec::new();
    for i in 0..10 {
        let f = repo::create_folder(&conn, &format!("Folder {i}"), Some("#3584e4")).unwrap();
        folder_ids.push(f.id);
    }

    let sample_docs: Vec<RichDoc> = (0..20).map(build_rich_doc).collect();
    let mut last_note_id = 0i64;
    let mut first_tag_id = 0i64;

    let t_insert = Instant::now();
    conn.execute_batch("BEGIN;").unwrap();
    for i in 0..NOTE_COUNT {
        let note = repo::create_note(
            &conn,
            &NewNote {
                folder_id: Some(folder_ids[i % folder_ids.len()]),
                title: format!("Performance Note #{i}"),
                doc: sample_docs[i % sample_docs.len()].clone(),
                is_pinned: i % 50 == 0,
                is_sticky_open: i % 500 == 1,
                ..Default::default()
            },
        )
        .unwrap();
        last_note_id = note.id;
        let tag = repo::add_tag_to_note(&conn, note.id, &format!("tag-{}", i % 20)).unwrap();
        if first_tag_id == 0 {
            first_tag_id = tag.id;
        }
        if i % 100 == 0 {
            repo::set_note_trashed(&conn, note.id, true).unwrap();
        }
    }
    conn.execute_batch("COMMIT;").unwrap();
    let insert_ms = t_insert.elapsed().as_secs_f64() * 1000.0;

    let db_bytes = std::fs::metadata(&db_path).unwrap().len();

    let iters = 15;
    let d_all = time_median(iters, || {
        let r = repo::note_summaries(&conn, NoteFilter::All, "", &[], &[]).unwrap();
        assert!(!r.is_empty());
    });
    let d_pinned = time_median(iters, || {
        let r = repo::note_summaries(&conn, NoteFilter::Pinned, "", &[], &[]).unwrap();
        assert!(!r.is_empty());
    });
    let d_checklists = time_median(iters, || {
        let r = repo::note_summaries(&conn, NoteFilter::Checklists, "", &[], &[]).unwrap();
        assert!(!r.is_empty());
    });
    let d_folder = time_median(iters, || {
        let r = repo::note_summaries(&conn, NoteFilter::Folder(folder_ids[0]), "", &[], &[]).unwrap();
        assert!(!r.is_empty());
    });
    let d_tag = time_median(iters, || {
        let r = repo::note_summaries(&conn, NoteFilter::Tag(first_tag_id), "", &[], &[]).unwrap();
        assert!(!r.is_empty());
    });
    let d_trash = time_median(iters, || {
        let r = repo::note_summaries(&conn, NoteFilter::Trash, "", &[], &[]).unwrap();
        assert!(!r.is_empty());
    });
    let d_search = time_median(iters, || {
        let r = repo::search_notes(&conn, "SQLite WAL", false, &[], &[], 50).unwrap();
        assert!(!r.is_empty());
    });
    let d_tags = time_median(iters, || {
        let r = repo::list_tags(&conn).unwrap();
        assert_eq!(r.len(), 20);
    });
    let d_stickies = time_median(iters, || {
        let r = repo::list_open_sticky_notes(&conn).unwrap();
        assert!(!r.is_empty());
    });
    let d_list_checklists = time_median(iters, || {
        let r = repo::list_notes(&conn, NoteFilter::Checklists).unwrap();
        assert!(!r.is_empty());
    });

    // Update note content (new text, triggers revision + FTS)
    let mut counter = 0usize;
    let d_update = time_median(11, || {
        counter += 1;
        let doc = build_rich_doc(counter);
        repo::update_note_content(&conn, last_note_id, &format!("Updated #{counter}"), &doc)
            .unwrap();
    });

    // Update note content (formatting-only change, same plain_text)
    let base_doc = build_rich_doc(0);
    repo::update_note_content(&conn, last_note_id, "Fmt Test", &base_doc).unwrap();
    let mut fmt_toggle = false;
    let d_update_fmt = time_median(11, || {
        fmt_toggle = !fmt_toggle;
        let mut d = base_doc.clone();
        if fmt_toggle {
            d.blocks[1].spans.push(Span {
                start: 0,
                end: 5,
                marks: vec![Mark::Bold],
                fg: None,
                bg: None,
                link: None,
            });
        }
        repo::update_note_content(&conn, last_note_id, "Fmt Test", &d).unwrap();
    });

    // RichDoc serde sizes & timing
    let table_doc = build_rich_doc(10);
    let json = table_doc.to_json().unwrap();
    let d_to_json = time_median(101, || {
        let _ = table_doc.to_json().unwrap();
    });
    let d_from_json = time_median(101, || {
        let _ = RichDoc::from_json(&json).unwrap();
    });
    let d_plain = time_median(101, || {
        let _ = table_doc.to_plain_text();
    });

    // Cold reopen time
    drop(conn);
    let d_reopen = time_median(5, || {
        let c = open_configured_connection(&db_path).unwrap();
        drop(c);
    });

    println!("=== PERF BENCH ({NOTE_COUNT} notes, db={db_bytes} B, insert={insert_ms:.1} ms) ===");
    println!("summaries/All         : {:>9.3} ms", d_all.as_secs_f64() * 1000.0);
    println!("summaries/Pinned      : {:>9.3} ms", d_pinned.as_secs_f64() * 1000.0);
    println!("summaries/Checklists  : {:>9.3} ms", d_checklists.as_secs_f64() * 1000.0);
    println!("summaries/Folder      : {:>9.3} ms", d_folder.as_secs_f64() * 1000.0);
    println!("summaries/Tag         : {:>9.3} ms", d_tag.as_secs_f64() * 1000.0);
    println!("summaries/Trash       : {:>9.3} ms", d_trash.as_secs_f64() * 1000.0);
    println!("list_notes/Checklists : {:>9.3} ms", d_list_checklists.as_secs_f64() * 1000.0);
    println!("search_notes          : {:>9.3} ms", d_search.as_secs_f64() * 1000.0);
    println!("list_tags             : {:>9.3} ms", d_tags.as_secs_f64() * 1000.0);
    println!("list_open_stickies    : {:>9.3} ms", d_stickies.as_secs_f64() * 1000.0);
    println!("update_content (text) : {:>9.3} ms", d_update.as_secs_f64() * 1000.0);
    println!("update_content (fmt)  : {:>9.3} ms", d_update_fmt.as_secs_f64() * 1000.0);
    println!("RichDoc JSON size     : {:>9} B", json.len());
    println!("RichDoc::to_json      : {:>9.3} us", d_to_json.as_secs_f64() * 1_000_000.0);
    println!("RichDoc::from_json    : {:>9.3} us", d_from_json.as_secs_f64() * 1_000_000.0);
    println!("RichDoc::to_plain_text: {:>9.3} us", d_plain.as_secs_f64() * 1_000_000.0);
    println!("reopen_connection     : {:>9.3} ms", d_reopen.as_secs_f64() * 1000.0);
}
