//! `gorilla-web-window`: the small window, for people. One bar for an address or words, back,
//! forward, reload, and the page as text with its links. It uses the same engine as `gorilla-web`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, TryRecvError};

use eframe::egui::{self, Key, RichText};
use web_core::{Block, Kind, Options, DEFAULT_PROVIDER, LINK_START};
use web_policy::{Failure, Status};
use web_view::{
    block, clean, failure_page, looks_like_address, open_outside, romanian, start, Action, Done, Page, Words,
};

const RESULTS: usize = 10;
/// Text wider than this is hard to read.
const WIDEST: f32 = 760.0;

const HELP: &[(Words, Words)] = &[
    (
        ("Scrie sus o adresă sau cuvinte de căutat, apoi apasă Enter.", "Type an address or words to search at the top, then press Enter."),
        ("", ""),
    ),
    (
        ("Click pe un link îl deschide. Click dreapta: salvare în Descărcări sau deschidere în browserul tău.", "A click opens a link. A right click saves it to Downloads or opens it in your usual browser."),
        ("", ""),
    ),
    (
        ("Alt și săgeată stânga sau dreapta: înapoi, înainte. F5: din nou. Ctrl+L: la bară. Ctrl și + sau -: mărime.", "Alt with left or right arrow: back, forward. F5: reload. Ctrl+L: to the bar. Ctrl with + or -: size."),
        ("", ""),
    ),
    (
        ("Imaginile se încarcă doar la cerere (click pe butonul fiecărei imagini). Motoarele de căutare întrebate văd cuvintele tale și adresa calculatorului.", "Pictures are loaded only on demand (click each picture's button). The search engines asked see your words and this computer's address."),
        ("", ""),
    ),
];

/// A part of a line: plain text, or the text of link number `n` (from 1).
#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Link(String, usize),
}

/// Splits a line at the marks of `web-extract`. Only a marked `[n]` with a known number is a link.
fn parts(line: &str, links: usize) -> Vec<Part> {
    let mut out = Vec::new();
    let plain = |text: &str, out: &mut Vec<Part>| {
        let text = clean(text);
        if !text.is_empty() {
            out.push(Part::Text(text));
        }
    };
    let mut pieces = line.split(LINK_START);
    plain(pieces.next().unwrap_or_default(), &mut out);
    for piece in pieces {
        let found = piece.match_indices('[').find_map(|(open, _)| {
            let close = open + piece[open..].find(']')?;
            let number: usize = piece[open + 1..close].parse().ok()?;
            (1..=links).contains(&number).then_some((open, close, number))
        });
        match found {
            Some((open, close, number)) => {
                out.push(Part::Link(clean(&piece[..open]), number));
                plain(&piece[close + 1..], &mut out);
            }
            None => plain(piece, &mut out),
        }
    }
    out
}

