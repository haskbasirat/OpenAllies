//! A read-only folder browser. A slow drive must never block launcher input.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, Frame, Key, Layout, Modifiers, RichText, Ui, pos2, vec2,
};

use crate::theme::{
    self, BAD, BRIGHT, DIM, GOOD, Icon, KEY, LINEN, OFF, ROW, WEB, band, caption, focus, icon,
    interact, plain, plate, say, show, strap, warmth, word,
};

const TOOL_SIZE: f32 = 34.;
const ROW_HEIGHT: f32 = 34.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Data,
    Source,
    Target,
}

/// Windows Explorer's "Copy as path" includes double quotes around the path.
pub fn unquote_pasted_path(input: &mut String) {
    if cfg!(windows)
        && let Some(path) = input
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
    {
        *input = path.to_owned();
    }
}

pub struct Picker {
    field: Field,
    current: PathBuf,
    home: PathBuf,
    history: Vec<PathBuf>,
    address: String,
    listing: FolderListing,
    pending: Option<Receiver<std::io::Result<FolderListing>>>,
    error: Option<&'static str>,
    closed: bool,
}

#[derive(Default)]
struct FolderListing {
    folders: Vec<PathBuf>,
    has_archive: bool,
}

fn folders_in(path: &Path) -> std::io::Result<FolderListing> {
    let mut listing = FolderListing::default();
    // On Windows the empty path is a virtual list, never a selection.
    #[cfg(windows)]
    if path.as_os_str().is_empty() {
        listing.folders = ('A'..='Z')
            .map(|letter| PathBuf::from(format!("{letter}:\\")))
            .filter(|root| root.is_dir())
            .collect();
        return Ok(listing);
    }
    for entry in std::fs::read_dir(path)?.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()) {
            listing.folders.push(entry.path());
        } else if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("Data.rwd"))
            && (kind.is_file() || (kind.is_symlink() && entry.path().is_file()))
        {
            // A browsing hint only. Setup checks the archive after selection.
            listing.has_archive = true;
        }
    }
    listing.folders.sort_by_cached_key(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    });
    Ok(listing)
}

