use crate::vault::{Key as NoteKey, Link, Vault, is_fence, link_at, links_in, parse_links, preview_markdown};
use crate::{App, Ask, AskKind, Menu, Palette, graph};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Id, Key, Margin, Modifiers, Pos2, RichText,
    ScrollArea, Sense, Shadow, Stroke, TextEdit, Ui, text::LayoutJob, vec2,
};
use std::sync::Arc;

// Breeze Mint Dark, the Windows Terminal scheme.
const BG: Color32 = Color32::from_rgb(0x1B, 0x24, 0x20);
const FG: Color32 = Color32::from_rgb(0xDC, 0xEF, 0xE3);
const ACCENT: Color32 = Color32::from_rgb(0xA8, 0xDB, 0xB5);
const SEL: Color32 = Color32::from_rgb(0x3A, 0x5A, 0x48);
const BLACK: Color32 = Color32::from_rgb(0x2A, 0x36, 0x30);
const RED: Color32 = Color32::from_rgb(0xF2, 0xA7, 0xA3);
const YELLOW: Color32 = Color32::from_rgb(0xEB, 0xD9, 0xA0);
const DIM: Color32 = Color32::from_rgb(0x5F, 0x7A, 0x6D);
const WHITE: Color32 = Color32::from_rgb(0xF3, 0xFA, 0xF5);
const BG_ALPHA: u8 = 179; // 70%, like the terminal's acrylic opacity
/// Per folder, home folder first (the accent).
const FOLDER: [Color32; 6] = [
    ACCENT,
    Color32::from_rgb(0xA7, 0xC7, 0xE7), // blue
    Color32::from_rgb(0xD3, 0xB8, 0xE6), // purple
    YELLOW,
    Color32::from_rgb(0xA6, 0xDC, 0xD5), // cyan
    RED,
];

fn folder_color(f: usize) -> Color32 {
    FOLDER[f % FOLDER.len()]
}

const EDITOR: &str = "editor";
const PALETTE: &str = "palette-input";
const ASK: &str = "ask-input";

pub fn clear_color(opaque: bool) -> [f32; 4] {
    let a = if opaque { 255 } else { BG_ALPHA };
    Color32::from_rgba_unmultiplied(BG.r(), BG.g(), BG.b(), a).to_normalized_gamma_f32()
}

pub fn own_hwnd(cc: &eframe::CreationContext) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Dark title bar plus Win11 acrylic. False if acrylic isn't available.
pub fn acrylic(hwnd: isize) -> bool {
    use windows_sys::Win32::Graphics::Dwm::*;
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    let set = |attr: DWMWINDOWATTRIBUTE, v: u32| unsafe {
        DwmSetWindowAttribute(hwnd, attr as u32, (&raw const v).cast(), 4) >= 0
    };
    let colorref = |c: Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_CAPTION_COLOR, colorref(BG));
    set(DWMWA_TEXT_COLOR, colorref(FG));
    set(DWMWA_BORDER_COLOR, colorref(DIM));
    set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW as u32)
}

/// Svg files go through `plain_svg` on their way to the renderer.
#[derive(Default)]
struct SvgFiles(std::sync::Mutex<std::collections::HashMap<String, Arc<[u8]>>>);

impl egui::load::BytesLoader for SvgFiles {
    fn id(&self) -> &str {
        "notes::SvgFiles"
    }

    fn load(&self, _: &egui::Context, uri: &str) -> egui::load::BytesLoadResult {
        use egui::load::{Bytes, BytesPoll, LoadError};
        let Some(path) = uri.strip_prefix("file:///").filter(|_| egui::load::has_extension(uri, "svg")) else {
            return Err(LoadError::NotSupported); // the stock file loader takes it
        };
        let mut cache = self.0.lock().unwrap();
        let bytes = match cache.get(uri) {
            Some(b) => b.clone(),
            None => {
                // TODO: only %20 is decoded, other escapes in a path are not
                let raw = std::fs::read(path.replace("%20", " ")).map_err(|e| LoadError::Loading(e.to_string()))?;
                let b: Arc<[u8]> = crate::vault::plain_svg(&String::from_utf8_lossy(&raw)).into_bytes().into();
                cache.insert(uri.to_string(), b.clone());
                b
            }
        };
        Ok(BytesPoll::Ready { size: None, bytes: Bytes::Shared(bytes), mime: Some("image/svg+xml".into()) })
    }

    fn forget(&self, uri: &str) {
        self.0.lock().unwrap().remove(uri);
    }