/// Decodes raw image bytes into an `egui::ColorImage`, downscaling oversized pictures to fit `WIDEST`.
fn decode_color_image(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("cannot decode picture: {e}"))?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("picture has zero dimensions".into());
    }
    let max_w = WIDEST as u32;
    let max_h = 1200u32;
    let img = if w > max_w || h > max_h {
        img.resize(max_w, max_h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

struct Shown {
    page: Page,
    /// Gives each page its own scroll position.
    serial: u64,
}

struct App {
    romanian: bool,
    options: Options,
    shown: Shown,
    back: Vec<Shown>,
    forward: Vec<Shown>,
    pages: u64,
    input: String,
    message: String,
    hovered: String,
    loading: Option<(Receiver<Result<Done, Failure>>, Action)>,
    focus_bar: bool,
    /// `--smoke`: leave once the first page is there, and say what it was.
    smoke: bool,
    frames: u64,
    /// Editable field values parallel to `shown.page.forms`.
    form_values: Vec<Vec<String>>,
    /// Decoded pictures cached by source URL for this session.
    loaded_images: HashMap<String, egui::TextureHandle>,
    /// Decode errors per image URL.
    image_errors: HashMap<String, String>,
}

impl App {
    fn new(romanian: bool, smoke: bool) -> App {
        let mut app = App {
            romanian,
            options: Options { links: true, mark_links: true, person: true, ..Options::default() },
            shown: Shown { page: Page { title: String::new(), address: String::new(), blocks: Vec::new(), links: Vec::new(), forms: Vec::new(), images: Vec::new(), top: 0, again: None }, serial: 0 },
            back: Vec::new(),
            forward: Vec::new(),
            pages: 0,
            input: String::new(),
            message: String::new(),
            hovered: String::new(),
            loading: None,
            focus_bar: true,
            smoke,
            frames: 0,
            form_values: Vec::new(),
            loaded_images: HashMap::new(),
            image_errors: HashMap::new(),
        };
        let blocks = HELP.iter().map(|(words, _)| block(Kind::Text, app.say(*words))).collect();
        app.shown.page = Page { title: "Gorilla.Web".into(), address: String::new(), blocks, links: Vec::new(), forms: Vec::new(), images: Vec::new(), top: 0, again: None };
        app
    }

    fn say(&self, words: Words) -> &'static str {
        if self.romanian { words.0 } else { words.1 }
    }

    /// What the bar's text asks for.
    fn typed(line: &str) -> Option<Action> {
        let line = line.trim();
        if line.is_empty() {
            None
        } else if let Some(words) = line.strip_prefix('?') {
            Some(Action::Search(words.trim().to_string()))
        } else if looks_like_address(line) {
            Some(Action::Fetch(if line.contains("://") { line.to_string() } else { format!("https://{line}") }))
        } else {
            Some(Action::Search(line.to_string()))
        }
    }

    fn act(&mut self, action: Action, context: &egui::Context) {
        let wake = context.clone();
        match start(action.clone(), DEFAULT_PROVIDER, RESULTS, &self.options, move || wake.request_repaint()) {
            Ok(receive) => {
                self.message.clear();
                self.loading = Some((receive, action));
            }
            Err(e) => self.message = e.to_string(),
        }
    }

    fn set_bar(&mut self) {
        self.input = match &self.shown.page.again {
            Some(Action::Search(words)) => words.clone(),
            _ => self.shown.page.address.clone(),
        };
    }

    fn sync_forms(&mut self) {
        self.form_values = self
            .shown
            .page
            .forms
            .iter()
            .map(|f| f.fields.iter().map(|fld| fld.value.clone()).collect())
            .collect();
    }

    fn show_page(&mut self, page: Page) {
        self.pages += 1;
        let before = std::mem::replace(&mut self.shown, Shown { page, serial: self.pages });
        self.back.push(before);
        self.forward.clear();
        self.set_bar();
        self.sync_forms();
    }

    fn travel(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        if let Some(page) = from.pop() {
            to.push(std::mem::replace(&mut self.shown, page));
            self.set_bar();
            self.sync_forms();
        }
    }

    /// Takes the answer of the loading thread, if there is one. True when one came.
    fn arrived(&mut self, context: &egui::Context) -> bool {
        let Some((receive, _)) = &self.loading else { return false };
        let result = match receive.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(Failure::new(Status::NetworkError, "the loading thread stopped")),
        };
        let action = self.loading.take().map(|l| l.1);
        match result {
            Ok(Done::Page(page)) => self.show_page(*page),
            Ok(Done::Saved(what)) => self.message = format!("{} {what}", self.say(("Salvat:", "Saved:"))),
            Ok(Done::Image { url, alt: _, bytes, content_type: _ }) => {
                match decode_color_image(&bytes) {
                    Ok(color) => {
                        let tex = context.load_texture(&url, color, egui::TextureOptions::LINEAR);
                        self.image_errors.remove(&url);
                        self.loaded_images.insert(url, tex);
                    }
                    Err(e) => {
                        self.image_errors.insert(url, e);
                    }
                }
            }
            Err(failure) => {
                let page = failure_page(&failure, action, self.romanian);
                self.show_page(page);
            }
        }
        true
    }

    fn keys(&mut self, context: &egui::Context) {
        let (back, forward, reload, bar, stop) = context.input(|i| {
            (
                i.modifiers.alt && i.key_pressed(Key::ArrowLeft) || i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.modifiers.alt && i.key_pressed(Key::ArrowRight) || i.pointer.button_pressed(egui::PointerButton::Extra2),
                i.key_pressed(Key::F5),
                i.modifiers.command && i.key_pressed(Key::L),
                i.key_pressed(Key::Escape),
            )
        });
        self.focus_bar |= bar;
        if stop && self.loading.take().is_some() {
            // The thread ends by itself, at the latest at the time limit; its answer is dropped.
            self.message = self.say(("Oprit.", "Stopped.")).into();
        }
        if self.loading.is_none() {
            if back {
                self.travel(true);
            } else if forward {
                self.travel(false);
            } else if let Some(action) = self.shown.page.again.clone().filter(|_| reload) {
                self.act(action, context);
            }
        }
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        let context = ui.ctx().clone();
        let idle = self.loading.is_none();
        ui.horizontal(|ui| {
            if ui.add_enabled(idle && !self.back.is_empty(), egui::Button::new(self.say(("Înapoi", "Back")))).clicked() {
                self.travel(true);
            }
            if ui.add_enabled(idle && !self.forward.is_empty(), egui::Button::new(self.say(("Înainte", "Forward")))).clicked() {
                self.travel(false);
            }
            let again = self.shown.page.again.clone();
            if idle {
                if ui.add_enabled(again.is_some(), egui::Button::new(self.say(("Din nou", "Reload")))).clicked() {
                    if let Some(action) = again {
                        self.act(action, &context);
                    }
                }
            } else if ui.button(self.say(("Stop", "Stop"))).clicked() {
                self.loading = None;
                self.message = self.say(("Oprit.", "Stopped.")).into();
            }
            let cookie_label = if self.options.cookies {
                self.say(("Cookie: DA", "Cookies: ON"))
            } else {
                self.say(("Cookie: NU", "Cookies: OFF"))
            };
            if ui.button(cookie_label).clicked() {
                self.options.cookies = !self.options.cookies;
                self.message = if self.options.cookies {
                    self.say(("Cookie-uri locale pornite (doar pe acest calculator).", "Local cookies enabled (this computer only).")).into()
                } else {
                    self.say(("Cookie-uri locale oprite.", "Local cookies disabled.")).into()
                };
            }
            if ui.button(self.say(("Șterge cookie", "Clear cookies"))).clicked() {
                self.message = match web_core::cookie_clear(None) {
                    Ok(n) => format!("{} {n}", self.say(("Cookie-uri șterse:", "Cookies erased:"))),
                    Err(e) => e.detail,
                };
            }
            let hint = self.say(("Adresă sau cuvinte de căutat", "Address or words to search"));
            let field = ui.add(egui::TextEdit::singleline(&mut self.input).hint_text(hint).desired_width(f32::INFINITY));
            if std::mem::take(&mut self.focus_bar) {
                field.request_focus();
            }
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                if let Some(action) = Self::typed(&self.input) {
                    self.act(action, &context);
                }
            }
        });
    }

    fn status(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some((_, action)) = &self.loading {
                ui.spinner();
                let what = match action {
                    Action::Fetch(x) | Action::Search(x) | Action::Download(x) => x.as_str(),
                    _ => "",
                };
                ui.add(egui::Label::new(format!("{} {}", self.say(("Se încarcă:", "Loading:")), clean(what))).truncate());
            } else {
                // Where a link leads is shown while the pointer is on it.
                let text = if self.hovered.is_empty() { &self.message } else { &self.hovered };
                ui.add(egui::Label::new(clean(text)).truncate());
            }
        });
    }

    /// A link to `address`; what the person chose to do with it goes to `chosen`.
    fn link(&mut self, ui: &mut egui::Ui, text: RichText, address: &str, chosen: &mut Option<Action>) {
        let response = ui.link(text);
        if response.hovered() {
            self.hovered = address.to_string();
        }
        if response.clicked() {
            *chosen = Some(Action::Fetch(address.to_string()));
        }
        response.context_menu(|ui| {
            if ui.button(self.say(("Salvează în Descărcări", "Save to Downloads"))).clicked() {
                *chosen = Some(Action::Download(address.to_string()));
                ui.close();
            }
            if ui.button(self.say(("Deschide în browserul tău", "Open in your browser"))).clicked() {
                if address.starts_with("https://") || address.starts_with("http://") {
                    let _ = open_outside(address);
                }
                ui.close();
            }
        });
    }

    fn line(&mut self, ui: &mut egui::Ui, line: &str, page: &Page, style: &dyn Fn(RichText) -> RichText, chosen: &mut Option<Action>) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for part in parts(line, page.links.len()) {
                match part {
                    Part::Text(text) => {
                        ui.label(style(RichText::new(text)));
                    }
                    Part::Link(text, number) => self.link(ui, style(RichText::new(text)), &page.links[number - 1], chosen),
                }
            }
        });
    }

    fn one_block(&mut self, ui: &mut egui::Ui, b: &Block, page: &Page, result: &mut usize, chosen: &mut Option<Action>) {
        let normal = |t: RichText| t;
        match b.kind {
            Kind::Heading => {
                let level = b.text.chars().take_while(|c| *c == '#').count().clamp(1, 4);
                let size = [24.0, 20.0, 17.0, 15.0][level - 1];
                self.line(ui, b.text.trim_start_matches('#').trim(), page, &move |t| t.size(size).strong(), chosen);
            }
            Kind::Code => {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(clean(&b.text)).monospace()).wrap());
                });
            }
            Kind::Quote => {
                for line in b.text.split('\n') {
                    self.line(ui, line, page, &|t| t.weak(), chosen);
                }
            }
            // A search result: title, address, description.
            Kind::Link => {
                let mut lines = b.text.splitn(3, '\n');
                let title = clean(lines.next().unwrap_or_default());
                let address = page.links.get(*result).cloned();
                *result += 1;
                match &address {
                    Some(address) => self.link(ui, RichText::new(title).size(16.0), address, chosen),
                    None => {
                        ui.label(title);
                    }
                }
                if let Some(shown) = lines.next() {
                    ui.add(egui::Label::new(RichText::new(clean(shown)).weak().small()).truncate());
                }
                if let Some(snippet) = lines.next() {
                    ui.label(clean(snippet));
                }
            }
            _ => {
                for line in b.text.split('\n') {
                    self.line(ui, line, page, &normal, chosen);
                }
            }
        }
        ui.add_space(8.0);
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        let context = ui.ctx().clone();
        self.arrived(&context);
        self.keys(&context);
        egui::Panel::top("bar").show(ui, |ui| self.bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        // Filled while the page is drawn, shown with the next frame.
        let before = std::mem::take(&mut self.hovered);
        let mut chosen = None;
        // The page is taken out while it is drawn, so that drawing can change the rest.
        let empty = Page { title: String::new(), address: String::new(), blocks: Vec::new(), links: Vec::new(), forms: Vec::new(), images: Vec::new(), top: 0, again: None };
        let page = std::mem::replace(&mut self.shown.page, empty);
        let serial = self.shown.serial;
        egui::CentralPanel::default_margins().show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(serial).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(WIDEST));
                // The address first: a page chooses its own title.
                if !page.address.is_empty() && !page.address.starts_with("search:") {
                    ui.add(egui::Label::new(RichText::new(clean(&page.address)).weak().small()).truncate());
                }
                ui.add(egui::Label::new(RichText::new(clean(&page.title)).size(22.0).strong()).wrap());
                ui.add_space(8.0);
                let mut result = 0;
                for b in &page.blocks {
                    self.one_block(ui, b, &page, &mut result, &mut chosen);
                }
                if !page.images.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(self.say(("Imagini", "Pictures"))).size(17.0).strong());
                    for img in &page.images {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            let label = if img.alt.is_empty() { clean(&img.src) } else { clean(&img.alt) };
                            if let Some(tex) = self.loaded_images.get(&img.src) {
                                let size = tex.resolution_vec2();
                                let max_w = ui.available_width().min(WIDEST);
                                let draw_size = if size.x > max_w && size.x > 0.0 {
                                    egui::vec2(max_w, size.y * (max_w / size.x))
                                } else {
                                    size
                                };
                                ui.image(egui::load::SizedTexture::new(tex.id(), draw_size));
                                if !img.alt.is_empty() {
                                    ui.label(RichText::new(label).weak().small());
                                }
                            } else {
                                let btn_text = format!(
                                    "[i{}] {}: {}",
                                    img.id,
                                    self.say(("Încarcă imaginea", "Load picture")),
                                    label
                                );
                                if ui.button(btn_text).clicked() {
                                    chosen = Some(Action::ViewImage {
                                        url: img.src.clone(),
                                        alt: img.alt.clone(),
                                    });
                                }
                                if let Some(err) = self.image_errors.get(&img.src) {
                                    ui.label(RichText::new(clean(err)).weak().small());
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                }
                if !page.forms.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(self.say(("Formulare", "Forms"))).size(17.0).strong());
                    for (fi, form) in page.forms.iter().enumerate() {
                        if fi >= self.form_values.len() {
                            break;
                        }
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.label(RichText::new(format!("[{}] {} {}", form.id, form.method, clean(&form.action))).weak().small());
                            let mut submit = false;
                            for (i, field) in form.fields.iter().enumerate() {
                                if field.kind == "hidden" || field.kind == "submit" || i >= self.form_values[fi].len() {
                                    continue;
                                }
                                let label = if field.label.is_empty() { &field.name } else { &field.label };
                                ui.horizontal(|ui| {
                                    ui.label(clean(label));
                                    if field.kind == "checkbox" {
                                        let mut checked = !self.form_values[fi][i].is_empty();
                                        if ui.checkbox(&mut checked, "").changed() {
                                            self.form_values[fi][i] = if checked { "on".into() } else { String::new() };
                                        }
                                    } else if field.kind == "select" && !field.options.is_empty() {
                                        egui::ComboBox::from_id_salt((serial, fi, i))
                                            .selected_text(clean(&self.form_values[fi][i]))
                                            .show_ui(ui, |ui| {
                                                for opt in &field.options {
                                                    ui.selectable_value(&mut self.form_values[fi][i], opt.clone(), clean(opt));
                                                }
                                            });
                                    } else {
                                        let edit = egui::TextEdit::singleline(&mut self.form_values[fi][i])
                                            .password(field.kind == "password");
                                        let resp = ui.add(edit);
                                        if resp.lost_focus() && ui.input(|inp| inp.key_pressed(Key::Enter)) {
                                            submit = true;
                                        }
                                    }
                                });
                            }
                            if ui.button(self.say(("Trimite", "Submit"))).clicked() {
                                submit = true;
                            }
                            if submit {
                                let pairs: Vec<(String, String)> = form
                                    .fields
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(i, f)| {
                                        let val = self.form_values[fi].get(i).cloned().unwrap_or_else(|| f.value.clone());
                                        if f.kind == "checkbox" && val.is_empty() {
                                            None
                                        } else {
                                            Some((f.name.clone(), val))
                                        }
                                    })
                                    .collect();
                                chosen = Some(Action::SubmitForm {
                                    action: form.action.clone(),
                                    method: form.method.clone(),
                                    fields: pairs,
                                });
                            }
                        });
                        ui.add_space(6.0);
                    }
                }
            });
        });
        self.shown.page = page;
        if self.hovered != before {
            context.request_repaint();
        }
        if let Some(action) = chosen {
            if self.loading.is_none() {
                self.act(action, &context);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.show(ui);
        self.frames += 1;
        if self.smoke {
            // A few frames drawn and nothing still on its way.
            if self.frames > 3 && self.loading.is_none() {
                println!("OK frames drawn; page: {} ({} blocks)", clean(&self.shown.page.title), self.shown.page.blocks.len());
                self.smoke = false;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ui.ctx().request_repaint();
            }
        }
    }
}