impl Picker {
    pub fn new(field: Field, starting_path: &str) -> Self {
        let home = std::env::home_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let start = starting_path.trim();
        let path = if start.is_empty() {
            home.clone()
        } else if let Ok(rest) = Path::new(start).strip_prefix("~") {
            home.join(rest)
        } else {
            std::path::absolute(start).unwrap_or_else(|_| home.clone())
        };
        let mut picker = Self {
            field,
            current: PathBuf::new(),
            home,
            history: Vec::new(),
            address: String::new(),
            listing: FolderListing::default(),
            pending: None,
            error: None,
            closed: false,
        };
        picker.load(path);
        picker
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn load(&mut self, path: PathBuf) {
        self.address = path.to_string_lossy().into_owned();
        self.current = path.clone();
        self.listing = FolderListing::default();
        self.error = None;
        // Changing location drops the previous receiver, so late results
        // from another folder can never replace the current listing.
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let _ = std::thread::Builder::new()
            .name("folder-browser".into())
            .spawn(move || {
                let _ = tx.send(folders_in(&path));
            });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(70));
                return;
            }
            Ok(Ok(listing)) => self.listing = listing,
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                self.error = Some("You don't have permission to open this folder.");
            }
            _ => {
                self.error =
                    Some("Can't open this folder. Check the path or choose another location.")
            }
        }
        self.pending = None;
    }

    /// The folder shown in the address bar is the one selected by the
    /// confirmation button. A row click opens that folder instead.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<(Field, String)> {
        if self.closed {
            return None;
        }
        self.poll(ctx);
        let viewport = ctx.content_rect();
        let compact = viewport.height() < 620.;
        let mut go = None;
        let mut chosen = false;
        let response = egui::Modal::new(egui::Id::new("launcher-folder-dialog"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(Frame::new().inner_margin(if compact { 22 } else { 30 }))
            .show(ctx, |ui| {
                // The plate is as large as the dialog was a moment ago.
                let margin = if compact { 22. } else { 30. };
                let size = egui::Id::new("folder-dialog-size");
                if let Some(size) = ctx.data(|d| d.get_temp::<egui::Vec2>(size)) {
                    let at = ui.cursor().min;
                    let inside = egui::Rect::from_min_size(at, size);
                    plate(ui.painter(), inside.expand(margin));
                }
                ui.set_width((viewport.width() - 100.).clamp(340., 640.));
                ui.spacing_mut().item_spacing.y = if compact { 10. } else { 14. };
                ui.horizontal(|ui| {
                    let heading = match self.field {
                        Field::Data => "Choose the game folder",
                        Field::Source => "Find your Axis & Allies (2004)",
                        Field::Target => "Choose where to keep the files",
                    };
                    let size = if compact { 23. } else { 27. };
                    ui.label(RichText::new(heading).font(show(size)).color(BRIGHT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::Cross, "Close", true) {
                            ui.close();
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let back = ui.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowLeft));
                    if (tool(ui, Icon::Back, "Back", !self.history.is_empty()) || back)
                        && let Some(prev) = self.history.pop()
                    {
                        self.load(prev);
                        ctx.request_repaint();
                    }
                    if tool(ui, Icon::Up, "Parent folder", self.current.parent().is_some())
                        || ui.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowUp))
                    {
                        go = self.current.parent().map(Path::to_owned);
                    }
                    let edit_path = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L));
                    let mut edit = egui::TextEdit::singleline(&mut self.address)
                        .id_salt("folder-address")
                        .font(plain(15.5))
                        .text_color(LINEN)
                        .background_color(Color32::from_rgb(0x0E, 0x0C, 0x09))
                        .clip_text(true)
                        .hint_text("Enter a folder path")
                        .margin(egui::Margin::symmetric(12, 7))
                        .desired_width(ui.available_width() - TOOL_SIZE - 8. - 24.)
                        .show(ui);
                    let line = egui::Stroke::new(1.2_f32, if edit.response.has_focus() { KEY } else { WEB });
                    let field = edit.response.rect;
                    ui.painter().hline(field.x_range(), field.bottom(), line);
                    if edit_path {
                        edit.response.request_focus();
                        edit.state.cursor.set_char_range(Some(
                            egui::text::CCursorRange::select_all(&edit.galley),
                        ));
                        edit.state.store(ctx, edit.response.id);
                        ctx.request_repaint();
                    }
                    let enter =
                        edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if edit.response.changed() {
                        unquote_pasted_path(&mut self.address);
                    }
                    let address = self.address.trim();
                    if !address.is_empty() {
                        edit.response.on_hover_text(address);
                    }
                    if (tool(ui, Icon::Right, "Open path", !address.is_empty()) || enter)
                        && !address.is_empty()
                    {
                        let path = Path::new(address);
                        go = Some(match path.strip_prefix("~") {
                            Ok(rest) => self.home.join(rest),
                            Err(_) => self.current.join(path),
                        });
                    }
                });
                ui.horizontal(|ui| {
                    if word(ui, "Home", true).clicked() {
                        go = Some(self.home.clone());
                    }
                    ui.add_space(12.);
                    if word(ui, if cfg!(windows) { "Drives" } else { "Root" }, true).clicked() {
                        go = Some(if cfg!(windows) {
                            PathBuf::new()
                        } else {
                            PathBuf::from("/")
                        });
                    }
                    if self.field == Field::Source && !self.current.as_os_str().is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.listing.has_archive
                                && self.current.to_str() == Some(self.address.as_str())
                            {
                                ui.label(caption("Data.rwd found").color(GOOD));
                            } else {
                                ui.label(caption("Look for Data.rwd"));
                            }
                        });
                    } else if !self.listing.folders.is_empty() {
                        let count = self.listing.folders.len();
                        let unit = if self.current.as_os_str().is_empty() {
                            "drive"
                        } else {
                            "folder"
                        };
                        let plural = if count == 1 { "" } else { "s" };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(caption(format!("{count} {unit}{plural}")));
                        });
                    }
                });
                let height = (viewport.height() - 296.).clamp(120., 340.);
                Frame::new()
                    .fill(Color32::from_rgb(0x0E, 0x0C, 0x09))
                    .inner_margin(6)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        let folders = &self.listing.folders;
                        if folders.is_empty() {
                            ui.set_min_size(vec2(ui.available_width(), height));
                            ui.vertical_centered(|ui| {
                                ui.add_space(height * 0.37);
                                if self.pending.is_some() {
                                    ui.label(caption("Opening folder…"));
                                } else if let Some(error) = self.error {
                                    ui.label(theme::text(error).color(BAD));
                                } else {
                                    ui.label(caption("No subfolders"));
                                }
                            });
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt(&self.current)
                                .max_height(height)
                                .auto_shrink([false, false])
                                .show_rows(ui, ROW_HEIGHT, folders.len(), |ui, range| {
                                    for path in &folders[range] {
                                        if folder_row(ui, path) {
                                            go = Some(path.clone());
                                        }
                                    }
                                });
                        }
                    });
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 44.),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        let ready = self.pending.is_none()
                            && self.error.is_none()
                            && !self.address.is_empty()
                            && self.current.to_str() == Some(self.address.as_str());
                        let (_, button) = ui.allocate_space(vec2(176., 42.));
                        chosen = strap(ui, button, "select", "Select folder", ready).clicked();
                        ui.add_space(14.);
                        if word(ui, "Cancel", true).clicked() {
                            ui.close();
                        }
                        ui.add_space(14.);
                        // The last path component stays visible if the full path is clipped.
                        if ready {
                            let leaf = self.current.file_name().unwrap_or(self.current.as_os_str());
                            ui.add(
                                egui::Label::new(theme::text(leaf.to_string_lossy())).truncate(),
                            )
                            .on_hover_text(self.current.display().to_string());
                        } else if self.pending.is_none() && self.error.is_none() {
                            let hint =
                                if self.current.as_os_str().is_empty() && self.address.is_empty() {
                                    "Choose a drive"
                                } else {
                                    "Press Enter to open the path"
                                };
                            ui.add(egui::Label::new(caption(hint)).truncate());
                        }
                    },
                );
                let now = ui.min_rect().size();
                if ctx.data(|d| d.get_temp::<egui::Vec2>(size)) != Some(now) {
                    ctx.data_mut(|d| d.insert_temp(size, now));
                    ctx.request_repaint();
                }
            });
        self.closed = response.should_close() || chosen;
        if chosen {
            return Some((self.field, self.address.clone()));
        }
        if let Some(path) = go
            && !self.closed
        {
            if path != self.current {
                self.history.push(self.current.clone());
            }
            self.load(path);
            ctx.request_repaint();
        }
        None
    }
}