    fn forget_all(&self) {
        self.0.lock().unwrap().clear();
    }

    fn byte_size(&self) -> usize {
        self.0.lock().unwrap().values().map(|b| b.len()).sum()
    }
}

pub fn install_loaders(ctx: &egui::Context) {
    egui_extras::install_image_loaders(ctx);
    ctx.add_bytes_loader(Arc::new(SvgFiles::default())); // added last, asked first
}

pub fn setup(ctx: &egui::Context) {
    install_loaders(ctx);
    let mut fonts = egui::FontDefinitions::empty();
    let jbm = egui::FontData::from_static(include_bytes!("../assets/JetBrainsMonoNerdFont-Regular.ttf"));
    fonts.font_data.insert("jbm".into(), Arc::new(jbm));
    fonts.families.insert(FontFamily::Proportional, vec!["jbm".into()]);
    fonts.families.insert(FontFamily::Monospace, vec!["jbm".into()]);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles = [(Small, 11.0), (Body, 14.0), (Button, 14.0), (Monospace, 14.0), (Heading, 24.0)]
            .map(|(t, size)| (t, FontId::monospace(size)))
            .into();
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.weak_text_color = Some(DIM);
        v.hyperlink_color = ACCENT;
        v.faint_bg_color = BLACK;
        v.extreme_bg_color = BLACK;
        v.text_edit_bg_color = None;
        v.code_bg_color = BLACK;
        v.warn_fg_color = YELLOW;
        v.error_fg_color = RED;
        v.window_fill = BG;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_stroke = Stroke::new(1.0, DIM);
        v.window_shadow = Shadow::NONE;
        v.popup_shadow = Shadow::NONE;
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.selection.bg_fill = SEL;
        v.selection.stroke = Stroke::new(1.0, WHITE);
        v.text_cursor.stroke = Stroke::new(2.0, ACCENT);
        v.text_cursor.blink = false; // blinking repaints forever
        let w = &mut v.widgets;
        // egui's "strong" text uses active's fg, so headings, bold and bullets get the accent
        for (wv, bg, line, fg) in [
            (&mut w.noninteractive, BLACK, BLACK, FG),
            (&mut w.inactive, BLACK, DIM, FG),
            (&mut w.hovered, SEL, ACCENT, WHITE),
            (&mut w.active, SEL, ACCENT, ACCENT),
            (&mut w.open, SEL, ACCENT, FG),
        ] {
            wv.bg_fill = bg;
            wv.weak_bg_fill = bg;
            wv.bg_stroke = Stroke::new(1.0, line);
            wv.fg_stroke = Stroke::new(1.0, fg);
            wv.corner_radius = CornerRadius::same(4);
            wv.expansion = 0.0;
        }
    });
}

fn ghost(v: &Vault, from: &NoteKey, link: &Link) -> bool {
    v.resolve(from, link).and_then(|k| v.find(&k)).is_none_or(|i| v.notes[i].ghost())
}

impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.keys(&ctx);
        // the idle sway rests while the window is in the background
        if self.layout.moving() || self.forces.drift > 0.0 && self.focused {
            self.layout.step();
            ctx.request_repaint();
        }

        egui::Panel::bottom("status")
            .frame(Frame::NONE.fill(BLACK.gamma_multiply(0.5)).inner_margin(Margin::symmetric(12, 4)))
            .show_separator_line(false)
            .show(ui, |ui| self.status(ui));
        if !self.full_graph {
            let w = ui.available_width();
            egui::Panel::left("note")
                .frame(Frame::NONE.inner_margin(Margin { left: 18, right: 14, top: 12, bottom: 8 }))
                .default_size(w * 0.5)
                .size_range(240.0..=(w - 160.0).max(240.0))
                .show(ui, |ui| self.note_pane(ui));
        }
        egui::CentralPanel::no_frame().show(ui, |ui| self.graph(ui));
        self.palette(&ctx);
        self.ask(&ctx);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // Ctrl+C like Windows Terminal: copies a text selection, otherwise quits.
        let selected = |id: Id| {
            ctx.memory(|m| m.has_focus(id))
                && TextEdit::load_state(ctx, id)
                    .and_then(|s| s.cursor.char_range())
                    .is_some_and(|r| r.primary.index != r.secondary.index)
        };
        let copies = if self.ask.is_some() {
            selected(Id::unique(ASK))
        } else if self.palette.is_some() {
            selected(Id::unique(PALETTE))
        } else {
            !self.preview && !self.full_graph && selected(Id::unique(EDITOR))
        };
        let quit = !copies
            && ctx.input_mut(|i| {
                let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
                i.events.retain(|e| !matches!(e, egui::Event::Copy));
                copy
            });
        if quit {
            self.save();
            crate::swap::restore();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.ask.is_some() {
            return;
        }
        let (preview, find, new, graph, back, follow) = ctx.input_mut(|i| {
            let preview = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
            if preview {
                i.events.retain(|e| !matches!(e, egui::Event::Paste(_))); // Ctrl+Shift+V is not a paste here
            }
            let find = i.consume_key(Modifiers::COMMAND, Key::P);
            let new = i.consume_key(Modifiers::COMMAND, Key::N);
            let graph = i.consume_key(Modifiers::COMMAND, Key::G);
            let back = i.consume_key(Modifiers::ALT, Key::ArrowLeft);
            let follow = i.consume_key(Modifiers::COMMAND, Key::Enter);
            (preview, find, new, graph, back, follow)
        });
        if find || new {
            self.palette = Some(Palette { new, input: String::new(), sel: 0 });
        }
        if self.palette.is_some() {
            return;
        }
        if preview {
            self.preview = !self.preview;
            self.focus_editor = !self.preview;
        }
        if graph {
            self.full_graph = !self.full_graph;
        }
        // plain r only when nothing is being typed in, ctrl+r always
        let plain_r = !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::R));
        if plain_r || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::R)) {
            self.refresh();
        }
        if back {
            self.back();
        }
        if follow && !self.preview && !self.full_graph {
            let cursor = egui::TextEdit::load_state(ctx, Id::unique(EDITOR))
                .and_then(|s| s.cursor.char_range())
                .map(|r| r.primary.index.0);
            if let Some(l) = cursor.and_then(|c| link_at(&self.buf, c)) {
                self.follow_link(&l);
            }
        }
    }

    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let small = |s: String, c: Color32| RichText::new(s).small().color(c);
            if let Some(e) = &self.save_err {
                ui.label(small(e.clone(), RED));
            } else if !self.msg.is_empty() {
                ui.label(small(self.msg.clone(), YELLOW));
            } else {
                let label = &self.vault.folders[self.key.0].label;
                let state = if self.fmt.readonly {
                    "  (read-only: not valid UTF-8)"
                } else if self.path.is_none() {
                    "  (no file)"
                } else if self.is_ghost() {
                    "  (created when you type)"
                } else {
                    ""
                };
                ui.label(small(format!("{label}/{}{state}", self.key.1), folder_color(self.key.0)));
                let (out, inn) = self.cur().map_or((0, 0), |i| {
                    let n = &self.vault.notes[i];
                    (n.links.len(), n.backlinks.len())
                });
                let real = self.vault.notes.iter().filter(|n| !n.ghost()).count();
                ui.label(small(format!("{real} notes · {out} out · {inn} in"), DIM));
            }
            if !self.warn.is_empty() {
                let names: Vec<_> = self.warn.lines().map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p)).collect();
                let text = format!("folders.txt, not found: {}", names.join(", "));
                ui.label(small(text, YELLOW)).on_hover_text(&self.warn);
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let hints = "ctrl+p find  ctrl+n new  ctrl+shift+v preview  ctrl+enter follow  alt+← back  ctrl+g graph  r refresh graph  ctrl+c quit";
                ui.label(small(hints.into(), DIM));
            });
        });
    }

    fn note_pane(&mut self, ui: &mut Ui) {
        let ghost_note = self.is_ghost();
        ui.horizontal(|ui| {
            let title = RichText::new(self.name()).size(20.0).color(if ghost_note { DIM } else { ACCENT });
            ui.label(title);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let mode = if self.preview { "preview" } else { "source" };
                ui.label(RichText::new(mode).small().color(DIM));
            });
        });
        ui.add_space(6.0);

        let mut open: Option<NoteKey> = None;
        let back: Vec<(String, NoteKey)> = self
            .cur()
            .map(|i| self.vault.notes[i].backlinks.iter().map(|&b| (self.vault.notes[b].name.clone(), self.vault.notes[b].key())).collect())
            .unwrap_or_default();
        egui::Panel::bottom("backlinks")
            .frame(Frame::NONE.inner_margin(Margin { top: 8, ..Margin::ZERO }))
            .resizable(false)
            .show(ui, |ui| {
                ui.label(RichText::new(format!("Linked from · {}", back.len())).small().color(DIM));
                if back.is_empty() {
                    ui.label(RichText::new("nothing links here yet").color(DIM));
                }
                ScrollArea::vertical().id_salt("backlinks").max_height(96.0).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (name, key) in &back {
                            if ui.link(name).on_hover_text(&key.1).clicked() {
                                open = Some(key.clone());
                            }
                        }
                    });
                });
            });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.preview {
                self.preview_view(ui, &mut open);
            } else {
                self.source_view(ui, &mut open);
            }
        });
        if let Some(key) = open {
            self.go(key, true);
        }
    }

    fn source_view(&mut self, ui: &mut Ui, open: &mut Option<NoteKey>) {
        let id = Id::unique(EDITOR);
        if std::mem::take(&mut self.focus_editor) {
            ui.memory_mut(|m| m.request_focus(id));
            // fresh note: cursor after the heading; existing note: at the top
            let at = if self.is_ghost() { self.buf.chars().count() } else { 0 };
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
            state.store(ui.ctx(), id);
        }
        let editable = self.path.is_some();
        let (vault, key, buf) = (&self.vault, &self.key, &mut self.buf);
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = highlight(text.as_str(), vault, key);
            job.wrap.max_width = wrap;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let out = ScrollArea::vertical()
            .id_salt("source")
            .auto_shrink(false)
            .show(ui, |ui| {
                TextEdit::multiline(buf)
                    .id(id)
                    .code_editor()
                    .frame(Frame::NONE)
                    .background_color(Color32::TRANSPARENT)
                    .desired_width(f32::INFINITY)
                    .min_size(ui.available_size())
                    .interactive(editable)
                    .layouter(&mut layouter)
                    .show(ui)
            })
            .inner;
        if out.response.response.clicked() && ui.input(|i| i.modifiers.command) {
            *open = out.cursor_range.and_then(|r| link_at(buf, r.primary.index.0)).and_then(|l| vault.resolve(key, &l));
        }
    }

    fn preview_view(&mut self, ui: &mut Ui, open: &mut Option<NoteKey>) {
        let (vault, key) = (&self.vault, &self.key);
        let md = preview_markdown(&self.buf, |l| ghost(vault, key, l));
        let targets = parse_links(&self.buf);
        self.md_cache.link_hooks_clear();
        for k in 0..targets.len() {
            self.md_cache.add_link_hook(format!("note:{k}"));
        }
        ScrollArea::vertical().id_salt("preview").auto_shrink(false).show(ui, |ui| {
            // pictures are looked up next to the note
            let dir = self.path.as_deref().and_then(|p| p.parent()).map_or(String::new(), |d| format!("{}/", d.display()));
            egui_commonmark::CommonMarkViewer::new()
                .default_implicit_uri_scheme(format!("file:///{dir}"))
                .show(ui, &mut self.md_cache, &md);
        });
        let clicked = (0..targets.len()).find(|k| self.md_cache.get_link_hook(&format!("note:{k}")) == Some(true));
        if let Some(k) = clicked {
            *open = self.vault.resolve(&self.key, &targets[k]);
        }
    }

    fn graph(&mut self, ui: &mut Ui) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let c = rect.center();
        // keep refitting, the tiling WM resizes us after the first frame
        let touched = resp.drag_started() || resp.hovered() && ui.input(|i| i.smooth_scroll_delta.y != 0.0 || i.zoom_delta() != 1.0);
        self.fit &= !touched && !self.follow;
        if self.fit {
            let l = &self.layout;
            let ext = |d: usize, s: f32| l.centre.iter().zip(&l.half).filter(|(_, h)| h[0] > 0.0).map(|(p, h)| p[d] + s * h[d]).collect::<Vec<_>>();
            let (x0, x1, y0, y1) = (ext(0, -1.0), ext(0, 1.0), ext(1, -1.0), ext(1, 1.0));
            let min = |v: Vec<f32>| v.into_iter().fold(f32::INFINITY, f32::min);
            let max = |v: Vec<f32>| v.into_iter().fold(f32::NEG_INFINITY, f32::max);
            let (x0, x1, y0, y1) = (min(x0), max(x1), min(y0) - 30.0, max(y1)); // room for the folder labels
            if x0.is_finite() {
                self.zoom = (rect.width() / (x1 - x0)).min(rect.height() / (y1 - y0)).clamp(0.08, 1.0);
                self.cam = vec2(x0 + x1, y0 + y1) / 2.0;
            }
        }
        let (v, l) = (&self.vault, &mut self.layout);
        let deg = l.deg.clone();
        let radius = |i: usize| if v.notes[i].ghost() { 3.0 } else { 4.0 + 2.0 * (deg[i] as f32).sqrt() };

        // zoom around the cursor
        let pointer = resp.hover_pos();
        if let Some(m) = pointer {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = (scroll / 300.0).exp() * pinch;
            if f != 1.0 {
                let before = self.cam + (m - c) / self.zoom;
                self.zoom = (self.zoom * f).clamp(0.08, 6.0);
                self.cam = before - (m - c) / self.zoom;
            }
        }
        let (cam, zoom) = (self.cam, self.zoom);
        let screen = |p: [f32; 2]| c + (vec2(p[0], p[1]) - cam) * zoom;
        let world = |s: Pos2| cam + (s - c) / zoom;

        let hovered = match self.drag {
            Some(Some(i)) => Some(i),
            Some(None) => None,
            None => pointer.and_then(|m| {
                (0..l.pos.len())
                    .map(|i| (screen(l.pos[i]).distance(m), i))
                    .filter(|&(d, i)| d <= radius(i) * zoom + 4.0)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, i)| i)
            }),
        };
        if hovered.is_some() {
            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let mut open = None;
        if resp.drag_started() {
            // left drags a note around (springy), right picks it up to drop it on a folder
            let carry = resp.drag_started_by(egui::PointerButton::Secondary);
            self.drag = Some(hovered.filter(|_| carry || resp.drag_started_by(egui::PointerButton::Primary)));
            self.carry = hovered.filter(|_| carry).map(|i| l.pos[i]);
            l.fixed = self.drag.flatten().filter(|_| !carry);
        }
        if resp.dragged() {
            match self.drag {
                Some(Some(i)) => {
                    if let Some(p) = resp.interact_pointer_pos() {
                        let w = world(p);
                        l.pos[i] = [w.x, w.y];
                        if self.carry.is_none() {
                            l.reheat(0.3);
                        }
                    }
                }
                _ => {
                    self.cam -= resp.drag_delta() / zoom;
                    self.follow = false;
                }
            }
        }
        let mut dropped = None;
        if resp.drag_stopped() {
            if let (Some(Some(i)), Some(home)) = (self.drag, self.carry.take()) {
                // back home first, so the bubbles are the ones it was dropped on
                if let Some(p) = resp.interact_pointer_pos().or(pointer) {
                    let w = world(p);
                    dropped = Some((i, [w.x, w.y]));
                }
                l.pos[i] = home;
            }
            self.drag = None;
            l.fixed = None;
        }
        if resp.clicked()
            && let Some(i) = hovered
        {
            open = Some(v.notes[i].key());
        }
        // folder under a graph spot, the nearest web outside every bubble
        let spot = |p: [f32; 2]| match l.dir_at(p) {
            Some(d) => (l.dirs[d].web, l.path(d)),
            None => (l.nearest_web(p), String::new()),
        };
        let click = resp.interact_pointer_pos().or(pointer).map(|p| {
            let w = world(p);
            [w.x, w.y]
        });
        let mut ask = None;
        if let Some(at) = click {
            if resp.secondary_clicked() {
                let (web, dir) = spot(at);
                self.menu = Some(Menu { note: hovered.map(|i| v.notes[i].key()), web, dir, at });
            }
            if resp.double_clicked() && hovered.is_none() {
                ask = Some(Ask { kind: AskKind::NewNote, key: spot(at), input: String::new(), at });
            }
        }
        // dropped on another folder of its own web: ask before moving the file
        if let Some((i, at)) = dropped
            && !v.notes[i].ghost()
            && let Some(d) = l.dir_at(at)
            && d != l.dir[i]
            && l.dirs[d].web == l.group[i]
        {
            ask = Some(Ask { kind: AskKind::Drop, key: v.notes[i].key(), input: l.path(d), at });
        }

        let cur = v.find(&self.key);
        if self.follow {
            match cur {
                Some(i) => {
                    let d = vec2(l.pos[i][0], l.pos[i][1]) - self.cam;
                    let dt = ui.input(|i| i.stable_dt).min(0.05);
                    self.cam += d * (1.0 - (-dt * 7.0).exp());
                    if d.length() * zoom < 0.5 && !l.moving() {
                        self.follow = false;
                    } else {
                        ui.ctx().request_repaint();
                    }
                }
                None => self.follow = false,
            }
        }
        let (cam, zoom) = (self.cam, self.zoom);
        let screen = |p: [f32; 2]| c + (vec2(p[0], p[1]) - cam) * zoom;

        let near = |i: usize| {
            hovered.is_none_or(|h| h == i || v.notes[h].links.contains(&i) || v.notes[h].backlinks.contains(&i))
        };
        let tint = |i: usize| folder_color(l.group[i]);
        // bubbles under everything, nested ones stack darker
        let mut dir_labels = vec![];
        for (d, h) in l.hulls().iter().enumerate().filter(|(_, h)| !h.is_empty()) {
            let dir = &l.dirs[d];
            let pts: Vec<Pos2> = graph::bubble(h, dir.pad).into_iter().map(screen).collect();
            let bb = egui::Rect::from_points(&pts);
            if !bb.intersects(rect) {
                continue;
            }
            let col = folder_color(dir.web);
            let y = |a: &&Pos2, b: &&Pos2| a.y.total_cmp(&b.y);
            let (top, bottom) = (*pts.iter().min_by(y).unwrap(), *pts.iter().max_by(y).unwrap());
            painter.add(egui::Shape::convex_polygon(pts, col.gamma_multiply(0.045), Stroke::new(1.0, col.gamma_multiply(0.22))));
            if bb.width() > 36.0 {
                dir_labels.push((d, top, bottom));
            }
        }
        for &(a, b) in &l.edges {
            let (pa, pb) = (screen(l.pos[a]), screen(l.pos[b]));
            if !egui::Rect::from_two_pos(pa, pb).intersects(rect) {
                continue; // off screen
            }
            let lit = hovered.is_some_and(|h| a == h || b == h);
            let (w, col) = match (lit, hovered.is_some()) {
                (true, _) => (1.5, tint(a).gamma_multiply(0.9)),
                (false, true) => (1.0, FG.gamma_multiply(0.05)),
                (false, false) => (1.0, tint(a).gamma_multiply(0.25)),
            };
            painter.line_segment([pa, pb], Stroke::new(w, col));
        }
        let label_fade = ((zoom - 0.4) / 0.4).clamp(0.0, 1.0);
        let font = FontId::monospace(11.0);
        let shown = rect.expand(120.0); // labels stick out past the node
        for i in 0..l.pos.len() {
            let s = screen(l.pos[i]);
            if !shown.contains(s) {
                continue;
            }
            let r = (radius(i) * zoom).max(1.5);
            let fade = if near(i) { 1.0 } else { 0.15 };
            let is_cur = cur == Some(i);
            let ghost = v.notes[i].ghost();
            if ghost {
                painter.circle_stroke(s, r, Stroke::new(1.0, tint(i).gamma_multiply(0.5 * fade)));
            } else {
                let fill = if hovered == Some(i) { WHITE } else { tint(i) };
                painter.circle_filled(s, r, fill.gamma_multiply(fade));
            }
            if is_cur {
                painter.circle_stroke(s, r + 4.0, Stroke::new(1.5, WHITE));
            }
            let alpha = if is_cur || (hovered.is_some() && near(i)) { 1.0 } else { label_fade * fade };
            if alpha > 0.02 {
                let col = if is_cur { WHITE } else if ghost { DIM } else { FG.gamma_multiply(0.85) };
                painter.text(s + vec2(0.0, r + 3.0), Align2::CENTER_TOP, &v.notes[i].name, font.clone(), col.gamma_multiply(alpha));
            }
        }
        // fixed size so they read zoomed out. webs above their bubble, dirs inner first
        dir_labels.sort_by_key(|&(d, ..)| (l.dirs[d].parent.is_some(), usize::MAX - d));
        let mut taken: Vec<egui::Rect> = vec![];
        for (d, top, bottom) in dir_labels {
            let dir = &l.dirs[d];
            let (text, size, col, spots) = match dir.parent {
                None => (v.folders[dir.web].label.clone(), 16.0, folder_color(dir.web), vec![(top - vec2(0.0, 2.0), Align2::CENTER_BOTTOM)]),
                Some(_) => {
                    let spots = vec![
                        (top, Align2::CENTER_CENTER),
                        (top + vec2(0.0, 8.0), Align2::CENTER_TOP),
                        (bottom - vec2(0.0, 3.0), Align2::CENTER_BOTTOM),
                    ];
                    (dir.name.clone(), 12.0, folder_color(dir.web).gamma_multiply(0.75), spots)
                }
            };
            let galley = painter.layout_no_wrap(text, FontId::monospace(size), col);
            let free = spots.into_iter().map(|(at, align)| align.anchor_size(at, galley.size())).find(|r| !taken.iter().any(|t| t.expand(2.0).intersects(*r)));
            if let Some(r) = free {
                taken.push(r);
                if dir.parent.is_some() {
                    painter.rect_filled(r.expand2(vec2(4.0, 1.0)), 4, BG.gamma_multiply(0.8)); // cuts the outline it sits on
                }
                painter.galley(r.min, galley, col);
            }
        }
        let real = v.notes.iter().filter(|n| !n.ghost()).count();
        let head = format!("graph · {real} notes · {} links", l.edges.len());
        painter.text(rect.left_top() + vec2(12.0, 10.0), Align2::LEFT_TOP, head, FontId::monospace(11.0), DIM);

        // the forces, like Foam's graph settings
        let mut f = self.forces;
        egui::Area::new(Id::unique("forces")).pivot(Align2::RIGHT_TOP).fixed_pos(rect.right_top() + vec2(-10.0, 8.0)).show(ui.ctx(), |ui| {
            Frame::new().fill(BG.gamma_multiply(0.85)).corner_radius(6).inner_margin(8).show(ui, |ui| {
                ui.collapsing(RichText::new("forces").small().color(DIM), |ui| {
                    ui.spacing_mut().slider_width = 130.0;
                    ui.add(egui::Slider::new(&mut f.link, 20.0..=200.0).text("link distance"));
                    ui.add(egui::Slider::new(&mut f.repel, 40.0..=600.0).text("repel"));
                    ui.add(egui::Slider::new(&mut f.gravity, 0.01..=0.2).logarithmic(true).text("pull together"));
                    ui.add(egui::Slider::new(&mut f.drift, 0.0..=5.0).text("idle movement"));
                    if ui.small_button("reset").clicked() {
                        f = graph::Forces::default();
                    }
                });
            });
        });
        if f != self.forces {
            self.set_forces(f);
        }

        if let Some(key) = open {
            self.go(key, true);
        }
        if let Some(m) = &self.menu {
            let v = &self.vault;
            resp.context_menu(|ui| {
                let label = &v.folders[m.web].label;
                let place = if m.dir.is_empty() { label.clone() } else { format!("{label}/{}", m.dir) };
                let dim = |s: String| RichText::new(s).small().color(DIM);
                let mut item = |ui: &mut Ui, text: &str, kind: AskKind, key: NoteKey, input: String| {
                    if ui.button(text).clicked() {
                        ask = Some(Ask { kind, key, input, at: m.at });
                        ui.close();
                    }
                };
                match &m.note {
                    Some(k) if v.find(k).is_some_and(|i| !v.notes[i].ghost()) => {
                        let (dir, file) = k.1.rsplit_once('/').unwrap_or(("", &k.1));
                        ui.label(dim(k.1.clone()));
                        item(ui, "rename", AskKind::Rename, k.clone(), file.strip_suffix(".md").unwrap_or(file).to_string());
                        item(ui, "move to folder", AskKind::MoveTo, k.clone(), dir.to_string());
                        item(ui, "delete", AskKind::Delete, k.clone(), String::new());
                    }
                    Some(_) => {
                        ui.label(dim("no file yet, open it and type".into()));
                    }
                    None => {
                        ui.label(dim(place));
                        item(ui, "new note here", AskKind::NewNote, (m.web, m.dir.clone()), String::new());
                        item(ui, "new folder here", AskKind::NewFolder, (m.web, m.dir.clone()), String::new());
                    }
                }
            });
        }
        if ask.is_some() {
            self.ask = ask;
        }
    }

    /// Name prompt or yes/no for what the graph menu, a double click or a drop asked for.
    fn ask(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.ask.take() else { return };
        let (esc, enter) =
            ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Escape), i.consume_key(Modifiers::NONE, Key::Enter)));
        if enter {
            return self.answer(a);
        }
        let label = self.vault.folders[a.key.0].label.clone();
        let at = |p: &str| if p.is_empty() { label.clone() } else { format!("{label}/{p}") };
        let (title, typed) = match a.kind {
            AskKind::NewNote => (format!("new note in {}", at(&a.key.1)), true),
            AskKind::NewFolder => (format!("new folder in {} · starts with a note of the same name", at(&a.key.1)), true),
            AskKind::Rename => (format!("rename {} · links to it follow", at(&a.key.1)), true),
            AskKind::MoveTo => (format!("move {} to folder · empty = top of {label}", at(&a.key.1)), true),
            AskKind::Drop => (format!("move {} to {}?", at(&a.key.1), at(&a.input)), false),
            AskKind::Delete => (format!("delete {}? it goes to the recycle bin", at(&a.key.1)), false),
        };
        let frame = Frame::new().fill(BG).stroke(Stroke::new(1.0, ACCENT)).corner_radius(8).inner_margin(14);
        let modal = egui::Modal::new(Id::unique("ask")).frame(frame).backdrop_color(Color32::from_black_alpha(110)).show(ctx, |ui| {
            ui.set_width(520.0);
            if typed {
                ui.label(RichText::new(title).small().color(DIM));
                ui.add(TextEdit::singleline(&mut a.input).id(Id::unique(ASK)).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 6)))
                    .request_focus();
            } else {
                ui.label(RichText::new(title).color(FG));
                ui.label(RichText::new("enter: yes   esc: no").small().color(DIM));
            }
        });
        if !esc && !modal.should_close() {
            self.ask = Some(a);
        }
    }

    fn palette(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.palette.take() else { return };
        let (esc, up, down, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        let m = if p.new { vec![] } else { self.matches(&p.input) };
        if up {
            p.sel = p.sel.saturating_sub(1);
        }
        if down {
            p.sel = (p.sel + 1).min(m.len().saturating_sub(1));
        }
        if enter {
            return self.palette_enter(&p);
        }
        let mut clicked = None;
        let frame = Frame::new()
            .fill(BG)
            .stroke(Stroke::new(1.0, ACCENT))
            .corner_radius(8)
            .inner_margin(14);
        let modal = egui::Modal::new(Id::unique("palette"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(110))
            .show(ctx, |ui| {
                ui.set_width(520.0);
                let title = if p.new { "new note · empty name = timestamp" } else { "find note" };
                ui.label(RichText::new(title).small().color(DIM));
                let r = ui.add(
                    TextEdit::singleline(&mut p.input)
                        .id(Id::unique(PALETTE))
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 6))
                        .hint_text(RichText::new("name").color(DIM)),
                );
                r.request_focus();
                if r.changed() {
                    p.sel = 0;
                }
                if p.new {
                    return;
                }
                if m.is_empty() {
                    if !p.input.trim().is_empty() {
                        ui.label(RichText::new(format!("enter: create \"{}\"", p.input.trim())).color(DIM));
                    }
                    return;
                }
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (k, &i) in m.iter().enumerate() {
                        let n = &self.vault.notes[i];
                        let mut row = LayoutJob::default();
                        let fmt = |size: f32, c: Color32| egui::TextFormat::simple(FontId::monospace(size), c);
                        row.append(&n.name, 0.0, fmt(14.0, if n.ghost() { DIM } else { FG }));
                        row.append(&format!("{}/{}", self.vault.folders[n.folder].label, n.rel), 12.0, fmt(11.0, DIM));
                        let b = ui.add(egui::Button::selectable(k == p.sel, row).frame_when_inactive(false));
                        if k == p.sel && (up || down) {
                            b.scroll_to_me(None);
                        }
                        if b.clicked() {
                            clicked = Some(k);
                        }
                    }
                });
            });
        if let Some(k) = clicked {
            p.sel = k;
            return self.palette_enter(&p);
        }
        if !esc && !modal.should_close() {
            self.palette = Some(p);
        }
    }
}

/// Markdown highlighting for the editor.
fn highlight(text: &str, v: &Vault, from: &NoteKey) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = FontId::monospace(14.0);
    let mut add = |s: &str, c: Color32| job.append(s, 0.0, egui::TextFormat::simple(font.clone(), c));
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if is_fence(line) {
            fenced = !fenced;
            add(line, DIM);
            continue;
        }
        if fenced {
            add(line, YELLOW);
            continue;
        }
        let t = line.trim_start();
        let hashes = t.chars().take_while(|&c| c == '#').count();
        let heading = (1..=6).contains(&hashes) && t[hashes..].starts_with([' ', '\n', '\r']) || t.len() == hashes && hashes > 0;
        let base = if heading { ACCENT } else { FG };
        let mut last = 0;
        for (link, _, r) in links_in(line) {
            add(&line[last..r.start], base);
            add(&line[r.clone()], if ghost(v, from, &link) { DIM } else { ACCENT });
            last = r.end;
        }
        add(&line[last..], base);
    }
    job
}
