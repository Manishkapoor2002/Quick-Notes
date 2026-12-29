//! In-note moves share a single transaction in the Hub and detached editors.
use crate::rich_codec::{
    DocUndoStack, block_lines, cursor_char_offset, extract_rich_doc, load_rich_doc,
};
use gtk4::{gdk, glib, prelude::*};
use notes_core::{BlockMove, BlockType, MoveResult, NoteStyle, RichDoc, ShortcutConfig};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Lines = Vec<(i32, i32)>;
type Context = Rc<dyn Fn() -> Option<(i64, String, NoteStyle)>>;

fn index(lines: &[(i32, i32)], line: i32) -> usize {
    lines.partition_point(|&(_, last)| last < line)
}

fn end_offset(buf: &gtk4::TextBuffer, last: i32) -> i32 {
    let mut end = buf.iter_at_line(last).unwrap();
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    end.offset()
}

// Distance from the end stays constant even when a list number gains a digit.
pub(crate) struct Selection([(usize, i32); 2]);
impl Selection {
    pub fn capture(buf: &gtk4::TextBuffer, m: BlockMove) -> Option<Self> {
        let lines = block_lines(buf);
        if m.from.max(m.to) >= lines.len() {
            return None;
        }
        Some(Self([buf.get_insert(), buf.selection_bound()].map(
            |mark| {
                let at = buf.iter_at_mark(&mark);
                let i = index(&lines, at.line());
                (m.map_index(i), end_offset(buf, lines[i].1) - at.offset())
            },
        )))
    }
    pub fn restore(&self, buf: &gtk4::TextBuffer, doc: &RichDoc) {
        let lines = block_lines(buf);
        if lines.len() != doc.blocks.len() {
            return;
        }
        let [cursor, bound] = self.0.map(|(i, d)| {
            let Some(&(first, last)) = lines.get(i) else {
                return buf.end_iter();
            };
            buf.iter_at_offset(
                (end_offset(buf, last) - d).max(buf.iter_at_line(first).unwrap().offset()),
            )
        });
        buf.select_range(&cursor, &bound);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Ticket {
    id: i64,
    generation: u64,
    source: usize,
}

#[derive(Clone, Copy)]
struct Drag {
    ticket: Ticket,
    start: (f64, f64),
    pointer: (f64, f64),
    active: bool,
}

pub(crate) struct Editor {
    root: glib::WeakRef<gtk4::Overlay>,
    view: glib::WeakRef<gtk4::TextView>,
    grip: gtk4::MenuButton,
    ink: gtk4::DrawingArea,
    up: gtk4::Button,
    down: gtk4::Button,
    undo: Rc<RefCell<DocUndoStack>>,
    context: Context,
    changed: Rc<dyn Fn()>,
    lines: RefCell<Option<Rc<Lines>>>,
    current: Cell<Option<Ticket>>,
    drag: Cell<Option<Drag>>,
}

impl Editor {
    fn lines(&self, view: &gtk4::TextView) -> Rc<Lines> {
        self.lines
            .borrow_mut()
            .get_or_insert_with(|| Rc::new(block_lines(&view.buffer())))
            .clone()
    }
    fn ticket(&self, source: usize) -> Option<Ticket> {
        let view = self.view.upgrade()?;
        if !view.is_mapped()
            || !view.is_editable()
            || !view.is_sensitive()
            || view.has_css_class("md-raw-editor")
        {
            return None;
        }
        let undo = self.undo.try_borrow().ok()?;
        if undo.restoring || undo.rendering {
            return None;
        }
        Some(Ticket {
            id: (self.context)()?.0,
            generation: undo.generation,
            source,
        })
    }

    fn commit(&self, t: Ticket, gap: usize) -> bool {
        if self.ticket(t.source) != Some(t) || gap == t.source || gap == t.source + 1 {
            return false;
        }
        let Some((_, title, style)) = (self.context)() else {
            return false;
        };
        let view = self.view.upgrade().unwrap();
        let buf = view.buffer();
        let original = extract_rich_doc(&buf);
        let mut doc = original.clone();
        let MoveResult::Moved(m) = doc.move_block(t.source, gap) else {
            return false;
        };
        if doc == original {
            return false;
        }
        let Some(selection) = Selection::capture(&buf, m) else {
            return false;
        };
        let cursor = cursor_char_offset(&buf);
        let bound = buf.iter_at_mark(&buf.selection_bound()).offset();
        let fail = || {
            crate::dialogs::show_operation_error(
                &view,
                "Could not move block",
                "The editor could not preserve all formatting and embedded content.",
            )
        };
        // A child anchor joined into the middle of a paragraph would disappear
        // on extraction. Refuse that edit before destroying any live widgets.
        let anchors = doc
            .blocks
            .iter()
            .filter(|b| {
                matches!(
                    b.block_type,
                    BlockType::Image | BlockType::Table | BlockType::Checklist
                )
            })
            .count();
        let (a, b) = buf.bounds();
        if !self.undo.borrow().matches_source(&original)
            || doc.validate().is_err()
            || doc
                .blocks
                .iter()
                .any(|b| b.block_type == BlockType::Table && b.table.is_none())
            || buf.slice(&a, &b, true).matches('\u{fffc}').count() != anchors
        {
            fail();
            return false;
        }
        self.undo.borrow_mut().rendering = true;
        load_rich_doc(&view, &doc, self.changed.clone());
        if extract_rich_doc(&buf) != doc {
            load_rich_doc(&view, &original, self.changed.clone());
            buf.select_range(
                &buf.iter_at_offset(cursor.min(buf.char_count())),
                &buf.iter_at_offset(bound.min(buf.char_count())),
            );
            self.undo.borrow_mut().rendering = false;
            fail();
            return false;
        }
        selection.restore(&buf, &doc);
        {
            let mut undo = self.undo.borrow_mut();
            undo.rendering = false;
            undo.push_full(title, original, style, cursor);
            undo.remember_selection(cursor, bound);
            undo.movement = Some(m);
        }
        (self.changed)();
        self.undo.borrow_mut().remember_selection(
            cursor_char_offset(&buf),
            buf.iter_at_mark(&buf.selection_bound()).offset(),
        );
        view.grab_focus();
        let line = self.lines(&view)[m.to].0;
        view.scroll_to_iter(&mut buf.iter_at_line(line).unwrap(), 0.05, false, 0., 0.);
        view.announce(
            &format!(
                "Moved block to position {} of {}",
                m.to + 1,
                doc.blocks.len()
            ),
            gtk4::AccessibleAnnouncementPriority::Medium,
        );
        self.follow_cursor();
        true
    }

    fn step(&self, t: Ticket, down: bool) -> bool {
        if down {
            self.commit(t, t.source + 2)
        } else {
            t.source > 0 && self.commit(t, t.source - 1)
        }
    }

    // All y coordinates outside this pair of conversions are viewport pixels.
    fn bounds(&self, v: &gtk4::TextView, i: usize) -> (i32, i32) {
        let (first, last) = self.lines(v)[i];
        let buf = v.buffer();
        let (top, _) = v.line_yrange(&buf.iter_at_line(first).unwrap());
        let (bottom, h) = v.line_yrange(&buf.iter_at_line(last).unwrap());
        let y = v
            .buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, top)
            .1;
        (y, y + bottom + h - top)
    }
    fn pick(&self, v: &gtk4::TextView, y: i32) -> usize {
        let by = v
            .window_to_buffer_coords(gtk4::TextWindowType::Widget, 0, y)
            .1;
        index(&self.lines(v), v.line_at_y(by).0.line())
    }
    fn target(&self, d: Drag) -> Option<(usize, i32)> {
        let v = self.view.upgrade()?;
        let root = self.root.upgrade()?;
        let (x, y) = d.pointer;
        if !d.active || x < 0. || x >= root.width() as f64 || y < 0. || y >= v.height() as f64 {
            return None;
        }
        let i = self.pick(&v, y as i32);
        let (a, b) = self.bounds(&v, i);
        Some(if y < (a + b) as f64 / 2. {
            (i, a)
        } else {
            (i + 1, b)
        })
    }
    fn show(&self, i: usize) {
        if self.drag.get().is_some() || self.grip.is_active() {
            return;
        }
        let Some(v) = self.view.upgrade() else { return };
        let t = self.ticket(i);
        self.current.set(t);
        let n = self.lines(&v).len();
        if t.is_none() || n < 2 || i >= n {
            self.grip.set_visible(false);
            return;
        }
        let (a, b) = self.bounds(&v, i);
        self.grip.set_visible(b > 0 && a < v.height());
        self.grip
            .set_margin_top((a.max(0) - 4).clamp(0, (v.height() - 34).max(0)));
        self.up.set_sensitive(i > 0);
        self.down.set_sensitive(i + 1 < n);
    }
    fn follow_cursor(&self) {
        if let Some(v) = self.view.upgrade().filter(|v| v.is_mapped()) {
            let buf = v.buffer();
            self.show(index(
                &self.lines(&v),
                buf.iter_at_mark(&buf.get_insert()).line(),
            ));
        }
    }
    fn cancel(&self) {
        if self.drag.take().is_some() {
            self.ink.queue_draw();
        }
    }
    fn frame(&self) -> glib::ControlFlow {
        let Some(d) = self.drag.get() else {
            return glib::ControlFlow::Break;
        };
        if self.ticket(d.ticket.source) != Some(d.ticket) {
            self.cancel();
            return glib::ControlFlow::Break;
        }
        if self.target(d).is_some() {
            let v = self.view.upgrade().unwrap();
            if let Some(adj) = v.vadjustment() {
                let y = d.pointer.1;
                let speed = (y - 28.).min(0.) + (y - v.height() as f64 + 28.).max(0.);
                if speed != 0. {
                    adj.set_value(adj.value() + speed * 0.45);
                }
            }
        }
        self.ink.queue_draw();
        glib::ControlFlow::Continue
    }
}

pub fn wrap(scroll: &gtk4::ScrolledWindow) -> gtk4::Overlay {
    scroll.set_margin_start(36);
    gtk4::Overlay::builder()
        .child(scroll)
        .vexpand(true)
        .hexpand(true)
        .build()
}

pub fn install(
    root: &gtk4::Overlay,
    view: &gtk4::TextView,
    undo: Rc<RefCell<DocUndoStack>>,
    changed: Rc<dyn Fn()>,
    context: Context,
    shortcuts: Rc<RefCell<ShortcutConfig>>,
) -> Rc<Editor> {
    root.connect_direction_changed(|root, _| root.queue_resize());
    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let action = |name| {
        let button = gtk4::Button::builder()
            .label(name)
            .css_classes(["flat"])
            .build();
        menu.append(&button);
        button
    };
    let up = action("Move up");
    let down = action("Move down");
    let pop = gtk4::Popover::builder().child(&menu).build();
    let grip = gtk4::MenuButton::builder()
        .child(&gtk4::Label::new(Some("⠿")))
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Start)
        .css_classes(["flat", "circular"])
        .tooltip_text("Drag to reorder or click to move a block")
        .popover(&pop)
        .visible(false)
        .build();
    grip.update_property(&[gtk4::accessible::Property::Label("Move block")]);
    let ink = gtk4::DrawingArea::builder().can_target(false).build();
    root.add_overlay(&ink);
    root.add_overlay(&grip);
    let e = Rc::new(Editor {
        root: root.downgrade(),
        view: view.downgrade(),
        grip,
        ink,
        up,
        down,
        context,
        changed,
        undo,
        lines: RefCell::default(),
        current: Cell::default(),
        drag: Cell::default(),
    });
    for (button, down) in [(&e.up, false), (&e.down, true)] {
        button.connect_clicked(glib::clone!(
            #[weak]
            e,
            move |_| {
                let ticket = e.current.get();
                e.grip.popdown();
                if let Some(t) = ticket {
                    e.step(t, down);
                }
            }
        ));
    }
    e.ink.set_draw_func(glib::clone!(
        #[weak]
        e,
        move |area, c, w, h| {
            let Some(d) = e.drag.get().filter(|d| d.active) else {
                return;
            };
            let Some(v) = e.view.upgrade() else { return };
            let color = area.color();
            let (r, g, b) = (
                color.red() as f64,
                color.green() as f64,
                color.blue() as f64,
            );
            let (top, bottom) = e.bounds(&v, d.ticket.source);
            c.set_source_rgba(r, g, b, 0.14);
            c.rectangle(0., top as f64, w as f64, (bottom - top) as f64);
            let _ = c.fill();
            if let Some((_, y)) = e.target(d) {
                let y = y.clamp(2, (h - 2).max(2)) as f64;
                c.set_source_rgb(r, g, b);
                c.set_line_width(2.);
                c.move_to(5., y);
                c.line_to(w as f64 - 5., y);
                let _ = c.stroke();
                for x in [5., w as f64 - 5.] {
                    c.new_sub_path();
                    c.arc(x, y, 3., 0., std::f64::consts::TAU);
                    let _ = c.fill();
                }
            }
        }
    ));
    let motion = gtk4::EventControllerMotion::new();
    motion.connect_motion(glib::clone!(
        #[weak]
        e,
        #[weak]
        view,
        move |_, x, y| {
            if (view.direction() == gtk4::TextDirection::Rtl && x < view.width() as f64)
                || (view.direction() != gtk4::TextDirection::Rtl && x >= 36.)
            {
                e.show(e.pick(&view, y as i32));
            }
        }
    ));
    root.add_controller(motion);
    let queued = Rc::new(Cell::new(false));
    let refresh = glib::clone!(
        #[weak]
        e,
        move || {
            if !queued.replace(true) {
                glib::idle_add_local_once(glib::clone!(
                    #[weak]
                    e,
                    #[strong]
                    queued,
                    move || {
                        queued.set(false);
                        e.follow_cursor();
                    }
                ));
            }
        }
    );
    view.buffer().connect_changed(glib::clone!(
        #[weak]
        e,
        #[strong]
        refresh,
        move |_| {
            e.cancel();
            e.current.set(None);
            e.lines.take();
            if e.grip.is_active() {
                e.grip.popdown();
            }
            refresh();
        }
    ));
    view.buffer().connect_cursor_position_notify(glib::clone!(
        #[strong]
        refresh,
        move |_| refresh()
    ));
    view.connect_map(glib::clone!(
        #[strong]
        refresh,
        move |_| refresh()
    ));
    view.connect_editable_notify(glib::clone!(
        #[weak]
        e,
        #[strong]
        refresh,
        move |_| {
            e.cancel();
            refresh();
        }
    ));
    view.connect_unmap(glib::clone!(
        #[weak]
        e,
        move |_| {
            e.cancel();
            e.current.set(None);
            e.grip.popdown();
        }
    ));
    if let Some(adj) = view.vadjustment() {
        adj.connect_value_changed(move |_| refresh());
    }

