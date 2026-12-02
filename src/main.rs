#![windows_subsystem = "windows"]

mod graph;
mod swap;
mod ui;
mod vault;

use eframe::egui;
use graph::{Forces, Layout};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use vault::{Folder, Format, Key, Link, Vault};

pub struct Palette {
    pub new: bool,
    pub input: String,
    pub sel: usize,
}

pub enum AskKind {
    NewNote,
    NewFolder,
    Rename,
    MoveTo,
    /// Right-dragged onto another folder, `input` is that folder.
    Drop,
    Delete,
}

/// A question from the graph. `key` is the note, or (web, directory) for the two new ones.
pub struct Ask {
    pub kind: AskKind,
    pub key: Key,
    pub input: String,
    /// Graph spot a new note lands on.
    pub at: [f32; 2],
}

/// What was under the pointer on a right click.
pub struct Menu {
    pub note: Option<Key>,
    pub web: usize,
    pub dir: String,
    pub at: [f32; 2],
}

fn same(a: &Key, b: &Key) -> bool {
    a.0 == b.0 && a.1.to_lowercase() == b.1.to_lowercase()
}

pub struct App {
    pub vault: Vault,
    pub layout: Layout,
    pub forces: Forces,
    /// May have no file yet (ghost or fresh name).
    pub key: Key,
    /// None when the name can't be a file or the file is read-only.
    pub path: Option<PathBuf>,
    pub buf: String,
    /// For a note without a file this is the template, so nothing is written until you type.
    pub saved: String,
    pub fmt: Format,
    history: Vec<Key>,
    pub preview: bool,
    pub full_graph: bool,
    pub palette: Option<Palette>,
    pub ask: Option<Ask>,
    pub menu: Option<Menu>,
    pub msg: String,
    /// folders.txt paths that don't exist, shown all session.
    pub warn: String,
    pub save_err: Option<String>,
    rescan_at: Option<Instant>,
    focused: bool,
    pub focus_editor: bool,
    pub md_cache: egui_commonmark::CommonMarkCache,
    pub cam: egui::Vec2,
    pub zoom: f32,
    pub follow: bool,
    /// Fit every folder until the user zooms, pans or opens a note.
    pub fit: bool,
    /// Some(Some(node)) drags a node, Some(None) pans.
    pub drag: Option<Option<usize>>,
    /// Where a note picked up with the right button came from.
    pub carry: Option<[f32; 2]>,
    pub opaque: bool,
    /// (our window, terminal), terminal gets hidden once our window is on screen.
    swap: Option<(isize, isize)>,
}

impl App {
    /// `home`: folder 0 is the user's own notes folder (created, with a welcome note, when empty).
    fn new(folders: Vec<Folder>, home: bool, warn: String, arg: Option<String>, opaque: bool) -> App {
        let mut vault = Vault::scan(folders, vec![]);
        if home && !vault.notes.iter().any(|n| n.folder == 0 && !n.ghost()) {
            let dir = &vault.folders[0].dir;
            if fs::create_dir_all(dir).and_then(|_| fs::write(dir.join("welcome.md"), vault::WELCOME)).is_ok() {
                vault = Vault::scan(std::mem::take(&mut vault.folders), vault.notes);
            }
        }
        let several = vault.folders.len() > 1;
        let mut app = App {
            layout: layout_for(&vault, Forces::default()),
            forces: Forces::default(),
            vault,
            key: (0, String::new()),
            path: None,
            buf: String::new(),
            saved: String::new(),
            fmt: Format::default(),
            history: vec![],
            preview: false,
            full_graph: false,
            palette: None,
            ask: None,
            menu: None,
            msg: String::new(),
            warn,
            save_err: None,
            rescan_at: None,
            focused: true,
            focus_editor: true,
            md_cache: Default::default(),
            cam: egui::Vec2::ZERO,
            zoom: 1.0,
            follow: true,
            fit: several,
            drag: None,
            carry: None,
            opaque,
            swap: None,
        };
        let newest = app.vault.notes.first().map_or((0, "welcome.md".to_string()), |n| n.key());
        match arg {
            Some(a) if vault::valid_name(&a) => {
                let k = app.vault.resolve(&(0, String::new()), &Link::Wiki(a)).unwrap_or(newest);
                app.go(k, false)
            }
            Some(a) => {
                app.go(newest, false);
                app.msg = format!("invalid note name: {a}");
            }
            None => app.go(newest, false),
        }
        app.follow &= !several; // several webs: start on the overview, not on one note
        app
    }