/// A window cannot be drawn, so the message is not in one of ours.
fn tell(text: &str) {
    eprintln!("{text}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, title) = (wide(text), wide("Gorilla.Web"));
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
    }
}

fn main() -> ExitCode {
    // Page scripts run in this same program, started again with fewer rights.
    web_core::serve_if_script_process();
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    if words.first().is_some_and(|w| w == "sandbox-check") {
        return match web_core::sandbox_check() {
            Ok((means, found)) => {
                let refused = !(found.read_file || found.write_file || found.connect || found.start_program);
                println!("{} {means}: {found:?}", if refused { "OK" } else { "FAILED" });
                ExitCode::from(u8::from(!refused))
            }
            Err(why) => {
                println!("FAILED {why}");
                ExitCode::FAILURE
            }
        };
    }
    let smoke = words.first().is_some_and(|w| w == "--smoke");
    if smoke {
        words.remove(0);
    }
    let romanian = romanian();
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/icons/gorilla-web-128.png"))
        .expect("the icon in the program is a PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Gorilla.Web")
            .with_app_id("org.gorilla.Web") // the same as StartupWMClass in packaging/linux/gorilla-web.desktop
            .with_icon(icon)
            .with_inner_size([900.0, 700.0]),
        ..Default::default()
    };
    let drawn = eframe::run_native(
        "Gorilla.Web",
        options,
        Box::new(move |creation| {
            // The stock text is faint for reading whole pages.
            creation.egui_ctx.all_styles_mut(|style| {
                let shade = if style.visuals.dark_mode { 205 } else { 35 };
                style.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_gray(shade);
            });
            let mut app = App::new(romanian, smoke);
            if let Some(action) = App::typed(&words.join(" ")) {
                app.act(action, &creation.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    );
    match drawn {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let text = if romanian {
                "Fereastra nu se poate deschide: este nevoie de OpenGL 2.0 sau mai nou. Folosește în terminal: gorilla-web open"
            } else {
                "The window cannot be opened: it needs OpenGL 2.0 or newer. Use in a terminal: gorilla-web open"
            };
            let text = format!("{text}\n\n{e}");
            if smoke {
                eprintln!("{text}");
            } else {
                tell(&text);
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marked_numbers_are_links() {
        let line = "see[9] \0the guide[2], and\0 x[7]";
        assert_eq!(
            parts(line, 2),
            [Part::Text("see[9] ".into()), Part::Link("the guide".into(), 2), Part::Text(", and".into()), Part::Text(" x[7]".into())]
        );
    }

    #[test]
    fn the_bar_takes_addresses_and_words() {
        assert_eq!(App::typed("example.com/a"), Some(Action::Fetch("https://example.com/a".into())));
        assert_eq!(App::typed("vremea la Cluj"), Some(Action::Search("vremea la Cluj".into())));
        assert_eq!(App::typed("?node.js"), Some(Action::Search("node.js".into())));
        assert_eq!(App::typed("  "), None);
        // The window is a person's: nothing else turns this on.
        assert!(App::new(false, false).options.person);
    }

    #[test]
    fn pages_are_drawn_and_travelled() {
        let context = egui::Context::default();
        let mut app = App::new(false, false);
        let long = "word ".repeat(2000);
        let blocks = vec![
            block(Kind::Heading, "## Title \0link[1]"),
            block(Kind::Text, format!("{long}\n\0a link[1] \x1b[2J\u{202e}")),
            block(Kind::Code, "code"),
            block(Kind::Quote, "> quote"),
            block(Kind::Link, "1. Result [a.example]\nhttps://a.example/\ntext"),
        ];
        app.show_page(Page { title: "T".into(), address: "https://a.example/".into(), blocks, links: vec!["https://a.example/".into()], forms: Vec::new(), images: Vec::new(), top: 0, again: None });
        let mut buf = std::io::Cursor::new(Vec::new());
        let img = image::RgbaImage::from_fn(8, 6, |_, _| image::Rgba([120, 180, 240, 255]));
        image::DynamicImage::ImageRgba8(img).write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let decoded = decode_color_image(&buf.into_inner()).unwrap();
        assert_eq!(decoded.size(), [8, 6]);
        for size in [[900.0, 700.0], [40.0, 20.0]] {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())), ..Default::default() };
            for _ in 0..3 {
                let _ = context.run_ui(input.clone(), |ui| app.show(ui));
            }
        }
        assert_eq!(app.input, "https://a.example/");
        app.travel(true);
        assert_eq!(app.shown.page.title, "Gorilla.Web");
        app.travel(false);
        assert_eq!(app.shown.page.title, "T");
    }
}