    let drag = gtk4::GestureDrag::new();
    drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
    drag.connect_drag_begin(glib::clone!(
        #[weak]
        e,
        #[weak]
        root,
        #[weak]
        view,
        move |g, x, y| {
            if e.grip.is_active() {
                return;
            }
            let Some(ticket) = e.current.get().and_then(|t| e.ticket(t.source)) else {
                return;
            };
            let Some(rect) = e.grip.compute_bounds(&root) else {
                return;
            };
            g.set_state(gtk4::EventSequenceState::Claimed);
            let start = (x + rect.x() as f64, y + rect.y() as f64);
            e.drag.set(Some(Drag {
                ticket,
                start,
                pointer: start,
                active: false,
            }));
            view.grab_focus();
        }
    ));
    drag.connect_drag_update(glib::clone!(
        #[weak]
        e,
        #[weak]
        root,
        move |_, dx, dy| {
            let Some(mut d) = e.drag.get() else { return };
            let (x, y) = d.start;
            d.pointer = (x + dx, y + dy);
            if !d.active
                && root.drag_check_threshold(x as i32, y as i32, (x + dx) as i32, (y + dy) as i32)
            {
                d.active = true;
                root.add_tick_callback(glib::clone!(
                    #[weak]
                    e,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move |_, _| e.frame()
                ));
            }
            e.drag.set(Some(d));
        }
    ));
    drag.connect_cancel(glib::clone!(
        #[weak]
        e,
        move |_, _| e.cancel()
    ));
    drag.connect_drag_end(glib::clone!(
        #[weak]
        e,
        move |_, dx, dy| {
            let Some(mut d) = e.drag.take() else { return };
            e.ink.queue_draw();
            d.pointer = (d.start.0 + dx, d.start.1 + dy);
            if !d.active && e.ticket(d.ticket.source) == Some(d.ticket) {
                if let Some(v) = e.view.upgrade() {
                    let buf = v.buffer();
                    if !buf.has_selection() {
                        buf.place_cursor(
                            &buf.iter_at_line(e.lines(&v)[d.ticket.source].0).unwrap(),
                        );
                    }
                }
                e.current.set(Some(d.ticket));
                e.grip.popup();
            } else if let Some((gap, _)) = e.target(d) {
                e.commit(d.ticket, gap);
            }
        }
    ));
    e.grip.add_controller(drag);

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let editor = e.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        use glib::Propagation::{Proceed, Stop};
        if key == gdk::Key::Escape && editor.drag.get().is_some() {
            editor.cancel();
            return Stop;
        }
        if !matches!(key, gdk::Key::Up | gdk::Key::Down)
            || mods & gtk4::accelerator_get_default_mod_mask() != gdk::ModifierType::ALT_MASK
        {
            return Proceed;
        }
        let Some(v) = editor.view.upgrade().filter(|v| v.has_focus()) else {
            return Proceed;
        };
        let s = shortcuts.borrow();
        if [
            &s.new_note,
            &s.search,
            &s.find_in_note,
            &s.bold,
            &s.italic,
            &s.underline,
            &s.strikethrough,
            &s.checklist,
            &s.bullet_list,
            &s.numbered_list,
            &s.cut,
            &s.redo,
            &s.hyperlink,
        ]
        .iter()
        .any(|a| crate::formatting_bar::matches_shortcut(key, mods, a))
        {
            return Proceed;
        }
        let buf = v.buffer();
        let i = index(
            &editor.lines(&v),
            buf.iter_at_mark(&buf.get_insert()).line(),
        );
        if let Some(t) = editor.ticket(i) {
            editor.cancel();
            editor.step(t, key == gdk::Key::Down);
            return Stop;
        }
        Proceed
    });
    root.add_controller(keys);
    e
}

