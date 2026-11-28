//! GTK 3 UI for Linux. Every window and all SQLite access live on the GTK
//! main thread; the tray icon and the single-instance listener run on their
//! own threads and hand commands to the main loop through `MainContext::invoke`.
use crate::storage::{Note, Store, TodoItem};
use gtk::{gdk, gdk_pixbuf, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

const APP: &str = "SimpleNotes";
const SCALE_MIN: u32 = 75;
const SCALE_MAX: u32 = 200;
const TRANSPARENCY_MAX: u32 = 25;
const STATUS: [&str; 3] = ["Pending", "In progress", "Done"];
const STATUS_COLOR: [(f64, f64, f64); 3] = [
    (
        0xef as f64 / 255.0,
        0x58 as f64 / 255.0,
        0x58 as f64 / 255.0,
    ),
    (
        0xe9 as f64 / 255.0,
        0xcb as f64 / 255.0,
        0x48 as f64 / 255.0,
    ),
    (
        0x65 as f64 / 255.0,
        0xca as f64 / 255.0,
        0x82 as f64 / 255.0,
    ),
];
const UNDO_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cmd {
    New,
    Library,
    Settings,
    ToggleHidden,
    Backup,
    Export,
    Folder,
    Exit,
}

thread_local! { static APP_STATE: RefCell<Option<Rc<App>>> = const { RefCell::new(None) }; }

fn current_app() -> Option<Rc<App>> {
    APP_STATE.with(|a| a.borrow().clone())
}

/// Runs `cmd` on the GTK main thread. Safe to call from any thread.
fn send(cmd: Cmd) {
    glib::MainContext::default().invoke(move || {
        if let Some(app) = current_app() {
            app.command(cmd);
        }
    });
}

fn css(scale: u32) -> String {
    let s = |n: f64| (n * scale as f64 / 100.0).max(1.0).round();
    let pt = |n: f64| n * 0.75 * scale as f64 / 100.0;
    format!(
        r#"
window.note {{ background-color: transparent; }}
.note-frame {{ background-color: #303030; color: #eeeeee; border-radius: {radius}px;
  border-top: {stripe}px solid #e9cb48; }}
.note-frame.square {{ border-radius: 0; }}
.note-frame.failed {{ border-top-color: #ff5858; }}
.note-frame textview, .note-frame textview text, .note-frame scrolledwindow,
.note-frame stack, .note-frame viewport {{ background-color: #303030; color: #eeeeee;
  font-size: {text}pt; caret-color: #eeeeee; }}
.note-frame textview text selection, .note-frame entry selection {{ background-color: #5a5130; color: #ffffff; }}
.chrome, .chrome:hover, .chrome:active {{ background: none; border: none; box-shadow: none;
  color: #bdbdbd; padding: 0; margin: 0; min-width: {button}px; min-height: {header}px;
  font-size: {text}pt; opacity: 0; transition: opacity 200ms ease-out; }}
.chrome:hover {{ color: #ffffff; }}
.header-label {{ color: #bdbdbd; font-size: {text}pt; opacity: 0; transition: opacity 200ms ease-out; }}
.hover .chrome, .hover .header-label {{ opacity: 1; }}
.failed .header-label {{ color: #ff8888; opacity: 1; }}
list.todo, list.todo row {{ background-color: #303030; color: #eeeeee; }}
list.todo row {{ padding: {row_pad}px {row_pad}px; }}
list.todo row:selected, list.todo row:selected:focus {{ background-color: #424242; color: #eeeeee; }}
.todo-title {{ font-size: {text}pt; color: #eeeeee; }}
.todo-status {{ font-size: {small}pt; color: #b5b5b5; }}
.note-frame entry.todo-entry {{ background-color: #353535; background-image: none; color: #eeeeee;
  border: 1px solid #585858; border-radius: 4px; box-shadow: none; font-size: {text}pt;
  min-height: {input}px; padding: 0 6px; caret-color: #eeeeee; }}
.note-frame entry.todo-entry:focus {{ border-color: #e9cb48; }}
button.todo-add {{ background: #303030; border: none; box-shadow: none; color: #eeeeee;
  font-size: {text}pt; min-width: {input}px; min-height: {input}px; padding: 0; }}
button.todo-add:hover {{ background: #424242; }}
window.panel, window.panel scrolledwindow, window.panel viewport {{ background-color: #222222; color: #eeeeee; font-size: 11.25pt; }}
window.panel .title {{ font-size: 13pt; font-weight: bold; }}
window.panel list, window.panel list row {{ background-color: #222222; color: #eeeeee; }}
window.panel list row {{ padding: 4px 8px; }}
window.panel list row:selected {{ background-color: #404040; }}
window.panel .list-frame {{ border: 1px solid #585858; }}
window.panel button {{ background-image: none; background-color: #353535; color: #eeeeee;
  border: 1px solid #585858; box-shadow: none; text-shadow: none; padding: 4px 12px; }}
window.panel button:hover {{ background-color: #404040; }}
window.panel button:focus {{ border-color: #e9cb48; }}
window.panel check {{ background-image: none; background-color: #353535; border: 1px solid #808080; color: #222222; }}
window.panel check:checked {{ background-color: #e9cb48; border-color: #e9cb48; }}
window.panel scale trough {{ background-color: #585858; border: none; min-height: 4px; }}
window.panel scale highlight {{ background-color: #e9cb48; border: none; }}
window.panel scale slider {{ background-image: none; background-color: #e9cb48; border: none;
  min-width: 14px; min-height: 14px; border-radius: 7px; }}
menu, .menu, .context-menu {{ background-color: #222222; color: #eeeeee; }}
menu menuitem {{ padding: 6px 12px; min-width: 160px; }}
menu menuitem:hover {{ background-color: #404040; }}
menu menuitem:disabled {{ color: #888888; }}
"#,
        radius = s(14.0),
        stripe = s(3.0),
        text = pt(14.0),
        small = pt(11.0),
        button = s(25.0),
        header = s(22.0),
        input = s(28.0),
        row_pad = s(3.0),
    )
}

/// The tray artwork: amber paper with three ink lines on charcoal (RGBA).
fn icon_rgba(size: usize) -> Vec<u8> {
    let mut pixels = vec![0u8; size * size * 4];
    let at = |n: usize| n * size / 32;
    for y in 0..size {
        for x in 0..size {
            let paper = (at(4)..at(28)).contains(&x) && (at(3)..at(29)).contains(&y);
            let ink = (at(9)..at(23)).contains(&x)
                && [11, 16, 21]
                    .iter()
                    .any(|&t| (at(t)..at(t + 2).max(at(t) + 1)).contains(&y));
            let color: [u8; 4] = if ink {
                [0x40, 0x4c, 0x50, 255]
            } else if paper {
                [0xe9, 0xcb, 0x48, 255]
            } else {
                [0x30, 0x30, 0x30, 255]
            };
            pixels[(y * size + x) * 4..][..4].copy_from_slice(&color);
        }
    }
    pixels
}

fn icon_pixbuf(size: usize) -> gdk_pixbuf::Pixbuf {
    gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(icon_rgba(size)),
        gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        size as i32,
        size as i32,
        size as i32 * 4,
    )
}

struct TrayIcon {
    hidden: bool,
}

impl ksni::Tray for TrayIcon {
    const MENU_ON_ACTIVATE: bool = true;
    fn id(&self) -> String {
        "simplenotes".into()
    }
    fn title(&self) -> String {
        APP.into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 24, 32, 48, 64]
            .into_iter()
            .map(|size| {
                let mut data = icon_rgba(size);
                for pixel in data.chunks_exact_mut(4) {
                    pixel.rotate_right(1); // RGBA -> ARGB
                }
                ksni::Icon {
                    width: size as i32,
                    height: size as i32,
                    data,
                }
            })
            .collect()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: APP.into(),
            description: "Click to open the menu".into(),
            ..Default::default()
        }
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{StandardItem, SubMenu};
        let item = |label: &str, cmd: Cmd| -> ksni::MenuItem<Self> {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |_| send(cmd)),
                ..Default::default()
            }
            .into()
        };
        vec![
            item("New note", Cmd::New),
            item("My notes…", Cmd::Library),
            item("Settings…", Cmd::Settings),
            ksni::MenuItem::Separator,
            item(
                if self.hidden {
                    "Show notes"
                } else {
                    "Hide notes"
                },
                Cmd::ToggleHidden,
            ),
            SubMenu {
                label: "Backup".into(),
                submenu: vec![
                    item("Create a backup", Cmd::Backup),
                    item("Export notes to .txt", Cmd::Export),
                    item("Open data folder", Cmd::Folder),
                ],
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            item("Exit (everything is saved)", Cmd::Exit),
        ]
    }
}

fn message(text: &str, yesno: bool) -> bool {
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        if yesno {
            gtk::MessageType::Question
        } else {
            gtk::MessageType::Info
        },
        if yesno {
            gtk::ButtonsType::YesNo
        } else {
            gtk::ButtonsType::Ok
        },
        text,
    );
    dialog.set_title(APP);
    dialog.set_keep_above(true);
    dialog.set_position(gtk::WindowPosition::Center);
    if yesno {
        dialog.set_default_response(gtk::ResponseType::No);
    }
    let response = dialog.run();
    unsafe { dialog.destroy() };
    response == gtk::ResponseType::Yes
}

fn error(e: impl std::fmt::Display) {
    message(
        &format!("The operation could not be completed.\n\n{e}"),
        false,
    );
}

fn open_folder(path: &Path) {
    match std::process::Command::new("xdg-open").arg(path).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(_) => error(format!("Could not open the folder.\n{}", path.display())),
    }
}

fn work_area_at(x: i32, y: i32) -> (i32, i32, i32, i32) {
    gdk::Display::default()
        .and_then(|d| d.monitor_at_point(x, y))
        .map(|m| {
            let r = m.workarea();
            (r.x(), r.y(), r.width(), r.height())
        })
        .unwrap_or((0, 0, 1280, 720))
}

fn pointer() -> (i32, i32) {
    gdk::Display::default()
        .and_then(|d| d.default_seat())
        .and_then(|s| s.pointer())
        .map(|p| {
            let (_, x, y) = p.position();
            (x, y)
        })
        .unwrap_or((0, 0))
}

/// Keeps a note on the monitor nearest to its saved position.
fn visible_rect(x: i32, y: i32, width: i32, height: i32) -> (i32, i32, i32, i32) {
    let (wx, wy, ww, wh) = work_area_at(x.saturating_add(width / 2), y.saturating_add(height / 2));
    let width = width.max(180).min(ww);
    let height = height.max(120).min(wh);
    let x = x.clamp(wx, (wx + ww - width).max(wx));
    let y = y.clamp(wy, (wy + wh - height).max(wy));
    (x, y, width, height)
}

struct App {
    store: Store,
    windows: RefCell<HashMap<i64, Rc<NoteWindow>>>,
    settings: RefCell<Option<gtk::Window>>,
    library: RefCell<Option<Rc<Library>>>,
    scale: Cell<u32>,
    transparency: Cell<u32>,
    hidden: Cell<bool>,
    css: gtk::CssProvider,
    tray: RefCell<Option<ksni::blocking::Handle<TrayIcon>>>,
    inspect_windows: bool,
}

impl App {
    fn notes(&self) -> Vec<Rc<NoteWindow>> {
        self.windows.borrow().values().cloned().collect()
    }

    fn save_all(&self) -> bool {
        // Try every note even after a failure.
        let mut ok = true;
        for n in self.notes() {
            ok &= n.save();
        }
        ok
    }

    fn refresh_library(&self) {
        if self.library.borrow().is_some() {
            glib::idle_add_local_once(|| {
                if let Some(library) = current_app().and_then(|a| a.library.borrow().clone()) {
                    library.populate();
                }
            });
        }
    }

    fn create_note(self: &Rc<Self>, content: &str) {
        let offset = (self.windows.borrow().len() % 12) as i32 * 24;
        let (px, py) = pointer();
        let (wx, wy, _, _) = work_area_at(px, py);
        match self
            .store
            .create(content, wx + 48 + offset, wy + 48 + offset)
        {
            Ok(note) => {
                self.set_hidden(false);
                self.show_note(note, true);
                self.refresh_library();
            }
            Err(e) => error(e),
        }
    }

    fn show_note(self: &Rc<Self>, note: Note, focus: bool) {
        let existing = self.windows.borrow().get(&note.id).cloned();
        let n = match existing {
            Some(n) => n,
            None => {
                let n = NoteWindow::new(self, &note);
                self.windows.borrow_mut().insert(note.id, n.clone());
                n
            }
        };
        if !self.hidden.get() {
            n.show();
            if focus {
                n.window.present();
            }
        }
    }

    fn set_hidden(&self, hidden: bool) {
        if self.hidden.replace(hidden) == hidden {
            return;
        }
        for n in self.notes() {
            if hidden {
                n.window.hide();
            } else {
                n.show();
            }
        }
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.update(|t| t.hidden = hidden);
        }
    }

    fn opacity(&self) -> f64 {
        1.0 - self.transparency.get().min(TRANSPARENCY_MAX) as f64 / 100.0
    }

    fn set_transparency(&self, transparency: u32) {
        if transparency == self.transparency.get() {
            return;
        }
        match self
            .store
            .set_setting("transparency", &transparency.to_string())
        {
            Ok(()) => {
                self.transparency.set(transparency);
                for n in self.notes() {
                    n.window.set_opacity(self.opacity());
                }
            }
            Err(e) => error(e),
        }
    }

    fn set_scale(&self, scale: u32) {
        if scale == self.scale.get() {
            return;
        }
        match self.store.set_setting("scale", &scale.to_string()) {
            Ok(()) => {
                self.scale.set(scale);
                if let Err(e) = self.css.load_from_data(css(scale).as_bytes()) {
                    eprintln!("Style: {e}");
                }
                for n in self.notes() {
                    n.rescale();
                }
            }
            Err(e) => error(e),
        }
    }

    fn exit(&self) {
        if self.save_all() {
            let _ = self.store.checkpoint();
            gtk::main_quit();
        } else {
            message(
                "Some text has not been saved. The app will stay open so you can copy it or retry saving.",
                false,
            );
        }
    }

    fn command(self: &Rc<Self>, cmd: Cmd) {
        match cmd {
            Cmd::New => self.create_note(""),
            Cmd::Settings => show_settings(self),
            Cmd::Library => show_library(self),
            Cmd::ToggleHidden => self.set_hidden(!self.hidden.get()),
            Cmd::Backup => {
                if self.save_all() {
                    match self.store.backup(true) {
                        Ok(Some(p)) => {
                            message(&format!("Backup created:\n{}", p.display()), false);
                        }
                        Ok(None) => (),
                        Err(e) => error(e),
                    }
                }
            }
            Cmd::Export => {
                if self.save_all() {
                    match self.store.export() {
                        Ok(p) => open_folder(&p),
                        Err(e) => error(e),
                    }
                }
            }
            Cmd::Folder => open_folder(&self.store.directory),
            Cmd::Exit => self.exit(),
        }
    }

    /// Shortcuts shared by every SimpleNotes window.
    fn shortcut(self: &Rc<Self>, event: &gdk::EventKey) -> bool {
        if !event.state().contains(gdk::ModifierType::CONTROL_MASK) {
            return false;
        }
        use gdk::keys::constants as key;
        let k = event.keyval().to_lower();
        if k == key::n {
            self.command(Cmd::New);
        } else if k == key::comma {
            self.command(Cmd::Settings);
        } else if k == key::s {
            self.save_all();
        } else {
            return false;
        }
        true
    }
}

struct NoteWindow {
    app: Weak<App>,
    id: i64,
    window: gtk::Window,
    frame: gtk::Box,
    header_label: gtk::Label,
    stack: gtk::Stack,
    text: gtk::TextView,
    todo_list: gtk::ListBox,
    todo_input: gtk::Entry,
    todo_add: gtk::Button,
    items: RefCell<Vec<TodoItem>>,
    ready: Cell<bool>,
    dirty: Cell<bool>,
    failed: Cell<bool>,
    todo: Cell<bool>,
    editing: Cell<bool>,
    updating: Cell<bool>,
    undo: RefCell<Vec<String>>,
    last_text: RefCell<String>,
    retry: RefCell<Option<glib::SourceId>>,
    geometry: RefCell<Option<glib::SourceId>>,
}

fn edge_at(window: &gtk::Window, root: (f64, f64), margin: i32) -> Option<gdk::WindowEdge> {
    let (wx, wy) = window.position();
    let (w, h) = window.size();
    let x = root.0 as i32 - wx;
    let y = root.1 as i32 - wy;
    let (left, right) = (x < margin, x >= w - margin);
    let (top, bottom) = (y < margin, y >= h - margin);
    use gdk::WindowEdge::*;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => NorthWest,
        (true, _, _, true) => NorthEast,
        (_, true, true, _) => SouthWest,
        (_, true, _, true) => SouthEast,
        (true, ..) => North,
        (_, true, ..) => South,
        (.., true, _) => West,
        (.., true) => East,
        _ => return None,
    })
}

fn edge_cursor(edge: Option<gdk::WindowEdge>) -> &'static str {
    use gdk::WindowEdge::*;
    match edge {
        Some(NorthWest) => "nw-resize",
        Some(NorthEast) => "ne-resize",
        Some(SouthWest) => "sw-resize",
        Some(SouthEast) => "se-resize",
        Some(North) => "n-resize",
        Some(South) => "s-resize",
        Some(West) => "w-resize",
        Some(East) => "e-resize",
        _ => "default",
    }
}

impl NoteWindow {
    fn new(app: &Rc<App>, note: &Note) -> Rc<Self> {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(&format!("Note {} · {APP}", note.id));
        window.set_decorated(false);
        window.set_keep_below(true);
        window.set_skip_taskbar_hint(!app.inspect_windows);
        window.set_skip_pager_hint(!app.inspect_windows);
        window.set_focus_on_map(false);
        window.style_context().add_class("note");
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.style_context().add_class("note-frame");
        match WidgetExt::screen(&window).and_then(|s| s.rgba_visual().filter(|_| s.is_composited()))
        {
            Some(visual) => {
                window.set_visual(Some(&visual));
                window.set_app_paintable(true);
            }
            None => frame.style_context().add_class("square"),
        }
        let (x, y, width, height) = visible_rect(note.x, note.y, note.width, note.height);
        window.set_default_size(width, height);
        window.move_(x, y);

        let header_label = gtk::Label::new(None);
        header_label.set_xalign(0.0);
        header_label.set_ellipsize(pango::EllipsizeMode::End);
        header_label.style_context().add_class("header-label");
        let chrome = |label: &str, tip: &str| {
            let b = gtk::Button::with_label(label);
            b.set_relief(gtk::ReliefStyle::None);
            b.set_can_focus(false);
            b.set_tooltip_text(Some(tip));
            b.style_context().add_class("chrome");
            b
        };
        let close = chrome("×", "Archive");
        let plus = chrome("+", "New note");
        let dots = chrome("···", "Options");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        header.pack_start(&close, false, false, 0);
        header.pack_start(&header_label, true, true, 2);
        header.pack_end(&dots, false, false, 0);
        header.pack_end(&plus, false, false, 0);
        let header_events = gtk::EventBox::new();
        header_events.set_visible_window(false);
        header_events.add(&header);
        frame.pack_start(&header_events, false, false, 0);

        let text = gtk::TextView::new();
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        text.set_accepts_tab(false);
        if let Some(buffer) = text.buffer() {
            buffer.set_text(&note.text);
        }
        let text_scroll =
            gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        text_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        text_scroll.add(&text);

        let todo_list = gtk::ListBox::new();
        todo_list.set_selection_mode(gtk::SelectionMode::Single);
        todo_list.style_context().add_class("todo");
        let list_scroll =
            gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        list_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        list_scroll.add(&todo_list);
        let todo_input = gtk::Entry::new();
        todo_input.set_placeholder_text(Some("New task…"));
        todo_input.set_max_length(32767);
        todo_input.style_context().add_class("todo-entry");
        let todo_add = gtk::Button::with_label("+");
        todo_add.set_tooltip_text(Some("Add task"));
        todo_add.style_context().add_class("todo-add");
        let input_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        input_row.pack_start(&todo_input, true, true, 0);
        input_row.pack_end(&todo_add, false, false, 0);
        let todo_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        todo_box.pack_start(&list_scroll, true, true, 0);
        todo_box.pack_end(&input_row, false, false, 0);

        let stack = gtk::Stack::new();
        stack.add_named(&text_scroll, "text");
        stack.add_named(&todo_box, "todo");
        frame.pack_start(&stack, true, true, 0);

        let events = gtk::EventBox::new();
        events.set_visible_window(false);
        events.add(&frame);
        window.add(&events);

        let n = Rc::new(Self {
            app: Rc::downgrade(app),
            id: note.id,
            window,
            frame,
            header_label,
            stack,
            text,
            todo_list,
            todo_input,
            todo_add,
            items: RefCell::new(vec![]),
            ready: Cell::new(false),
            dirty: Cell::new(false),
            failed: Cell::new(false),
            todo: Cell::new(false),
            editing: Cell::new(false),
            updating: Cell::new(false),
            undo: RefCell::new(vec![]),
            last_text: RefCell::new(note.text.clone()),
            retry: RefCell::new(None),
            geometry: RefCell::new(None),
        });
        n.connect(&header_events, &events, &close, &plus, &dots, &input_row);
        n.rescale();
        // Realize the contents only: hiding a mapped window makes the window
        // manager drop its below/skip-taskbar state, and GTK does not restore it.
        if let Some(child) = n.window.child() {
            child.show_all();
        }
        n.stack.set_visible_child_name("text");
        if note.todo {
            n.show_todo();
        }
        n.ready.set(true);
        n.update_header();
        n
    }

    fn connect(
        self: &Rc<Self>,
        header: &gtk::EventBox,
        events: &gtk::EventBox,
        close: &gtk::Button,
        plus: &gtk::Button,
        dots: &gtk::Button,
        input_row: &gtk::Box,
    ) {
        let weak = Rc::downgrade(self);
        let with = move |f: &mut dyn FnMut(&Rc<NoteWindow>)| {
            if let Some(n) = weak.upgrade() {
                f(&n);
            }
        };
        let w = with.clone();
        close.connect_clicked(move |_| w(&mut |n| n.archive()));
        let w = with.clone();
        plus.connect_clicked(move |_| {
            w(&mut |n| {
                if let Some(app) = n.app.upgrade() {
                    app.create_note("");
                }
            })
        });
        let w = with.clone();
        dots.connect_clicked(move |button| {
            w(&mut |n| {
                let menu = n.menu(None);
                menu.popup_at_widget(
                    button,
                    gdk::Gravity::SouthEast,
                    gdk::Gravity::NorthEast,
                    None,
                );
            })
        });

        let margin = 6;
        for (area, is_header) in [(header, true), (events, false)] {
            area.add_events(
                gdk::EventMask::POINTER_MOTION_MASK | gdk::EventMask::BUTTON_PRESS_MASK,
            );
            let w = with.clone();
            area.connect_button_press_event(move |_, event| {
                let mut stop = false;
                w(&mut |n| {
                    let edge = edge_at(&n.window, event.root(), margin);
                    if event.event_type() != gdk::EventType::ButtonPress {
                        return;
                    }
                    if event.button() == 1 {
                        if let Some(edge) = edge {
                            n.window.begin_resize_drag(
                                edge,
                                1,
                                event.root().0 as i32,
                                event.root().1 as i32,
                                event.time(),
                            );
                            stop = true;
                        } else if is_header {
                            n.window.begin_move_drag(
                                1,
                                event.root().0 as i32,
                                event.root().1 as i32,
                                event.time(),
                            );
                            stop = true;
                        }
                    } else if event.button() == 3 {
                        n.menu(None).popup_at_pointer(Some(event));
                        stop = true;
                    }
                });
                if stop {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            let w = with.clone();
            area.connect_motion_notify_event(move |_, event| {
                w(&mut |n| {
                    let edge = edge_at(&n.window, event.root(), margin);
                    if let (Some(gdk_window), Some(display)) =
                        (n.window.window(), gdk::Display::default())
                    {
                        let cursor = gdk::Cursor::from_name(&display, edge_cursor(edge));
                        gdk_window.set_cursor(cursor.as_ref());
                    }
                });
                glib::Propagation::Proceed
            });
        }

        self.window
            .add_events(gdk::EventMask::ENTER_NOTIFY_MASK | gdk::EventMask::LEAVE_NOTIFY_MASK);
        let w = with.clone();
        self.window.connect_enter_notify_event(move |_, _| {
            w(&mut |n| n.set_hover(true));
            glib::Propagation::Proceed
        });
        let w = with.clone();
        self.window.connect_leave_notify_event(move |_, event| {
            if event.detail() != gdk::NotifyType::Inferior
                && event.mode() == gdk::CrossingMode::Normal
            {
                w(&mut |n| n.set_hover(false));
            }
            glib::Propagation::Proceed
        });

        let w = with.clone();
        self.window.connect_delete_event(move |_, _| {
            w(&mut |n| n.archive());
            glib::Propagation::Stop
        });
        let w = with.clone();
        self.window.connect_configure_event(move |_, _| {
            w(&mut |n| n.schedule_geometry());
            false
        });
        let w = with.clone();
        self.window.connect_key_press_event(move |_, event| {
            let mut stop = false;
            w(&mut |n| stop = n.key(event));
            if stop {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });

        if let Some(buffer) = self.text.buffer() {
            let w = with.clone();
            buffer.connect_changed(move |buffer| {
                w(&mut |n| {
                    if !n.ready.get() || n.todo.get() {
                        return;
                    }
                    let current = buffer
                        .text(&buffer.start_iter(), &buffer.end_iter(), false)
                        .map(|s| s.to_string())
                        .unwrap_or_default();
                    if !n.updating.get() {
                        let previous = n.last_text.replace(current.clone());
                        let mut undo = n.undo.borrow_mut();
                        undo.push(previous);
                        if undo.len() > UNDO_LIMIT {
                            undo.remove(0);
                        }
                    } else {
                        *n.last_text.borrow_mut() = current;
                    }
                    n.dirty.set(true);
                    n.save();
                })
            });
        }
        let w = with.clone();
        self.text.connect_populate_popup(move |_, popup| {
            w(&mut |n| {
                if let Ok(menu) = popup.clone().downcast::<gtk::Menu>() {
                    let undo = gtk::MenuItem::with_label("Undo");
                    undo.set_sensitive(!n.undo.borrow().is_empty());
                    let weak = Rc::downgrade(n);
                    undo.connect_activate(move |_| {
                        if let Some(n) = weak.upgrade() {
                            n.undo();
                        }
                    });
                    menu.prepend(&gtk::SeparatorMenuItem::new());
                    menu.prepend(&undo);
                    n.append_note_items(&menu);
                    menu.show_all();
                }
            })
        });
        let w = with.clone();
        self.todo_input.connect_populate_popup(move |_, popup| {
            w(&mut |n| {
                if let Ok(menu) = popup.clone().downcast::<gtk::Menu>() {
                    n.append_note_items(&menu);
                    menu.show_all();
                }
            })
        });
        let w = with.clone();
        self.todo_input.connect_changed(move |_| {
            w(&mut |n| {
                if n.ready.get() && !n.updating.get() {
                    n.dirty.set(true);
                    n.save();
                }
            })
        });
        let w = with.clone();
        self.todo_input
            .connect_activate(move |_| w(&mut |n| n.commit_task()));
        let w = with.clone();
        self.todo_add
            .connect_clicked(move |_| w(&mut |n| n.commit_task()));
        let w = with.clone();
        self.todo_list.connect_row_activated(move |_, row| {
            let index = row.index();
            w(&mut |n| n.defer_todo_action(true, index))
        });
        let w = with.clone();
        input_row.connect_button_press_event(move |_, event| {
            if event.button() == 3 {
                w(&mut |n| n.menu(None).popup_at_pointer(Some(event)));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let w = with;
        self.todo_list.connect_button_press_event(move |_, event| {
            if event.button() == 3 {
                w(&mut |n| n.menu(None).popup_at_pointer(Some(event)));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }

    fn key(self: &Rc<Self>, event: &gdk::EventKey) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        use gdk::keys::constants as key;
        let ctrl = event.state().contains(gdk::ModifierType::CONTROL_MASK);
        if ctrl && event.keyval().to_lower() == key::z && self.text.has_focus() {
            self.undo();
            return true;
        }
        if app.shortcut(event) {
            return true;
        }
        let focus = self.window.focused_widget();
        let row = focus.and_then(|f| f.downcast::<gtk::ListBoxRow>().ok());
        if let (true, Some(row)) = (self.todo.get(), row) {
            let k = event.keyval();
            if k == key::space || k == key::F2 {
                self.defer_todo_action(k == key::F2, row.index());
                return true;
            }
        }
        false
    }

    /// Shows the note on the desktop layer, outside the taskbar and pager.
    fn show(&self) {
        let listed = self.app.upgrade().is_some_and(|a| a.inspect_windows);
        self.window.set_keep_below(true);
        self.window.set_skip_taskbar_hint(!listed);
        self.window.set_skip_pager_hint(!listed);
        if let Some(app) = self.app.upgrade() {
            self.window.set_opacity(app.opacity());
        }
        self.window.show();
        // Ask again once mapped, in case the window manager reset the state.
        self.window.set_keep_below(true);
        self.window.set_skip_taskbar_hint(!listed);
        self.window.set_skip_pager_hint(!listed);
    }

    fn set_hover(&self, hovered: bool) {
        let style = self.frame.style_context();
        if hovered {
            style.add_class("hover");
        } else {
            style.remove_class("hover");
        }
    }

    /// After a popup menu closes the pointer may have left without a leave event.
    fn refresh_hover(&self) {
        let (px, py) = pointer();
        let (wx, wy) = self.window.position();
        let (w, h) = self.window.size();
        self.set_hover(px >= wx && px < wx + w && py >= wy && py < wy + h);
    }

    fn px(&self, n: i32) -> i32 {
        let scale = self.app.upgrade().map_or(100, |a| a.scale.get()) as i32;
        (n * scale / 100).max(1)
    }

    fn rescale(&self) {
        let pad = self.px(12);
        self.stack.set_margin_start(pad);
        self.stack.set_margin_end(pad);
        self.stack.set_margin_bottom(pad);
        self.stack.set_margin_top(self.px(7));
        self.window.set_size_request(self.px(180), self.px(120));
        if self.todo.get() {
            self.refresh_todo();
        }
    }

    fn current_text(&self) -> String {
        self.text
            .buffer()
            .and_then(|b| b.text(&b.start_iter(), &b.end_iter(), false))
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    fn set_text(&self, text: &str) {
        self.updating.set(true);
        if let Some(buffer) = self.text.buffer() {
            buffer.set_text(text);
        }
        self.updating.set(false);
    }

    fn undo(&self) {
        let previous = self.undo.borrow_mut().pop();
        if let Some(previous) = previous {
            self.set_text(&previous);
        }
    }

    fn update_header(&self) {
        let style = self.frame.style_context();
        if self.failed.get() {
            style.add_class("failed");
            self.header_label.set_text("Not saved · retrying");
        } else {
            style.remove_class("failed");
            let label = if self.todo.get() {
                let items = self.items.borrow();
                format!(
                    "ToDo · {}/{}",
                    items.iter().filter(|i| i.status == 2).count(),
                    items.len()
                )
            } else {
                String::new()
            };
            self.header_label.set_text(&label);
        }
    }

    fn save(&self) -> bool {
        if !self.ready.get() || !self.dirty.get() {
            return !self.failed.get();
        }
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let result = if self.todo.get() {
            app.store.save_todo_draft(self.id, &self.todo_input.text())
        } else {
            app.store.save_text(self.id, &self.current_text())
        };
        let ok = result.is_ok();
        self.dirty.set(!ok);
        self.failed.set(!ok);
        if ok {
            if let Some(source) = self.retry.take() {
                source.remove();
            }
        } else if self.retry.borrow().is_none() {
            let id = self.id;
            *self.retry.borrow_mut() =
                Some(glib::timeout_add_local(Duration::from_secs(3), move || {
                    let n = current_app().and_then(|a| a.windows.borrow().get(&id).cloned());
                    match n {
                        Some(n) if !n.save() => glib::ControlFlow::Continue,
                        Some(n) => {
                            n.retry.take();
                            glib::ControlFlow::Break
                        }
                        None => glib::ControlFlow::Break,
                    }
                }));
        }
        self.update_header();
        ok
    }

    fn schedule_geometry(&self) {
        if !self.ready.get() {
            return;
        }
        if let Some(source) = self.geometry.take() {
            source.remove();
        }
        let id = self.id;
        *self.geometry.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(400),
            move || {
                if let Some(n) = current_app().and_then(|a| a.windows.borrow().get(&id).cloned()) {
                    n.geometry.take();
                    n.save_position();
                }
            },
        ));
    }

    fn save_position(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if !self.window.is_visible() {
            return;
        }
        let (x, y) = self.window.position();
        let (width, height) = self.window.size();
        if let Err(e) = app.store.geometry(self.id, x, y, width, height) {
            error(e);
        }
    }

    fn archive(&self) {
        if !self.save() {
            error("The text could not be saved. Copy its contents before closing.");
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.flush_geometry();
        match app.store.archive(self.id, true) {
            Ok(()) => {
                app.windows.borrow_mut().remove(&self.id);
                app.refresh_library();
                self.close_window();
            }
            Err(e) => error(e),
        }
    }

    fn flush_geometry(&self) {
        if let Some(source) = self.geometry.take() {
            source.remove();
            self.save_position();
        }
    }

    fn close_window(&self) {
        if let Some(source) = self.retry.take() {
            source.remove();
        }
        if let Some(source) = self.geometry.take() {
            source.remove();
        }
        unsafe { self.window.destroy() };
    }

    fn menu(self: &Rc<Self>, _editor: Option<&gtk::Widget>) -> gtk::Menu {
        let menu = gtk::Menu::new();
        self.append_note_items(&menu);
        menu.set_attach_widget(Some(&self.window));
        let weak = Rc::downgrade(self);
        menu.connect_deactivate(move |menu| {
            let menu = menu.clone();
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                menu.detach();
                if let Some(n) = weak.upgrade() {
                    n.refresh_hover();
                }
            });
        });
        menu.show_all();
        menu
    }

    fn append_note_items(self: &Rc<Self>, menu: &gtk::Menu) {
        let editing = !menu.children().is_empty();
        if editing {
            menu.append(&gtk::SeparatorMenuItem::new());
        }
        let weak = Rc::downgrade(self);
        let add = |label: &str, action: fn(&Rc<NoteWindow>)| {
            let item = gtk::MenuItem::with_label(label);
            let weak = weak.clone();
            item.connect_activate(move |_| {
                let weak = weak.clone();
                // Run after the menu has closed so dialogs and window changes are safe.
                glib::idle_add_local_once(move || {
                    if let Some(n) = weak.upgrade() {
                        action(&n);
                    }
                });
            });
            menu.append(&item);
        };
        add("New note", |n| {
            if let Some(app) = n.app.upgrade() {
                app.command(Cmd::New);
            }
        });
        add("Settings…", |n| {
            if let Some(app) = n.app.upgrade() {
                app.command(Cmd::Settings);
            }
        });
        add("Archive (can be restored)", |n| n.archive());
        if self.todo.get() {
            add("Disable ToDoList", |n| n.toggle_todo());
        } else if self.current_text().starts_with('-') {
            add("Enable ToDoList", |n| n.toggle_todo());
        }
    }

    fn toggle_todo(&self) {
        if !self.save() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.todo.get() {
            match app.store.disable_todo(self.id) {
                Ok(content) => {
                    self.todo.set(false);
                    self.set_text(&content);
                    self.undo.borrow_mut().clear();
                    *self.last_text.borrow_mut() = content;
                    self.stack.set_visible_child_name("text");
                    self.text.grab_focus();
                    self.update_header();
                    app.refresh_library();
                }
                Err(e) => error(e),
            }
        } else {
            match app.store.convert_to_todo(self.id) {
                Ok(()) => {
                    self.show_todo();
                    self.todo_input.grab_focus();
                    app.refresh_library();
                }
                Err(e) => error(e),
            }
        }
    }

    fn show_todo(&self) {
        self.todo.set(true);
        self.stack.set_visible_child_name("todo");
        self.refresh_todo();
    }

    fn refresh_todo(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = match app.store.todo_state(self.id) {
            Ok(state) => state,
            Err(e) => return error(e),
        };
        let selected = self.todo_list.selected_row().map(|r| r.index());
        let had_focus = self
            .window
            .focused_widget()
            .is_some_and(|f| f.is::<gtk::ListBoxRow>());
        for child in self.todo_list.children() {
            self.todo_list.remove(&child);
        }
        let size = self.px(11);
        for (index, item) in state.items.iter().enumerate() {
            let circle = gtk::DrawingArea::new();
            circle.set_size_request(size, size);
            circle.set_valign(gtk::Align::Start);
            circle.set_margin_top(self.px(6));
            let color = STATUS_COLOR[item.status as usize];
            circle.connect_draw(move |area, cr| {
                let w = area.allocated_width() as f64;
                let h = area.allocated_height() as f64;
                cr.set_source_rgb(color.0, color.1, color.2);
                cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                glib::Propagation::Stop
            });
            let circle_events = gtk::EventBox::new();
            circle_events.set_tooltip_text(Some("Change status"));
            circle_events.add(&circle);
            let id = self.id;
            circle_events.connect_button_press_event(move |_, event| {
                if event.button() == 1 && event.event_type() == gdk::EventType::ButtonPress {
                    if let Some(n) = app_note(id) {
                        n.defer_todo_action(false, index as i32);
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            let title = gtk::Label::new(Some(&item.text));
            title.set_xalign(0.0);
            title.set_ellipsize(pango::EllipsizeMode::End);
            title.style_context().add_class("todo-title");
            let status = gtk::Label::new(Some(STATUS[item.status as usize]));
            status.set_xalign(0.0);
            status.style_context().add_class("todo-status");
            let labels = gtk::Box::new(gtk::Orientation::Vertical, 0);
            labels.pack_start(&title, false, false, 0);
            labels.pack_start(&status, false, false, 0);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, self.px(9));
            content.pack_start(&circle_events, false, false, self.px(2) as u32);
            content.pack_start(&labels, true, true, 0);
            let row = gtk::ListBoxRow::new();
            row.set_activatable(false);
            row.add(&content);
            row.set_tooltip_text(Some(&format!(
                "{}: {}",
                STATUS[item.status as usize], item.text
            )));
            self.todo_list.add(&row);
            row.connect_button_press_event(move |_, event| {
                if event.button() == 1 && event.event_type() == gdk::EventType::DoubleButtonPress {
                    if let Some(n) = app_note(id) {
                        n.defer_todo_action(true, index as i32);
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        self.todo_list.show_all();
        if let Some(row) = selected.and_then(|i| self.todo_list.row_at_index(i)) {
            self.todo_list.select_row(Some(&row));
            if had_focus {
                row.grab_focus();
            }
        }
        *self.items.borrow_mut() = state.items;
        self.editing.set(state.editing.is_some());
        self.updating.set(true);
        self.todo_input.set_text(&state.draft);
        self.updating.set(false);
        self.todo_add
            .set_label(if self.editing.get() { "✓" } else { "+" });
        self.todo_add.set_tooltip_text(Some(if self.editing.get() {
            "Save task"
        } else {
            "Add task"
        }));
        self.update_header();
        app.refresh_library();
    }

    fn commit_task(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.save() {
            match app.store.commit_todo_draft(self.id) {
                Ok(()) => {
                    self.refresh_todo();
                    self.todo_input.grab_focus();
                }
                Err(e) => error(e),
            }
        }
    }

    fn defer_todo_action(&self, edit: bool, index: i32) {
        if index < 0 {
            return;
        }
        let id = self.id;
        glib::idle_add_local_once(move || {
            if let Some(n) = app_note(id) {
                n.todo_action(edit, index as usize);
            }
        });
    }

    fn todo_action(&self, edit: bool, index: usize) {
        if !self.save() {
            error("Could not save the task draft.");
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(item) = self.items.borrow().get(index).cloned() else {
            return;
        };
        if let Some(row) = self.todo_list.row_at_index(index as i32) {
            self.todo_list.select_row(Some(&row));
        }
        if edit {
            if !self.todo_input.text().trim().is_empty() {
                message("First save the task you are editing by pressing Enter or clicking the button on the right.", false);
                return;
            }
            match app.store.edit_todo_item(self.id, item.id) {
                Ok(()) => {
                    self.refresh_todo();
                    self.todo_input.grab_focus();
                    self.todo_input.select_region(0, -1);
                }
                Err(e) => error(e),
            }
        } else {
            match app.store.cycle_todo_item(self.id, item.id) {
                Ok(complete) => {
                    self.refresh_todo();
                    if complete
                        && message(
                            "All tasks are done!\n\nWould you like to archive this list?",
                            true,
                        )
                    {
                        self.archive();
                    }
                }
                Err(e) => error(e),
            }
        }
    }
}

fn app_note(id: i64) -> Option<Rc<NoteWindow>> {
    current_app().and_then(|a| a.windows.borrow().get(&id).cloned())
}

fn panel_window(app: &Rc<App>, title: &str, width: i32, height: i32) -> gtk::Window {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(title);
    window.set_default_size(width, height);
    window.set_position(gtk::WindowPosition::Center);
    window.set_skip_taskbar_hint(!app.inspect_windows);
    window.style_context().add_class("panel");
    let weak = Rc::downgrade(app);
    window.connect_key_press_event(move |_, event| {
        if weak.upgrade().is_some_and(|app| app.shortcut(event)) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window
}

fn label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_line_wrap(true);
    label
}

fn show_settings(app: &Rc<App>) {
    if let Some(window) = app.settings.borrow().as_ref() {
        window.present();
        return;
    }
    let window = panel_window(app, "Settings · SimpleNotes", 360, 320);
    window.set_resizable(false);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_border_width(24);
    let title = label("Settings");
    title.style_context().add_class("title");
    content.pack_start(&title, false, false, 0);
    let startup = gtk::CheckButton::with_label("Start when you log in");
    startup.set_active(startup_enabled());
    startup.connect_toggled(|check| {
        if let Err(e) = set_startup(check.is_active()) {
            check.set_active(startup_enabled());
            error(e);
        }
    });
    content.pack_start(&startup, false, false, 4);
    content.pack_start(&label("Scale"), false, false, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let scale = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        SCALE_MIN as f64,
        SCALE_MAX as f64,
        1.0,
    );
    scale.set_draw_value(false);
    scale.set_value(app.scale.get() as f64);
    let value = gtk::Label::new(Some(&format!("{} %", app.scale.get())));
    value.set_width_chars(6);
    let weak = Rc::downgrade(app);
    let value_label = value.clone();
    scale.connect_value_changed(move |scale| {
        let percent = scale.value().round() as u32;
        value_label.set_text(&format!("{percent} %"));
        if let Some(app) = weak.upgrade() {
            app.set_scale(percent);
        }
    });
    row.pack_start(&scale, true, true, 0);
    row.pack_start(&value, false, false, 0);
    content.pack_start(&row, false, false, 0);
    content.pack_start(&label("Transparency"), false, false, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let transparency = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        0.0,
        TRANSPARENCY_MAX as f64,
        1.0,
    );
    transparency.set_draw_value(false);
    transparency.set_value(app.transparency.get() as f64);
    let value = gtk::Label::new(Some(&format!("{} %", app.transparency.get())));
    value.set_width_chars(6);
    let weak = Rc::downgrade(app);
    let value_label = value.clone();
    transparency.connect_value_changed(move |scale| {
        let percent = (scale.value().round() as u32).min(TRANSPARENCY_MAX);
        value_label.set_text(&format!("{percent} %"));
        if let Some(app) = weak.upgrade() {
            app.set_transparency(percent);
        }
    });
    row.pack_start(&transparency, true, true, 0);
    row.pack_start(&value, false, false, 0);
    content.pack_start(&row, false, false, 0);
    content.pack_start(&label("Changes take effect immediately."), false, false, 0);
    window.add(&content);
    let weak = Rc::downgrade(app);
    window.connect_destroy(move |_| {
        if let Some(app) = weak.upgrade() {
            app.settings.borrow_mut().take();
        }
    });
    *app.settings.borrow_mut() = Some(window.clone());
    window.show_all();
    window.present();
}

struct Library {
    app: Weak<App>,
    window: gtk::Window,
    list: gtk::ListBox,
    notes: RefCell<Vec<Note>>,
}

impl Library {
    fn populate(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let selected = self.list.selected_row().map_or(0, |r| r.index());
        for child in self.list.children() {
            self.list.remove(&child);
        }
        match app.store.notes() {
            Ok(notes) => {
                for n in &notes {
                    let preview = n
                        .text
                        .lines()
                        .find(|s| !s.trim().is_empty())
                        .unwrap_or("Empty note")
                        .chars()
                        .take(58)
                        .collect::<String>();
                    let text = format!(
                        "{}  #{}  {}",
                        if n.archived {
                            "[Archived]"
                        } else {
                            "[Desktop]"
                        },
                        n.id,
                        preview
                    );
                    let row = label(&text);
                    row.set_line_wrap(false);
                    row.set_ellipsize(pango::EllipsizeMode::End);
                    self.list.add(&row);
                }
                *self.notes.borrow_mut() = notes;
                self.list.show_all();
                let row = self
                    .list
                    .row_at_index(selected)
                    .or_else(|| self.list.row_at_index(0));
                self.list.select_row(row.as_ref());
            }
            Err(e) => error(e),
        }
    }

    fn open_selected(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(index) = self.list.selected_row().map(|r| r.index()) else {
            return;
        };
        let Some(note) = self.notes.borrow().get(index as usize).cloned() else {
            return;
        };
        match app.store.archive(note.id, false) {
            Ok(()) => {
                app.set_hidden(false);
                app.show_note(note, true);
                self.populate();
            }
            Err(e) => error(e),
        }
    }
}

fn show_library(app: &Rc<App>) {
    if let Some(library) = app.library.borrow().as_ref() {
        library.window.present();
        return;
    }
    let window = panel_window(app, "My notes · SimpleNotes", 512, 510);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_border_width(24);
    let title = label("MY NOTES");
    title.style_context().add_class("title");
    content.pack_start(&title, false, false, 0);
    content.pack_start(
        &label("Closing a note archives it. You can restore it here."),
        false,
        false,
        0,
    );
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_min_content_height(260);
    scroll.style_context().add_class("list-frame");
    scroll.add(&list);
    content.pack_start(&scroll, true, true, 4);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let open = gtk::Button::with_label("Open / restore");
    let new = gtk::Button::with_label("New note");
    buttons.pack_start(&open, false, false, 0);
    buttons.pack_end(&new, false, false, 0);
    content.pack_start(&buttons, false, false, 4);
    content.pack_start(
        &label("Restored notes appear on your desktop."),
        false,
        false,
        0,
    );
    window.add(&content);
    let library = Rc::new(Library {
        app: Rc::downgrade(app),
        window: window.clone(),
        list: list.clone(),
        notes: RefCell::new(vec![]),
    });
    let weak = Rc::downgrade(&library);
    open.connect_clicked(move |_| {
        if let Some(library) = weak.upgrade() {
            library.open_selected();
        }
    });
    let weak = Rc::downgrade(&library);
    list.connect_row_activated(move |_, _| {
        if let Some(library) = weak.upgrade() {
            library.open_selected();
        }
    });
    new.connect_clicked(|_| send(Cmd::New));
    let weak = Rc::downgrade(app);
    window.connect_destroy(move |_| {
        if let Some(app) = weak.upgrade() {
            app.library.borrow_mut().take();
        }
    });
    library.populate();
    *app.library.borrow_mut() = Some(library);
    window.show_all();
    window.present();
}

fn autostart_file() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("autostart").join("simplenotes.desktop"))
}

/// Quotes an argument for the Exec key of a desktop entry.
fn desktop_exec_arg(arg: &str) -> String {
    let mut quoted = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    // The desktop-entry string type itself escapes backslashes once more.
    quoted.replace('\\', "\\\\")
}

fn desktop_entry(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=SimpleNotes\nComment=Desktop sticky notes\nExec={} --autostart\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        desktop_exec_arg(&executable.to_string_lossy())
    )
}

fn startup_enabled() -> bool {
    autostart_file().is_some_and(|p| p.exists())
}

fn set_startup(enabled: bool) -> crate::storage::Result<()> {
    let path = autostart_file().ok_or("HOME could not be found.")?;
    if enabled {
        std::fs::create_dir_all(path.parent().unwrap())?;
        let entry = desktop_entry(&std::env::current_exe()?);
        let staging = path.with_extension("desktop.tmp");
        std::fs::write(&staging, entry)?;
        std::fs::rename(staging, path)?;
    } else {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => (),
        }
    }
    Ok(())
}

fn data_directory(args: &[std::ffi::OsString]) -> Result<PathBuf, &'static str> {
    if let Some(index) = args.iter().position(|s| s == "--data-dir") {
        return args
            .get(index + 1)
            .map(PathBuf::from)
            .ok_or("A path is required after --data-dir.");
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|p| p.join("SimpleNotes"))
        .ok_or("HOME could not be found.")
}

pub fn run() {
    let args = std::env::args_os().collect::<Vec<_>>();
    let flag = |name: &str| args.iter().any(|s| s == name);
    let autostart = flag("--autostart");
    let name = crate::instance::name();
    // Ask a running instance first; it shows its settings unless this is autostart.
    let instance = match crate::instance::Instance::acquire(&name) {
        Ok(Some(instance)) => Some(instance),
        Ok(None) => {
            if !autostart {
                let _ = crate::instance::notify(&name, "settings");
            }
            return;
        }
        Err(e) => {
            eprintln!("Single-instance lock: {e}");
            None
        }
    };
    // Notes are placed at saved coordinates and kept below other windows.
    // Wayland does not let applications do either, so use XWayland when present.
    if std::env::var_os("GDK_BACKEND").is_none() && std::env::var_os("DISPLAY").is_some() {
        std::env::set_var("GDK_BACKEND", "x11");
    }
    if let Err(e) = gtk::init() {
        eprintln!("SimpleNotes could not start the graphical interface: {e}");
        return;
    }
    glib::set_application_name(APP);
    glib::set_prgname(Some("simplenotes"));
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(true);
    }
    gtk::Window::set_default_icon(&icon_pixbuf(64));
    if instance.is_none() {
        error("Another copy of SimpleNotes could not be detected reliably.");
    }
    let directory = match data_directory(&args) {
        Ok(d) => d,
        Err(e) => return error(e),
    };
    let store = match Store::open(&directory) {
        Ok(s) => s,
        Err(e) => {
            return error(format!(
            "{e}\n\nData: {}\nThe database was not replaced. Backups are in the backups subfolder.",
            directory.display()
        ))
        }
    };
    let transparency = store
        .setting("transparency")
        .ok()
        .flatten()
        .and_then(|s| s.parse().ok())
        .filter(|t| *t <= TRANSPARENCY_MAX)
        .unwrap_or(0);
    let scale = store
        .setting("scale")
        .ok()
        .flatten()
        .and_then(|s| s.parse().ok())
        .filter(|s| (SCALE_MIN..=SCALE_MAX).contains(s))
        .unwrap_or(100);
    let provider = gtk::CssProvider::new();
    if let Err(e) = provider.load_from_data(css(scale).as_bytes()) {
        eprintln!("Style: {e}");
    }
    if let Some(screen) = gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    let app = Rc::new(App {
        store,
        windows: RefCell::new(HashMap::new()),
        settings: RefCell::new(None),
        library: RefCell::new(None),
        scale: Cell::new(scale),
        transparency: Cell::new(transparency),
        hidden: Cell::new(false),
        css: provider,
        tray: RefCell::new(None),
        inspect_windows: flag("--inspect-windows"),
    });
    APP_STATE.with(|a| *a.borrow_mut() = Some(app.clone()));
    if let Some(instance) = instance {
        instance.listen(|request| {
            if request == "settings" {
                send(Cmd::Settings);
            }
        });
    }
    {
        use ksni::blocking::TrayMethods;
        match (TrayIcon { hidden: false }).spawn() {
            Ok(handle) => *app.tray.borrow_mut() = Some(handle),
            Err(e) => {
                show_settings(&app);
                error(format!("Could not add the system tray icon. Reopen SimpleNotes once your desktop has finished loading.\n\n{e}"));
            }
        }
    }
    match app.store.notes() {
        Ok(notes) if notes.is_empty() => app.create_note(""),
        Ok(notes) => {
            for note in notes.into_iter().filter(|n| !n.archived) {
                app.show_note(note, false);
            }
        }
        Err(e) => error(e),
    }
    if let Err(e) = app.store.backup(false) {
        error(format!(
            "Your notes are being saved, but the backup failed: {e}"
        ));
    }
    glib::timeout_add_seconds_local(60 * 60, || {
        if let Some(app) = current_app() {
            if let Err(e) = app.store.backup(false) {
                eprintln!("Automatic backup: {e}");
            }
        }
        glib::ControlFlow::Continue
    });
    if let Some(screen) = gdk::Screen::default() {
        screen.connect_monitors_changed(|_| {
            for n in current_app().map(|a| a.notes()).unwrap_or_default() {
                let (x, y) = n.window.position();
                let (w, h) = n.window.size();
                let (x, y, w, h) = visible_rect(x, y, w, h);
                n.window.move_(x, y);
                n.window.resize(w, h);
            }
        });
    }
    // Logging out or `kill` sends these; save before leaving.
    for signal in [1, 2, 15] {
        glib::unix_signal_add_local(signal, || {
            if let Some(app) = current_app() {
                app.save_all();
                for n in app.notes() {
                    n.flush_geometry();
                }
                let _ = app.store.checkpoint();
            }
            gtk::main_quit();
            glib::ControlFlow::Break
        });
    }
    if flag("--settings") {
        show_settings(&app);
    }
    gtk::main();
    for n in app.notes() {
        n.flush_geometry();
    }
    if let Some(tray) = app.tray.borrow_mut().take() {
        tray.shutdown().wait();
    }
    APP_STATE.with(|a| a.borrow_mut().take());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_paper_ink_and_background() {
        let icon = icon_rgba(32);
        let pixel = |x: usize, y: usize| &icon[(y * 32 + x) * 4..][..4];
        assert_eq!(pixel(0, 0), [0x30, 0x30, 0x30, 255]);
        assert_eq!(pixel(5, 5), [0xe9, 0xcb, 0x48, 255]);
        assert_eq!(pixel(10, 11), [0x40, 0x4c, 0x50, 255]);
        assert_eq!(icon_rgba(16).len(), 16 * 16 * 4);
    }

    #[test]
    fn desktop_entry_quotes_paths() {
        let entry = desktop_entry(Path::new("/home/a b/$x\"y/simplenotes"));
        assert!(entry.contains("Exec=\"/home/a b/\\\\$x\\\\\"y/simplenotes\" --autostart\n"));
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
    }

    #[test]
    fn data_directory_prefers_argument() {
        let args = ["simplenotes", "--data-dir", "/tmp/x"].map(std::ffi::OsString::from);
        assert_eq!(data_directory(&args).unwrap(), PathBuf::from("/tmp/x"));
        let args = ["simplenotes", "--data-dir"].map(std::ffi::OsString::from);
        assert!(data_directory(&args).is_err());
    }

    #[test]
    fn stylesheet_scales() {
        assert!(css(100).contains("border-radius: 14px"));
        assert!(css(200).contains("border-radius: 28px"));
        assert!(css(100).contains("font-size: 10.5pt"));
    }
}
