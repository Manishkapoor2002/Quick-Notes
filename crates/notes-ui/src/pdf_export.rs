use std::path::Path;

use gtk4::cairo;
use gtk4::gdk;
use gtk4::prelude::*;
use notes_core::{BlockType, RichDoc};

const PAGE_W: f64 = 595.0; // A4 width in points
const PAGE_H: f64 = 842.0; // A4 height in points
const MARGIN: f64 = 48.0;
const CONTENT_W: f64 = PAGE_W - 2.0 * MARGIN;

/// Exports a note (`title` + `RichDoc`) to an offline A4 PDF using Cairo.
pub fn export_note_to_pdf(title: &str, doc: &RichDoc, dest_path: &Path) -> Result<(), String> {
    let surface = cairo::PdfSurface::new(PAGE_W, PAGE_H, dest_path)
        .map_err(|e| format!("Failed to create PDF surface: {e}"))?;
    let cr = cairo::Context::new(&surface)
        .map_err(|e| format!("Failed to create Cairo context: {e}"))?;

    let mut y = MARGIN + 20.0;

    let ensure_space = |cr: &cairo::Context, y: &mut f64, needed: f64| -> Result<(), String> {
        if *y + needed > PAGE_H - MARGIN {
            cr.show_page().map_err(|e| e.to_string())?;
            *y = MARGIN + 16.0;
        }
        Ok(())
    };

    // Title
    if !title.trim().is_empty() {
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(20.0);
        cr.set_source_rgb(0.06, 0.09, 0.16);
        for line in wrap_text_chars(title.trim(), 48) {
            ensure_space(&cr, &mut y, 26.0)?;
            cr.move_to(MARGIN, y);
            cr.show_text(&line).map_err(|e| e.to_string())?;
            y += 26.0;
        }
        y += 8.0;
    }

    for (idx, block) in doc.blocks.iter().enumerate() {
        let indent_x = f64::from(block.indent) * 18.0;
        let x = MARGIN + indent_x;

        match block.block_type {
            BlockType::Image => {
                if let Some(media_path) = &block.media_path {
                    let is_confined_media = (|| {
                        let base = std::fs::canonicalize(notes_desktop::paths::media_dir()).ok()?;
                        let target = std::fs::canonicalize(media_path).ok()?;
                        Some(target.starts_with(&base))
                    })()
                    .unwrap_or(false);
                    if is_confined_media
                        && let Ok(texture) = gdk::Texture::from_filename(media_path) {
                            let w_px = texture.width() as usize;
                            let h_px = texture.height() as usize;
                            let max_bytes = 64usize * 1024 * 1024;
                            let buf_bytes = w_px.saturating_mul(h_px).saturating_mul(4);
                            if w_px > 0 && h_px > 0 && w_px <= 8192 && h_px <= 8192 && buf_bytes <= max_bytes {
                                let mut rgba = vec![0u8; buf_bytes];
                            texture.download(&mut rgba, w_px * 4);
                            // Convert RGBA -> Cairo ARGB32 (premultiplied little-endian BGRA)
                            for px in rgba.as_chunks_mut::<4>().0 {
                                let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
                                px[0] = b;
                                px[1] = g;
                                px[2] = r;
                                px[3] = a;
                            }
                            if let Ok(img_surf) = cairo::ImageSurface::create_for_data(
                                rgba,
                                cairo::Format::ARgb32,
                                w_px as i32,
                                h_px as i32,
                                (w_px * 4) as i32,
                            ) {
                                let max_w = (CONTENT_W - indent_x).max(100.0);
                                let scale = (max_w / w_px as f64).min(1.0).min(260.0 / h_px as f64);
                                let draw_h = h_px as f64 * scale;
                                ensure_space(&cr, &mut y, draw_h + 12.0)?;
                                cr.save().map_err(|e| e.to_string())?;
                                cr.translate(x, y);
                                cr.scale(scale, scale);
                                cr.set_source_surface(&img_surf, 0.0, 0.0)
                                    .map_err(|e| e.to_string())?;
                                cr.paint().map_err(|e| e.to_string())?;
                                cr.restore().map_err(|e| e.to_string())?;
                                y += draw_h + 12.0;
                            }
                        }
                    }
                }
            }
            BlockType::Table => {
                if let Some(table) = &block.table {
                    let row_h = 24.0;
                    for row in &table.rows {
                        let visible_cells: Vec<_> =
                            row.iter().filter(|c| !c.merged_hidden).collect();
                        if visible_cells.is_empty() {
                            continue;
                        }
                        ensure_space(&cr, &mut y, row_h + 4.0)?;
                        let col_w = (CONTENT_W - indent_x) / visible_cells.len() as f64;
                        let mut cx = x;
                        for cell in visible_cells {
                            cr.set_source_rgb(0.8, 0.84, 0.88);
                            cr.set_line_width(0.8);
                            cr.rectangle(cx, y, col_w, row_h);
                            cr.stroke().map_err(|e| e.to_string())?;

                            let (r, g, b) = cell
                                .fg
                                .as_deref()
                                .and_then(parse_hex_rgb)
                                .unwrap_or((0.06, 0.09, 0.16));
                            cr.set_source_rgb(r, g, b);
                            let weight = if cell.bold {
                                cairo::FontWeight::Bold
                            } else {
                                cairo::FontWeight::Normal
                            };
                            let slant = if cell.italic {
                                cairo::FontSlant::Italic
                            } else {
                                cairo::FontSlant::Normal
                            };
                            cr.select_font_face("Sans", slant, weight);
                            cr.set_font_size(10.0);
                            let cell_line: String = cell.text.chars().take(24).collect();
                            cr.move_to(cx + 6.0, y + 16.0);
                            cr.show_text(&cell_line).map_err(|e| e.to_string())?;
                            cx += col_w;
                        }
                        y += row_h;
                    }
                    y += 10.0;
                }
            }
            _ => {
                let (font_size, weight, line_h) = match block.block_type {
                    BlockType::Heading => match block.level.unwrap_or(1) {
                        1 => (16.0, cairo::FontWeight::Bold, 22.0),
                        2 => (14.0, cairo::FontWeight::Bold, 19.0),
                        _ => (12.5, cairo::FontWeight::Bold, 17.0),
                    },
                    _ => (11.0, cairo::FontWeight::Normal, 16.0),
                };

                let prefix = match block.block_type {
                    BlockType::Checklist => {
                        if block.checked.unwrap_or(false) {
                            "[x] "
                        } else {
                            "[ ] "
                        }
                    }
                    BlockType::Bullet => "• ",
                    BlockType::Ordered => &format!("{}. ", idx + 1),
                    _ => "",
                };

                let (r, g, b) = block
                    .spans
                    .iter()
                    .find_map(|s| s.fg.as_deref())
                    .and_then(parse_hex_rgb)
                    .unwrap_or((0.06, 0.09, 0.16));

                let family = if block.block_type == BlockType::Code {
                    "Monospace"
                } else {
                    "Sans"
                };
                cr.select_font_face(family, cairo::FontSlant::Normal, weight);
                cr.set_font_size(font_size);
                cr.set_source_rgb(r, g, b);

                let full_line = format!("{prefix}{}", block.text);
                let max_chars = ((CONTENT_W - indent_x) / (font_size * 0.52)).max(24.0) as usize;
                let lines = if full_line.is_empty() {
                    vec![String::new()]
                } else {
                    wrap_text_chars(&full_line, max_chars)
                };
                for l in lines {
                    ensure_space(&cr, &mut y, line_h)?;
                    cr.move_to(x, y);
                    cr.show_text(&l).map_err(|e| e.to_string())?;
                    y += line_h;
                }
                y += 3.0;
            }
        }
    }

    surface.finish();
    surface.status().map_err(|e| e.to_string())
}

fn parse_hex_rgb(hex: &str) -> Option<(f64, f64, f64)> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f64 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f64 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f64 / 255.0;
    Some((r, g, b))
}

fn wrap_text_chars(text: &str, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut count = 0usize;
    for word in text.split_inclusive(' ') {
        let wlen = word.chars().count();
        if count + wlen > max_chars && !cur.is_empty() {
            out.push(cur.trim_end().to_string());
            cur = String::new();
            count = 0;
        }
        cur.push_str(word);
        count += wlen;
    }
    if !cur.is_empty() {
        out.push(cur.trim_end().to_string());
    }
    out
}