fn tool(ui: &mut Ui, sign: Icon, label: &str, enabled: bool) -> bool {
    let (id, rect) = ui.allocate_space(vec2(TOOL_SIZE, TOOL_SIZE));
    let r = interact(ui, id, rect, label, enabled);
    let t = warmth(ui, &r);
    if enabled {
        theme::lamp(ui, rect.shrink(6.), t * 0.7);
    }
    let ink = if enabled {
        ROW.lerp_to_gamma(BRIGHT, t)
    } else {
        OFF.gamma_multiply(0.6)
    };
    icon(ui.painter(), sign, rect.center(), 15., ink);
    focus(ui, &r);
    r.on_hover_text(label).clicked()
}

fn folder_row(ui: &mut Ui, path: &Path) -> bool {
    let label = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW_HEIGHT));
    let row = interact(ui, path, rect, &label, true);
    let t = warmth(ui, &row);
    let p = ui.painter();
    band(p, rect, t);
    if row.gained_focus() {
        row.scroll_to_me(None);
    }
    focus(ui, &row);
    let at = pos2(rect.left() + 20., rect.center().y);
    icon(p, Icon::Folder, at, 17., WEB);
    say(
        p,
        pos2(rect.left() + 42., rect.center().y),
        Align2::LEFT_CENTER,
        label,
        plain(16.),
        ROW.lerp_to_gamma(BRIGHT, t),
        rect.width() - 80.,
    );
    let end = pos2(rect.right() - 18., rect.center().y);
    icon(p, Icon::Right, end, 10., DIM.gamma_multiply(0.4 + 0.6 * t));
    row.on_hover_text(path.display().to_string()).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn accepts_explorer_copy_as_path_with_spaces() {
        let mut text = r#""D:\My Games\Axis & Allies (2004)""#.to_owned();
        unquote_pasted_path(&mut text);
        assert_eq!(text, r"D:\My Games\Axis & Allies (2004)");
    }

    #[test]
    fn listing_excludes_regular_files_and_sorts_folders() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dirs = folders_in(root).unwrap().folders;
        assert!(dirs.contains(&root.join("assets")));
        assert!(dirs.contains(&root.join("src")));
        assert!(dirs.iter().all(|p| p.is_dir()));
        let names = dirs
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase());
        assert!(names.is_sorted());
        assert!(folders_in(&root.join("Cargo.toml")).is_err());
    }

    #[test]
    fn source_hint_finds_mixed_case_archive_in_folder_without_subfolders() {
        let root = std::env::temp_dir().join(format!("oa-source-hint-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let archive = root.join("dAtA.RWD");
        std::fs::create_dir(&archive).unwrap();
        assert!(!folders_in(&root).unwrap().has_archive);
        std::fs::remove_dir(&archive).unwrap();
        std::fs::write(&archive, b"archive").unwrap();
        let listing = folders_in(&root).unwrap();
        assert!(listing.has_archive && listing.folders.is_empty());
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