    pub fn cur(&self) -> Option<usize> {
        self.vault.find(&self.key)
    }

    pub fn is_ghost(&self) -> bool {
        self.cur().is_none_or(|i| self.vault.notes[i].ghost())
    }

    pub fn name(&self) -> String {
        Path::new(&self.key.1).file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    }

    pub fn follow_link(&mut self, link: &Link) {
        if let Some(k) = self.vault.resolve(&self.key, link) {
            self.go(k, true);
        }
    }

    /// A note without a file opens with a heading prefilled.
    pub fn go(&mut self, key: Key, remember: bool) {
        if self.buf != self.saved {
            self.msg = "the open note has unsaved changes (see the error), not leaving it".into();
            return;
        }
        let key = self.vault.find(&key).map_or(key, |i| self.vault.notes[i].key());
        if remember && !self.key.1.is_empty() && self.key != key {
            self.history.push(std::mem::replace(&mut self.key, key));
        } else {
            self.key = key;
        }
        self.msg.clear();
        self.load_buffer();
        self.follow = true;
        self.focus_editor = true;
    }

    fn load_buffer(&mut self) {
        let real = self.cur().filter(|&i| !self.vault.notes[i].ghost());
        let path = self.vault.path_for(&self.key);
        (self.buf, self.fmt) = match (real, &path) {
            (Some(i), _) => (self.vault.notes[i].text.clone(), self.vault.notes[i].fmt),
            // a file that was not scanned (gitignored, hidden): open it, never overwrite it with a template
            (None, Ok(p)) if p.is_file() => fs::read(p).map(|b| vault::decode(&b)).unwrap_or_else(|_| (String::new(), Format { readonly: true, ..Default::default() })),
            _ => (vault::template(&self.name()), Format::default()),
        };
        self.saved = self.buf.clone();
        self.path = match path {
            Ok(_) if self.fmt.readonly => None,
            Ok(p) => Some(p),
            Err(e) => {
                self.msg = e;
                None
            }
        };
    }

    /// Keeps graph positions. Reloads the open note only if it changed on disk and nothing is unsaved.
    pub fn rescan(&mut self) {
        self.rescan_at = None;
        let old = std::mem::take(&mut self.vault);
        let lkey = |n: &vault::Note| (n.folder, n.rel.to_lowercase());
        let old_index: HashMap<Key, usize> = old.notes.iter().enumerate().map(|(i, n)| (lkey(n), i)).collect();
        let v = Vault::scan(old.folders, old.notes);
        let mut layout = layout_for(&v, self.forces);
        layout.carry(&self.layout, |i| old_index.get(&lkey(&v.notes[i])).copied());
        self.vault = v;
        self.layout = layout;
        self.drag = None;
        if self.buf == self.saved {
            self.load_buffer();
        }
    }

