use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use notes_core::{CellAlign, TableCell, TableData};

thread_local! {
    static TABLE_REGISTRY: RefCell<HashMap<String, Rc<RefCell<TableData>>>> =
        RefCell::new(HashMap::new());
}

pub fn get_table_data(id: &str) -> Option<TableData> {
    TABLE_REGISTRY.with(|reg| reg.borrow().get(id).map(|t| t.borrow().clone()))
}

pub fn build_table_widget(
    initial: TableData,
    editable: bool,
    on_changed: Rc<dyn Fn()>,
) -> (String, gtk4::Box) {
    let id = glib::uuid_string_random().to_string();
    let data = Rc::new(RefCell::new(initial));
    TABLE_REGISTRY.with(|reg| {
        reg.borrow_mut().insert(id.clone(), data.clone());
    });

    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    outer.set_widget_name(&format!("table:{id}"));

    let active_cell: Rc<RefCell<(usize, usize)>> = Rc::new(RefCell::new((0, 0)));

    // Clean single Edit MenuButton at top-right; clicking opens all table actions in a compact popover.
    let toolbar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    let popover = gtk4::Popover::builder()
        .child(&toolbar)
        .build();
    let edit_btn = gtk4::MenuButton::builder()
        .icon_name("document-edit-symbolic")
        .label("Edit")
        .tooltip_text("Edit Table (Rows, Columns, Merge, Style, Resize, Copy/Paste)")
        .popover(&popover)
        .halign(gtk4::Align::End)
        .visible(editable)
        .css_classes(["flat", "table-edit-btn"])
        .build();
    let grid_wrap = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .halign(gtk4::Align::Start)
        .build();

    let grid = gtk4::Grid::builder()
        .row_spacing(2)
        .column_spacing(2)
        .build();

    let rebuild_grid: Rc<dyn Fn()> = {
        let grid_c = grid.clone();
        let data_c = data.clone();
        let active_c = active_cell.clone();
        let on_chg = on_changed.clone();
        Rc::new(move || {
            while let Some(child) = grid_c.first_child() {
                grid_c.remove(&child);
            }
            let cell_entries: Rc<RefCell<Vec<gtk4::Entry>>> = Rc::new(RefCell::new(Vec::new()));
            let tbl = data_c.borrow();
            for (r, row) in tbl.rows.iter().enumerate() {
                let rh = tbl.row_heights.get(r).copied().unwrap_or(32).max(24);
                for (c, cell) in row.iter().enumerate() {
                    if cell.merged_hidden {
                        continue;
                    }
                    let cw: i32 = (0..usize::from(cell.colspan.max(1)))
                        .map(|dc| tbl.col_widths.get(c + dc).copied().unwrap_or(110))
                        .sum();

                    let entry = gtk4::Entry::builder()
                        .text(&cell.text)
                        .editable(editable)
                        .width_request(cw.max(48))
                        .height_request(rh)
                        .xalign(match cell.align {
                            CellAlign::Left => 0.0,
                            CellAlign::Center => 0.5,
                            CellAlign::Right => 1.0,
                        })
                        .build();

                    // Apply inline cell styling (bold, italic, fg color) via scoped CssProvider
                    let mut css = String::from("entry { border-radius: 2px; ");
                    if cell.bold {
                        css.push_str("font-weight: bold; ");
                    }
                    if cell.italic {
                        css.push_str("font-style: italic; ");
                    }
                    if let Some(fg) = &cell.fg {
                        if gdk::RGBA::parse(fg).is_ok() {
                            css.push_str(&format!("color: {fg}; "));
                        }
                    }
                    css.push('}');
                    let provider = gtk4::CssProvider::new();
                    provider.load_from_string(&css);
                    #[allow(deprecated)]
                    entry
                        .style_context()
                        .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);

                    let act = active_c.clone();
                    let focus_ctrl = gtk4::EventControllerFocus::new();
                    focus_ctrl.connect_enter(move |_| {
                        *act.borrow_mut() = (r, c);
                    });
                    entry.add_controller(focus_ctrl);

                    // Capture Tab / Shift+Tab so focus moves smoothly between table cells
                    let my_idx = cell_entries.borrow().len();
                    cell_entries.borrow_mut().push(entry.clone());
                    let key_ctrl = gtk4::EventControllerKey::new();
                    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
                    let ce_c = cell_entries.clone();
                    key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                        let is_tab = matches!(key, gdk::Key::Tab | gdk::Key::KP_Tab);
                        let is_back_tab = key == gdk::Key::ISO_Left_Tab
                            || (is_tab && mods.contains(gdk::ModifierType::SHIFT_MASK));
                        if is_back_tab || is_tab {
                            let list = ce_c.borrow();
                            let len = list.len();
                            if len > 1 {
                                let target_idx = if is_back_tab {
                                    (my_idx + len - 1) % len
                                } else {
                                    (my_idx + 1) % len
                                };
                                list[target_idx].grab_focus();
                            }
                            return glib::Propagation::Stop;
                        }
                        glib::Propagation::Proceed
                    });
                    entry.add_controller(key_ctrl);

                    let d_edit = data_c.clone();
                    let chg_edit = on_chg.clone();
                    entry.connect_changed(move |e| {
                        if let Some(cell_mut) = d_edit
                            .borrow_mut()
                            .rows
                            .get_mut(r)
                            .and_then(|row| row.get_mut(c))
                        {
                            cell_mut.text = e.text().to_string();
                        }
                        chg_edit();
                    });

                    grid_c.attach(
                        &entry,
                        c as i32,
                        r as i32,
                        i32::from(cell.colspan.max(1)),
                        i32::from(cell.rowspan.max(1)),
                    );
                }
            }
        })
    };

    // Group buttons cleanly in rows inside the Edit popover (max 4 per row)
    let cur_row: Rc<RefCell<Option<gtk4::Box>>> = Rc::new(RefCell::new(None));
    let cur_count: Rc<RefCell<usize>> = Rc::new(RefCell::new(0));
    let add_tb_btn = |label: &str, tip: &str, f: Box<dyn Fn()>| {
        let mut count = cur_count.borrow_mut();
        let mut row_opt = cur_row.borrow_mut();
        if row_opt.is_none() || *count >= 4 {
            let r = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(4)
                .build();
            toolbar.append(&r);
            *row_opt = Some(r);
            *count = 0;
        }
        let b = gtk4::Button::builder()
            .label(label)
            .tooltip_text(tip)
            .css_classes(["flat"])
            .hexpand(true)
            .build();
        let pop_c = popover.clone();
        b.connect_clicked(move |_| {
            f();
            pop_c.popdown();
        });
        if let Some(r) = row_opt.as_ref() {
            r.append(&b);
        }
        *count += 1;
    };

    // Row & Column add/delete
    {
        let d = data.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("+Row", "Add Row", Box::new(move || {
            {
                let mut tbl = d.borrow_mut();
                let cols = tbl.rows.first().map_or(1, |r| r.len());
                tbl.rows.push((0..cols).map(|_| TableCell { rowspan: 1, colspan: 1, ..Default::default() }).collect());
                tbl.row_heights.push(32);
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("-Row", "Delete Active Row", Box::new(move || {
            {
                let mut tbl = d.borrow_mut();
                if tbl.rows.len() > 1 {
                    let r = (*act.borrow()).0.min(tbl.rows.len() - 1);
                    tbl.rows.remove(r);
                    if r < tbl.row_heights.len() {
                        tbl.row_heights.remove(r);
                    }
                }
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("+Col", "Add Column", Box::new(move || {
            {
                let mut tbl = d.borrow_mut();
                for row in &mut tbl.rows {
                    row.push(TableCell { rowspan: 1, colspan: 1, ..Default::default() });
                }
                tbl.col_widths.push(110);
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("-Col", "Delete Active Column", Box::new(move || {
            {
                let mut tbl = d.borrow_mut();
                let cols = tbl.rows.first().map_or(1, |r| r.len());
                if cols > 1 {
                    let c = (*act.borrow()).1.min(cols - 1);
                    for row in &mut tbl.rows {
                        if c < row.len() {
                            row.remove(c);
                        }
                    }
                    if c < tbl.col_widths.len() {
                        tbl.col_widths.remove(c);
                    }
                }
            }
            rb();
            chg();
        }));
    }

    // Merge Right / Merge Down / Split
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("Merge→", "Merge with Right Cell", Box::new(move || {
            let (r, c) = *act.borrow();
            let mut tbl = d.borrow_mut();
            let cols = tbl.rows.get(r).map_or(0, |row| row.len());
            if let Some(cur) = tbl.rows.get(r).and_then(|row| row.get(c)).cloned() {
                let next_c = c + usize::from(cur.colspan.max(1));
                if next_c < cols && !tbl.rows[r][next_c].merged_hidden {
                    let extra = tbl.rows[r][next_c].colspan.max(1);
                    tbl.rows[r][next_c].merged_hidden = true;
                    tbl.rows[r][c].colspan = cur.colspan.max(1) + extra;
                }
            }
            drop(tbl);
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("Merge↓", "Merge with Cell Below", Box::new(move || {
            let (r, c) = *act.borrow();
            let mut tbl = d.borrow_mut();
            if let Some(cur) = tbl.rows.get(r).and_then(|row| row.get(c)).cloned() {
                let next_r = r + usize::from(cur.rowspan.max(1));
                if next_r < tbl.rows.len()
                    && c < tbl.rows[next_r].len()
                    && !tbl.rows[next_r][c].merged_hidden
                {
                    let extra = tbl.rows[next_r][c].rowspan.max(1);
                    tbl.rows[next_r][c].merged_hidden = true;
                    tbl.rows[r][c].rowspan = cur.rowspan.max(1) + extra;
                }
            }
            drop(tbl);
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("Split", "Split Merged Cell", Box::new(move || {
            let (r, c) = *act.borrow();
            {
                let mut tbl = d.borrow_mut();
                if let Some(cur) = tbl.rows.get(r).and_then(|row| row.get(c)).cloned() {
                    for rr in r..(r + usize::from(cur.rowspan.max(1))).min(tbl.rows.len()) {
                        for cc in c..(c + usize::from(cur.colspan.max(1))).min(tbl.rows[rr].len()) {
                            tbl.rows[rr][cc].merged_hidden = false;
                            tbl.rows[rr][cc].rowspan = 1;
                            tbl.rows[rr][cc].colspan = 1;
                        }
                    }
                }
            }
            rb();
            chg();
        }));
    }

    // Cell formatting: Bold, Italic, Align, Color
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("B", "Toggle Cell Bold", Box::new(move || {
            let (r, c) = *act.borrow();
            if let Some(cell) = d.borrow_mut().rows.get_mut(r).and_then(|row| row.get_mut(c)) {
                cell.bold = !cell.bold;
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("I", "Toggle Cell Italic", Box::new(move || {
            let (r, c) = *act.borrow();
            if let Some(cell) = d.borrow_mut().rows.get_mut(r).and_then(|row| row.get_mut(c)) {
                cell.italic = !cell.italic;
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("Align", "Cycle Cell Alignment (Left / Center / Right)", Box::new(move || {
            let (r, c) = *act.borrow();
            if let Some(cell) = d.borrow_mut().rows.get_mut(r).and_then(|row| row.get_mut(c)) {
                cell.align = match cell.align {
                    CellAlign::Left => CellAlign::Center,
                    CellAlign::Center => CellAlign::Right,
                    CellAlign::Right => CellAlign::Left,
                };
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("Color", "Cycle Cell Font Color", Box::new(move || {
            let (r, c) = *act.borrow();
            let palette = [None, Some("#DC2626"), Some("#2563EB"), Some("#16A34A"), Some("#9333EA")];
            if let Some(cell) = d.borrow_mut().rows.get_mut(r).and_then(|row| row.get_mut(c)) {
                let idx = palette.iter().position(|p| p.as_deref() == cell.fg.as_deref()).unwrap_or(0);
                cell.fg = palette[(idx + 1) % palette.len()].map(String::from);
            }
            rb();
            chg();
        }));
    }

    // Column & Row Resize
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("W+", "Widen Active Column", Box::new(move || {
            let (_, c) = *act.borrow();
            if let Some(w) = d.borrow_mut().col_widths.get_mut(c) {
                *w = (*w + 24).min(420);
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("W-", "Narrow Active Column", Box::new(move || {
            let (_, c) = *act.borrow();
            if let Some(w) = d.borrow_mut().col_widths.get_mut(c) {
                *w = (*w - 24).max(56);
            }
            rb();
            chg();
        }));
    }
    {
        let d = data.clone();
        let act = active_cell.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("H+", "Increase Active Row Height", Box::new(move || {
            let (r, _) = *act.borrow();
            if let Some(h) = d.borrow_mut().row_heights.get_mut(r) {
                *h = (*h + 8).min(160);
            }
            rb();
            chg();
        }));
    }

    // Copy / Paste TSV
    {
        let d = data.clone();
        let g = grid.clone();
        add_tb_btn("Copy", "Copy Table as Tab-Separated Values", Box::new(move || {
            let tbl = d.borrow();
            let tsv: String = tbl
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .filter(|c| !c.merged_hidden)
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\t")
                })
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&tsv);
            } else {
                let _ = &g;
            }
        }));
    }
    {
        let d = data.clone();
        let rb = rebuild_grid.clone();
        let chg = on_changed.clone();
        add_tb_btn("Paste", "Paste Tab-Separated Values into Table", Box::new(move || {
            if let Some(display) = gdk::Display::default() {
                let d2 = d.clone();
                let rb2 = rb.clone();
                let chg2 = chg.clone();
                display.clipboard().read_text_async(None::<&gtk4::gio::Cancellable>, move |res| {
                    if let Ok(Some(text)) = res {
                        const MAX_TSV_ROWS: usize = 200;
                        const MAX_TSV_COLS: usize = 50;
                        let parsed_rows: Vec<Vec<TableCell>> = text
                            .lines()
                            .take(MAX_TSV_ROWS)
                            .map(|line| {
                                line.split('\t')
                                    .take(MAX_TSV_COLS)
                                    .map(|val| TableCell {
                                        text: val.to_string(),
                                        rowspan: 1,
                                        colspan: 1,
                                        ..Default::default()
                                    })
                                    .collect()
                            })
                            .collect();
                        if !parsed_rows.is_empty() {
                            let max_cols = parsed_rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
                            let mut tbl = d2.borrow_mut();
                            tbl.rows = parsed_rows
                                .into_iter()
                                .map(|mut r| {
                                    while r.len() < max_cols {
                                        r.push(TableCell { rowspan: 1, colspan: 1, ..Default::default() });
                                    }
                                    r
                                })
                                .collect();
                            tbl.col_widths = vec![110; max_cols];
                            tbl.row_heights = vec![32; tbl.rows.len()];
                            drop(tbl);
                            rb2();
                            chg2();
                        }
                    }
                });
            }
        }));
    }

    rebuild_grid();
    grid_wrap.append(&edit_btn);
    grid_wrap.append(&grid);
    outer.append(&grid_wrap);
    let id_for_cleanup = id.clone();
    outer.connect_destroy(move |_| {
        TABLE_REGISTRY.with(|reg| {
            reg.borrow_mut().remove(&id_for_cleanup);
        });
    });
    (id, outer)
}
