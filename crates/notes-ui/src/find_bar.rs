use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

const TAG_FIND_MATCH: &str = "find-match";
const TAG_FIND_CURRENT: &str = "find-current";

#[derive(Clone)]
pub struct FindBar {
    pub revealer: gtk4::Revealer,
    entry: gtk4::SearchEntry,
    replace_entry: gtk4::Entry,
    replace_btn: gtk4::Button,
    replace_all_btn: gtk4::Button,
    count_lbl: gtk4::Label,
    case_btn: gtk4::ToggleButton,
    word_btn: gtk4::ToggleButton,
    text_view: gtk4::TextView,
    on_changed: Rc<dyn Fn()>,
    matches: Rc<RefCell<Vec<(i32, i32)>>>,
    current_idx: Rc<RefCell<Option<usize>>>,
}

impl FindBar {
    pub fn open(&self) {
        self.revealer.set_reveal_child(true);
        self.entry.grab_focus();
        self.refresh();
    }

    pub fn close(&self) {
        self.clear_tags();
        self.revealer.set_reveal_child(false);
        self.text_view.grab_focus();
    }

    pub fn refresh(&self) {
        let editable = self.text_view.is_editable();
        self.replace_btn.set_sensitive(editable);
        self.replace_all_btn.set_sensitive(editable);
        if !self.revealer.reveals_child() {
            return;
        }
        self.clear_tags();
        let query = self.entry.text().to_string();
        if query.is_empty() {
            self.matches.borrow_mut().clear();
            *self.current_idx.borrow_mut() = None;
            self.count_lbl.set_text("0 / 0");
            return;
        }

        let buf = self.text_view.buffer();
        // Keep child anchors in the same offset space as the editor.
        let full = buf
            .slice(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let found = find_char_ranges(
            &full,
            &query,
            self.case_btn.is_active(),
            self.word_btn.is_active(),
        );

        ensure_find_tags(&buf.tag_table());
        if let Some(tag) = buf.tag_table().lookup(TAG_FIND_MATCH) {
            // Advance linearly across sorted match ranges instead of re-seeking from offset 0.
            let mut iter = buf.start_iter();
            let mut end_iter = iter;
            for &(s, e) in &found {
                iter.set_offset(s);
                end_iter.set_offset(e);
                buf.apply_tag(&tag, &iter, &end_iter);
            }
        }

        let total = found.len();
        *self.matches.borrow_mut() = found;
        if total > 0 {
            *self.current_idx.borrow_mut() = Some(0);
            self.highlight_current(0);
        } else {
            *self.current_idx.borrow_mut() = None;
            self.count_lbl.set_text("0 / 0");
        }
    }

    fn step(&self, delta: isize) {
        let len = self.matches.borrow().len();
        if len == 0 {
            return;
        }
        let cur = self.current_idx.borrow().unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        *self.current_idx.borrow_mut() = Some(next);
        self.highlight_current(next);
    }

    fn highlight_current(&self, idx: usize) {
        let buf = self.text_view.buffer();
        ensure_find_tags(&buf.tag_table());
        buf.remove_tag_by_name(TAG_FIND_CURRENT, &buf.start_iter(), &buf.end_iter());
        let matches = self.matches.borrow();
        if let Some(&(s, e)) = matches.get(idx) {
            let mut si = buf.iter_at_offset(s);
            let ei = buf.iter_at_offset(e);
            buf.apply_tag_by_name(TAG_FIND_CURRENT, &si, &ei);
            self.text_view.scroll_to_iter(&mut si, 0.15, false, 0.0, 0.0);
            self.count_lbl.set_text(&format!("{} / {}", idx + 1, matches.len()));
        }
    }

    fn clear_tags(&self) {
        let buf = self.text_view.buffer();
        let s = buf.start_iter();
        let e = buf.end_iter();
        if buf.tag_table().lookup(TAG_FIND_MATCH).is_some() {
            buf.remove_tag_by_name(TAG_FIND_MATCH, &s, &e);
        }
        if buf.tag_table().lookup(TAG_FIND_CURRENT).is_some() {
            buf.remove_tag_by_name(TAG_FIND_CURRENT, &s, &e);
        }
    }

    fn replace_current(&self) {
        if !self.text_view.is_editable() {
            return;
        }
        let Some(idx) = *self.current_idx.borrow() else {
            return;
        };
        let Some(&(s, e)) = self.matches.borrow().get(idx) else {
            return;
        };
        let repl = self.replace_entry.text().to_string();
        let buf = self.text_view.buffer();
        buf.begin_user_action();
        let mut si = buf.iter_at_offset(s);
        let mut ei = buf.iter_at_offset(e);
        buf.delete(&mut si, &mut ei);
        buf.insert(&mut si, &repl);
        buf.end_user_action();
        (self.on_changed)();
        self.refresh();
    }

    fn replace_all(&self) {
        if !self.text_view.is_editable() {
            return;
        }
        let ranges = self.matches.borrow().clone();
        if ranges.is_empty() {
            return;
        }
        let repl = self.replace_entry.text().to_string();
        let buf = self.text_view.buffer();
        buf.begin_user_action();
        for &(s, e) in ranges.iter().rev() {
            let mut si = buf.iter_at_offset(s);
            let mut ei = buf.iter_at_offset(e);
            buf.delete(&mut si, &mut ei);
            buf.insert(&mut si, &repl);
        }
        buf.end_user_action();
        (self.on_changed)();
        self.refresh();
    }
}

pub fn build_find_bar(text_view: &gtk4::TextView, on_changed: Rc<dyn Fn()>) -> FindBar {
    let entry = gtk4::SearchEntry::builder()
        .placeholder_text("Find in note… (Ctrl+F)")
        .hexpand(true)
        .build();
    let count_lbl = gtk4::Label::builder()
        .label("0 / 0")
        .css_classes(["dim-label", "caption"])
        .margin_start(4)
        .margin_end(4)
        .build();
    let prev_btn = gtk4::Button::builder()
        .icon_name("go-up-symbolic")
        .tooltip_text("Previous Match")
        .css_classes(["flat"])
        .build();
    let next_btn = gtk4::Button::builder()
        .icon_name("go-down-symbolic")
        .tooltip_text("Next Match")
        .css_classes(["flat"])
        .build();
    let case_btn = gtk4::ToggleButton::builder()
        .label("Aa")
        .tooltip_text("Match Case")
        .css_classes(["flat"])
        .build();
    let word_btn = gtk4::ToggleButton::builder()
        .label("W")
        .tooltip_text("Whole Word")
        .css_classes(["flat"])
        .build();
    let close_btn = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text("Close Find Bar (Esc)")
        .css_classes(["flat"])
        .build();

    let hbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .build();
    hbox.append(&entry);
    hbox.append(&count_lbl);
    hbox.append(&prev_btn);
    hbox.append(&next_btn);
    hbox.append(&case_btn);
    hbox.append(&word_btn);
    hbox.append(&close_btn);

    let replace_entry = gtk4::Entry::builder()
        .placeholder_text("Replace with…")
        .hexpand(true)
        .build();
    let replace_btn = gtk4::Button::builder()
        .label("Replace")
        .tooltip_text("Replace current match")
        .css_classes(["flat"])
        .build();
    let replace_all_btn = gtk4::Button::builder()
        .label("Replace All")
        .tooltip_text("Replace all matches in this note")
        .css_classes(["flat"])
        .build();
    let rbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .build();
    rbox.append(&replace_entry);
    rbox.append(&replace_btn);
    rbox.append(&replace_all_btn);

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .margin_start(12)
        .margin_end(12)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    vbox.append(&hbox);
    vbox.append(&rbox);

    let revealer = gtk4::Revealer::builder()
        .reveal_child(false)
        .child(&vbox)
        .build();

    let fb = FindBar {
        revealer,
        entry: entry.clone(),
        replace_entry: replace_entry.clone(),
        replace_btn: replace_btn.clone(),
        replace_all_btn: replace_all_btn.clone(),
        count_lbl,
        case_btn: case_btn.clone(),
        word_btn: word_btn.clone(),
        text_view: text_view.clone(),
        on_changed,
        matches: Rc::new(RefCell::new(Vec::new())),
        current_idx: Rc::new(RefCell::new(None)),
    };

    {
        let fb_c = fb.clone();
        replace_btn.connect_clicked(move |_| fb_c.replace_current());
    }
    {
        let fb_c = fb.clone();
        replace_all_btn.connect_clicked(move |_| fb_c.replace_all());
    }
    {
        let fb_c = fb.clone();
        replace_entry.connect_activate(move |_| fb_c.replace_current());
    }

    {
        let fb_c = fb.clone();
        entry.connect_search_changed(move |_| fb_c.refresh());
    }
    {
        let fb_c = fb.clone();
        entry.connect_activate(move |_| fb_c.step(1));
    }
    {
        let fb_c = fb.clone();
        prev_btn.connect_clicked(move |_| fb_c.step(-1));
    }
    {
        let fb_c = fb.clone();
        next_btn.connect_clicked(move |_| fb_c.step(1));
    }
    {
        let fb_c = fb.clone();
        case_btn.connect_toggled(move |_| fb_c.refresh());
    }
    {
        let fb_c = fb.clone();
        word_btn.connect_toggled(move |_| fb_c.refresh());
    }
    {
        let fb_c = fb.clone();
        close_btn.connect_clicked(move |_| fb_c.close());
    }
    {
        let fb_c = fb.clone();
        let esc = gtk4::EventControllerKey::new();
        esc.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                fb_c.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(esc);
    }

    fb
}

fn ensure_find_tags(table: &gtk4::TextTagTable) {
    if table.lookup(TAG_FIND_MATCH).is_none() {
        let t = gtk4::TextTag::builder()
            .name(TAG_FIND_MATCH)
            .background("#FDE047")
            .foreground("#0F172A")
            .build();
        table.add(&t);
    }
    if table.lookup(TAG_FIND_CURRENT).is_none() {
        let t = gtk4::TextTag::builder()
            .name(TAG_FIND_CURRENT)
            .background("#FB923C")
            .foreground("#0F172A")
            .build();
        table.add(&t);
    }
}

fn find_char_ranges(
    haystack: &str,
    needle: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<(i32, i32)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let hay_cmp = if case_sensitive {
        haystack.to_string()
    } else {
        haystack.to_lowercase()
    };
    let ned_cmp = if case_sensitive {
        needle.to_string()
    } else {
        needle.to_lowercase()
    };

    let mut out = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = hay_cmp[search_from..].find(&ned_cmp) {
        let byte_start = search_from + rel;
        let byte_end = byte_start + ned_cmp.len();

        let word_ok = if whole_word {
            let prev_ok = hay_cmp[..byte_start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            let next_ok = hay_cmp[byte_end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            prev_ok && next_ok
        } else {
            true
        };

        if word_ok {
            let char_start = hay_cmp[..byte_start].chars().count() as i32;
            let char_end = char_start + hay_cmp[byte_start..byte_end].chars().count() as i32;
            out.push((char_start, char_end));
        }

        search_from = byte_start
            + hay_cmp[byte_start..]
                .chars()
                .next()
                .map_or(1, |c| c.len_utf8());
    }
    out
}