    /// Saves whenever the buffer differs from the file. Errors stay up until a save works.
    pub fn save(&mut self) {
        if self.buf == self.saved {
            return;
        }
        let Some(p) = &self.path else { return };
        let res = p.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(p, vault::encode(&self.buf, self.fmt)));
        match res {
            Ok(()) => {
                self.saved = self.buf.clone();
                self.save_err = None;
                if self.is_ghost() {
                    self.rescan(); // first write: the note now exists, show it in the graph
                } else {
                    self.rescan_at = Some(Instant::now()); // refresh links once typing pauses
                }
            }
            Err(e) => self.save_err = Some(format!("NOT SAVED {}: {e}", p.display())),
        }
    }

    /// Re-reads the folders and lays the graph out from scratch.
    pub fn refresh(&mut self) {
        self.rescan();
        self.layout = layout_for(&self.vault, self.forces);
        self.fit = self.vault.folders.len() > 1;
        self.follow = !self.fit;
    }

    fn apply(&mut self, f: Forces) {
        let old = std::mem::replace(&mut self.forces, f);
        self.layout.f = f;
        if (old.link, old.repel, old.gravity) != (f.link, f.repel, f.gravity) {
            // the bubbles are sized for the forces, so pack them again and let the notes walk over
            let mut l = layout_for(&self.vault, f);
            l.carry(&self.layout, Some);
            l.reheat(0.5);
            self.layout = l;
        }
    }

    /// From the sliders: remembered for next time.
    pub fn set_forces(&mut self, f: Forces) {
        self.apply(f);
        if let Some(p) = forces_file() {
            let _ = p.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(p, f.line()));
        }
    }

    fn load_forces(&mut self) {
        if let Some(f) = forces_file().and_then(|p| fs::read_to_string(p).ok()).and_then(|s| Forces::parse(&s)) {
            self.apply(f);
        }
    }

    pub fn back(&mut self) {
        if let Some(k) = self.history.pop() {
            self.go(k, false);
        }
    }

    pub fn matches(&self, input: &str) -> Vec<usize> {
        let q = input.to_lowercase();
        (0..self.vault.notes.len())
            .filter(|&i| {
                let mut name = self.vault.notes[i].name.to_lowercase().chars().collect::<Vec<_>>().into_iter();
                q.chars().all(|c| name.any(|n| n == c))
            })
            .collect()
    }

    // Enter: open the match, or start a note with that name
    pub fn palette_enter(&mut self, p: &Palette) {
        let m = if p.new { vec![] } else { self.matches(&p.input) };
        if let Some(&i) = m.get(p.sel.min(m.len().saturating_sub(1))) {
            let k = self.vault.notes[i].key();
            return self.go(k, true);
        }
        let mut name = p.input.trim().to_string();
        if name.is_empty() {
            if !p.new {
                return;
            }
            name = timestamp();
        }
        if !vault::valid_name(&name) {
            self.msg = format!("invalid note name: {name}");
            return;
        }
        self.preview = false;
        // new notes go to folder 0: the home folder, or the one folder that was given
        if let Some(k) = self.vault.resolve(&(0, String::new()), &Link::Wiki(name)) {
            self.go(k, true);
        }
    }

    /// Enter in a graph question.
    pub fn answer(&mut self, a: Ask) {
        let input = a.input.trim().replace('\\', "/");
        let input = input.trim_matches('/');
        let name = input.strip_suffix(".md").unwrap_or(input);
        let under = |dir: &str, name: &str| if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") };
        let (dir, file) = a.key.1.rsplit_once('/').unwrap_or(("", &a.key.1));
        match a.kind {
            AskKind::NewNote | AskKind::NewFolder | AskKind::Rename if !vault::valid_name(name) => {
                self.msg = format!("invalid name: {name}");
            }
            AskKind::NewNote => self.create((a.key.0, under(&a.key.1, &format!("{name}.md"))), a.at),
            // a folder only shows in the graph once it holds a note, so it starts with one
            AskKind::NewFolder => self.create((a.key.0, under(&under(&a.key.1, name), &format!("{name}.md"))), a.at),
            AskKind::Rename => self.move_note(&a.key, under(dir, &format!("{name}.md")), None),
            AskKind::MoveTo => self.move_note(&a.key, under(input, file), None),
            AskKind::Drop => self.move_note(&a.key, under(input, file), Some(a.at)),
            AskKind::Delete => self.delete(&a.key),
        }
    }

    fn create(&mut self, key: Key, at: [f32; 2]) {
        self.save();
        match self.vault.path_for(&key) {
            Ok(p) if !p.exists() => {
                let name = p.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                if let Err(e) = p.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(&p, vault::template(&name))) {
                    self.msg = format!("could not create {}: {e}", key.1);
                    return;
                }
                self.rescan();
                if let Some(i) = self.vault.find(&key) {
                    self.layout.pos[i] = at;
                }
                self.layout.reheat(1.0); // the folders shift around, let everything settle again
            }
            Ok(_) => {} // already there: just open it
            Err(e) => {
                self.msg = e;
                return;
            }
        }
        self.preview = false;
        self.go(key, true);
    }

    /// `at`: where it was dropped, otherwise it keeps its spot.
    fn move_note(&mut self, key: &Key, to: String, at: Option<[f32; 2]>) {
        self.save();
        self.rescan(); // links are rewritten from the vault's text, it has to match the disk
        if self.buf != self.saved {
            self.msg = "the open note has unsaved changes (see the error), not moving anything".into();
            return;
        }
        let at = at.or_else(|| self.vault.find(key).map(|i| self.layout.pos[i]));
        let warn = match self.vault.move_note(key, &to) {
            Ok(w) => w,
            Err(e) => {
                self.msg = e;
                return;
            }
        };
        let new = (key.0, to);
        for h in self.history.iter_mut().filter(|h| same(h, key)) {
            *h = new.clone();
        }
        if same(&self.key, key) {
            self.key = new.clone();
        }
        self.rescan();
        if let (Some(i), Some(at)) = (self.vault.find(&new), at) {
            self.layout.pos[i] = at;
        }
        self.layout.reheat(1.0);
        self.msg = warn.unwrap_or_default();
    }

    fn delete(&mut self, key: &Key) {
        self.save();
        let Some(p) = self.vault.find(key).and_then(|i| self.vault.notes[i].path.clone()) else { return };
        if let Err(e) = vault::recycle(&p) {
            self.msg = e;
            return;
        }
        self.history.retain(|h| !same(h, key));
        let open = same(&self.key, key);
        self.rescan();
        self.layout.reheat(1.0);
        if open {
            let next = self.vault.notes.iter().find(|n| !n.ghost()).map_or((0, "welcome.md".to_string()), |n| n.key());
            self.go(next, false);
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        let f = ctx.input(|i| i.focused);
        if f && !self.focused {
            self.rescan(); // pick up edits made in other editors
            ctx.forget_all_images(); // and pictures that were redrawn
        }
        self.focused = f;
        if let Some(t) = self.rescan_at {
            let wait = Duration::from_secs(1).saturating_sub(t.elapsed());
            if wait.is_zero() {
                self.rescan();
            } else {
                ctx.request_repaint_after(wait);
            }
        }
    }
}