#[cfg(test)]
pub(crate) fn key(view: &gtk4::TextView, key: gdk::Key, mods: gdk::ModifierType) -> bool {
    let root = view.ancestor(gtk4::Overlay::static_type()).unwrap();
    let controller = root
        .observe_controllers()
        .iter::<glib::Object>()
        .flatten()
        .find_map(|c| c.downcast::<gtk4::EventControllerKey>().ok())
        .unwrap();
    controller.emit_by_name("key-pressed", &[&key, &0u32, &mods])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatting_bar::{perform_redo, perform_undo};
    use crate::rich_codec::{create_tag_table, tests::mixed_doc};
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "requires a private GTK display"]
    fn reorder() {
        libadwaita::init().unwrap();
        let buf = gtk4::TextBuffer::new(Some(&create_tag_table()));
        let v = gtk4::TextView::with_buffer(&buf);
        v.set_wrap_mode(gtk4::WrapMode::WordChar);
        let scroll = gtk4::ScrolledWindow::builder().child(&v).build();
        let root = wrap(&scroll);
        let win = gtk4::Window::builder()
            .child(&root)
            .default_width(330)
            .default_height(420)
            .build();
        let undo = Rc::new(RefCell::new(DocUndoStack::default()));
        let edits = Rc::new(Cell::new(0));
        let changed: Rc<dyn Fn()> = Rc::new(glib::clone!(
            #[strong]
            undo,
            #[strong]
            edits,
            #[strong]
            buf,
            move || {
                if !undo.borrow().rendering {
                    edits.set(edits.get() + 1);
                    undo.borrow_mut().push_full(
                        "title".into(),
                        extract_rich_doc(&buf),
                        NoteStyle::default(),
                        cursor_char_offset(&buf),
                    );
                    undo.borrow_mut().movement.take();
                }
            }
        ));
        let load = |doc: &RichDoc| {
            undo.borrow_mut().rendering = true;
            load_rich_doc(&v, doc, changed.clone());
            undo.borrow_mut()
                .reset_full("title".into(), doc.clone(), NoteStyle::default());
            undo.borrow_mut().rendering = false;
        };
        let cfg = Rc::new(RefCell::new(ShortcutConfig::default()));
        let id = Rc::new(Cell::new(1));
        let e = install(
            &root,
            &v,
            undo.clone(),
            changed.clone(),
            Rc::new(glib::clone!(
                #[strong]
                id,
                move || Some((id.get(), "title".into(), NoteStyle::default()))
            )),
            cfg.clone(),
        );
        buf.connect_changed(glib::clone!(
            #[strong]
            changed,
            move |_| changed()
        ));
        let wait = || {
            glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(90)))
        };
        let original = mixed_doc();
        load(&original);
        win.present();
        v.grab_focus();
        wait();
        for i in 0..original.blocks.len() {
            let (a, b) = e.bounds(&v, i);
            assert!(b > a);
            assert_eq!(e.pick(&v, a + 1), i);
            assert_eq!(e.pick(&v, b - 1), i);
        }
        let ticket = e.ticket(1).unwrap();
        assert!(!e.commit(ticket, 2));
        assert!(!e.commit(ticket, usize::MAX));
        id.set(2);
        assert!(!e.commit(ticket, 0));
        id.set(1);
        v.set_editable(false);
        assert!(!e.commit(ticket, 0));
        v.set_editable(true);
        let offset = buf.iter_at_line(1).unwrap().offset();
        buf.select_range(
            &buf.iter_at_offset(offset + 13),
            &buf.iter_at_offset(offset + 4),
        );
        let alt = gdk::ModifierType::ALT_MASK;
        cfg.borrow_mut().bold = "<Alt>Up".into();
        assert!(!key(&v, gdk::Key::Up, alt));
        cfg.borrow_mut().bold = "<Ctrl>b".into();
        assert_eq!(edits.get(), 0);
        let now = Instant::now();
        assert!(key(&v, gdk::Key::Up, alt));
        eprintln!("mixed drop {:?}", now.elapsed());
        let mut expected = original.clone();
        expected.move_block(1, 0);
        assert_eq!(extract_rich_doc(&buf), expected);
        assert_eq!(edits.get(), 1);
        assert_eq!(cursor_char_offset(&buf), 13);
        assert_eq!(buf.iter_at_mark(&buf.selection_bound()).offset(), 4);
        perform_undo(&v, &undo, &changed, None);
        assert_eq!(extract_rich_doc(&buf), original);
        assert_eq!(cursor_char_offset(&buf), offset + 13);
        assert!(!undo.borrow().can_undo());
        perform_redo(&v, &undo, &changed, None);
        assert_eq!(extract_rich_doc(&buf), expected);
        assert_eq!(cursor_char_offset(&buf), 13);
        assert_eq!(edits.get(), 3);
        assert!(!e.commit(ticket, 0));

        let mut ordered = RichDoc::from_plain_text("a\nb\nc\nd\ne\nf\ng\nh\ni\n界🙂");
        for block in &mut ordered.blocks {
            block.block_type = BlockType::Ordered
        }
        load(&ordered);
        buf.place_cursor(&buf.end_iter());
        wait();
        e.follow_cursor();
        assert!(!e.down.is_sensitive());
        e.up.emit_clicked();
        assert_eq!(buf.iter_at_mark(&buf.get_insert()).line_offset(), 5);
        assert_eq!(edits.get(), 4);

        let doc = RichDoc::from_plain_text("first\nsecond\nlast");
        load(&doc);
        buf.place_cursor(&buf.start_iter());
        wait();
        let gesture = e
            .grip
            .observe_controllers()
            .iter::<glib::Object>()
            .flatten()
            .find_map(|c| c.downcast::<gtk4::GestureDrag>().ok())
            .unwrap();
        let drag = |signal: &str, x: f64, y: f64| gesture.emit_by_name::<()>(signal, &[&x, &y]);
        let begin = || {
            drag("drag-begin", 4., 4.);
            drag("drag-update", 60., 100.);
            assert!(e.drag.get().unwrap().active);
        };
        begin();
        assert!(key(&v, gdk::Key::Escape, gdk::ModifierType::empty()));
        drag("drag-end", 60., 100.);
        begin();
        drag("drag-end", -100., 100.);
        assert_eq!(edits.get(), 4);
        begin();
        drag("drag-end", 60., 100.);
        assert_eq!(edits.get(), 5);
        assert_eq!(
            extract_rich_doc(&buf).to_plain_text(),
            "second\nlast\nfirst"
        );
        wait();
        begin();
        load(&doc);
        drag("drag-end", 60., 0.);
        assert_eq!(edits.get(), 5);
        assert_eq!(extract_rich_doc(&buf), doc);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("order.pdf");
        let mut pdf_doc = doc.clone();
        pdf_doc.move_block(2, 0);
        crate::pdf_export::export_note_to_pdf("", &pdf_doc, &path).unwrap();
        if let Ok(output) = std::process::Command::new("pdftotext")
            .arg(path)
            .arg("-")
            .output()
        {
            assert!(output.status.success());
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.find("last").unwrap() < text.find("first").unwrap());
        }
        for n in [100, 1000] {
            let large = RichDoc::from_plain_text(
                &(0..n)
                    .map(|i| format!("line {i}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            load(&large);
            buf.place_cursor(&buf.start_iter());
            wait();
            let t = e.ticket(0).unwrap();
            let d = Drag {
                ticket: t,
                start: (1., 1.),
                pointer: (40., v.height() as f64 - 1.),
                active: true,
            };
            e.drag.set(Some(d));
            let old = scroll.vadjustment().value();
            let now = Instant::now();
            for _ in 0..100 {
                let _ = e.frame();
            }
            eprintln!(
                "{n} blocks, average scroll/target computation {:?}",
                now.elapsed() / 100
            );
            assert!(scroll.vadjustment().value() > old);
            e.cancel();
            let now = Instant::now();
            assert!(e.commit(t, n));
            eprintln!("{n} drop {:?}", now.elapsed());
            assert_eq!(extract_rich_doc(&buf).blocks.last().unwrap().text, "line 0");
        }
        // Move each embedded type across adjacent code blocks and compare
        // complete snapshots, including image width and cell metadata.
        load(&original);
        let mut reordered = original.clone();
        for _ in 0..3 {
            let last = reordered.blocks.len() - 1;
            assert!(e.commit(e.ticket(last).unwrap(), 0));
            reordered.move_block(last, 0);
            assert_eq!(extract_rich_doc(&buf), reordered);
        }
        gtk4::Widget::set_default_direction(gtk4::TextDirection::Rtl);
        libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
        load(&doc);
        buf.place_cursor(&buf.start_iter());
        wait();
        for _ in 0..10 {
            if e.grip
                .compute_bounds(&root)
                .is_some_and(|r| r.width() > 0. && r.x() > 0.)
            {
                break;
            }
            wait();
        }
        let rect = e.grip.compute_bounds(&root).unwrap();
        assert!(rect.x() > root.width() as f32 / 2.);
        drag("drag-begin", 4., 4.);
        drag("drag-update", -60., 100.);
        wait();
        drag("drag-end", -60., 100.);
        assert_eq!(
            extract_rich_doc(&buf).to_plain_text(),
            "second\nlast\nfirst"
        );
        win.destroy();
    }
}