fn forces_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("notes").join("graph.txt"))
}

fn layout_for(v: &Vault, f: Forces) -> Layout {
    let mut edges: Vec<(usize, usize)> =
        v.notes.iter().enumerate().flat_map(|(i, n)| n.links.iter().map(move |&j| (i.min(j), i.max(j)))).collect();
    edges.sort_unstable();
    edges.dedup(); // one line per pair
    // a ghost sits in the directory its file would be created in
    let dir = |rel: &str| rel.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string());
    Layout::with(v.notes.iter().map(|n| (n.folder, dir(&n.rel))).collect(), edges, f)
}

fn timestamp() -> String {
    // SYSTEMTIME: year, month, weekday, day, hour, minute, second, ms
    unsafe extern "system" {
        fn GetLocalTime(t: *mut [u16; 8]);
    }
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t[0], t[1], t[3], t[4], t[5], t[6])
}

/// `notes <dir>` loads only that folder, otherwise home and what folders.txt lists.
fn folders(arg: Option<String>) -> (Vec<Folder>, bool, String, Option<String>) {
    if let Some(a) = &arg
        && Path::new(a).is_dir()
    {
        let dir = std::path::absolute(a).unwrap_or_else(|_| PathBuf::from(a));
        return (vec![Folder::new(None, dir)], false, String::new(), None);
    }
    let profile = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let home = std::env::var_os("NOTES_DIR").map(PathBuf::from).unwrap_or_else(|| profile.join("notes"));
    let text = fs::read_to_string(home.join("folders.txt")).unwrap_or_default();
    let (more, missing) = vault::parse_folders(&text, &home, &profile);
    let warn = missing.join("\n");
    let mut all = vec![Folder::new(None, std::path::absolute(&home).unwrap_or(home))];
    all.extend(more);
    (all, true, warn, arg)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some((own, term)) = self.swap {
            if swap::visible(own) {
                swap::hide(term);
                self.swap = None;
            } else {
                ctx.request_repaint();
            }
        }
        self.tick(&ctx);
        self.draw(ui);
        self.save();
        if ctx.input(|i| i.viewport().close_requested()) {
            swap::restore(); // X, Alt+F4 and Ctrl+C: terminal back before our window goes
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        ui::clear_color(self.opaque)
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save();
        swap::restore();
    }
}

fn main() -> eframe::Result {
    let (dirs, home, warn, arg) = folders(std::env::args().nth(1));
    swap::recover(); // a terminal hidden by a notes that was killed
    let terminal = swap::foreground_terminal(); // before our window exists and takes the foreground
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        swap::restore();
        prev(info)
    }));
    struct RestoreOnDrop;
    impl Drop for RestoreOnDrop {
        fn drop(&mut self) {
            swap::restore();
        }
    }
    let _restore = RestoreOnDrop;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("notes")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([480.0, 320.0])
            .with_transparent(true),
        ..Default::default()
    };
    eframe::run_native(
        "notes",
        options,
        Box::new(move |cc| {
            let own = ui::own_hwnd(cc);
            let opaque = !own.is_some_and(ui::acrylic);
            ui::setup(&cc.egui_ctx);
            let mut app = App::new(dirs, home, warn, arg, opaque);
            app.load_forces();
            if let (Some(own), Some(term)) = (own, terminal) {
                swap::take_place(own, term);
                app.swap = Some((own, term));
            }
            Ok(Box::new(app))
        }),
    )
}
