//! The editor's page in the modern look, written down as a list of pieces.
//!
//! The editor lays its page out itself, in design pixels (1920 wide, counted
//! from the left edge of the page's middle), and tests the pointer against the
//! same places. What is to be seen goes into a [`Sheet`], which
//! `modern/pages/editor.rs` turns into the interface's nodes.
use aa_ui::layout::Rect;
use ab_glyph::{Font, FontArc};
use bevy::prelude::Vec2;

/// The faces of the page's words.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Face {
    /// Names, headings and actions.
    Show,
    Text,
    Bold,
}

/// The colours of the page, named as in `modern/look.rs` and `modern/kit.rs`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Bright,
    Linen,
    /// A lesser action at rest.
    Quiet,
    Row,
    Prose,
    Dim,
    Off,
    Web,
    Warn,
    /// The dark words on a strap.
    Strap,
    /// A little warm light, or a dark veil, as strong as it looks.
    Light(f32),
    Shade(f32),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Fill { at: Rect, ink: Ink },
    /// The lamp behind a word.
    Glow { at: Rect, light: f32 },
    /// The light along a list's row.
    Band { at: Rect, light: f32 },
    /// A strap of webbing; without light it cannot be used now.
    Strap { at: Rect, light: f32 },
    Words { at: Rect, words: String, face: Face, px: f32, ink: Ink, side: Side },
    /// A small sign, turned by so many degrees.
    Icon { at: Rect, name: &'static str, turn: f32, ink: Ink },
    /// A kind of ground: its picture from the game over its colour.
    Ground { at: Rect, picture: Option<String>, colour: [u8; 3], on: bool },
    Slider { at: Rect, share: f32 },
    Switch { at: Rect, on: bool },
    /// Where a side starts: a numbered square in its colour.
    Start { at: Rect, number: usize, colour: [u8; 3], on: bool },
    /// The ground of a question or an open list.
    Card { at: Rect },
    /// Darkness over the whole page, behind a question.
    Veil,
}

/// The brush on the map, in design pixels from the map's upper left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub at: Rect,
    pub round: bool,
    pub ink: Ink,
}

/// Everything the page shows besides the map itself.
#[derive(Default)]
pub struct Sheet {
    pub page: Vec<Piece>,
    /// What stands on the map, from the map's upper left corner.
    pub marks: Vec<Piece>,
    pub brush: Option<Brush>,
    /// The foot's sentence. It follows the pointer, so it is not among the
    /// pieces.
    pub line: String,
    /// Where the map is.
    pub map: Rect,
    /// These count up whenever `page` or `marks` has changed.
    pub page_turn: u32,
    pub marks_turn: u32,
}

impl Sheet {
    /// Take what was drawn; the page is built anew only when it differs.
    pub fn show(&mut self, page: Vec<Piece>, marks: Vec<Piece>, map: Rect, brush: Option<Brush>, line: String) {
        if self.page != page || self.page_turn == 0 {
            self.page = page;
            self.page_turn = self.page_turn.wrapping_add(1).max(1);
        }
        if self.marks != marks || self.map != map || self.marks_turn == 0 {
            self.marks = marks;
            self.map = map;
            self.marks_turn = self.marks_turn.wrapping_add(1).max(1);
        }
        self.brush = brush;
        self.line = line;
    }
}

/// The page's faces, to know how wide words are. The same ones as in
/// `modern/theme.rs`.
pub struct Faces {
    show: FontArc,
    text: FontArc,
    bold: FontArc,
}

impl Faces {
    pub fn load() -> Self {
        use crate::ui::modern::look::{BOLD_WEIGHT, SHOW_WEIGHT, TEXT_WEIGHT};
        use ab_glyph::{FontVec, VariableFont};
        let own = |bytes: &[u8], weight: u16| {
            let mut font = FontVec::try_from_vec(bytes.to_vec()).expect("an embedded font reads");
            font.set_variation(b"wght", f32::from(weight));
            FontArc::new(font)
        };
        let words = include_bytes!("../../../../aa-launcher/assets/fonts/cabin.ttf");
        Self {
            show: own(include_bytes!("../../../../aa-launcher/assets/fonts/poltawski-nowy.ttf"), SHOW_WEIGHT),
            text: own(words, TEXT_WEIGHT),
            bold: own(words, BOLD_WEIGHT),
        }
    }

    pub fn wide(&self, face: Face, px: f32, words: &str) -> f32 {
        let font = match face {
            Face::Show => &self.show,
            Face::Text => &self.text,
            Face::Bold => &self.bold,
        };
        let em = font.units_per_em().unwrap_or(1000.0);
        words.chars().map(|c| font.h_advance_unscaled(font.glyph_id(c))).sum::<f32>() / em * px
    }

    /// The words, cut short with three dots when they are wider than `wide`.
    pub fn fit(&self, face: Face, px: f32, words: &str, wide: f32) -> String {
        if self.wide(face, px, words) <= wide {
            return words.to_owned();
        }
        let mut out: String = words.to_owned();
        while out.pop().is_some() {
            let short = format!("{}\u{2026}", out.trim_end());
            if self.wide(face, px, &short) <= wide {
                return short;
            }
        }
        out
    }

    /// The end of the words, as much as fits: what is being typed stays in sight.
    pub fn tail(&self, face: Face, px: f32, words: &str, wide: f32) -> String {
        let mut from = 0;
        while self.wide(face, px, &words[from..]) > wide {
            match words[from..].chars().next() {
                Some(c) => from += c.len_utf8(),
                None => break,
            }
        }
        words[from..].to_owned()
    }

    /// The words in lines no wider than `wide`, `most` of them at the most.
    pub fn lines(&self, face: Face, px: f32, words: &str, wide: f32, most: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for part in words.lines() {
            let mut line = String::new();
            for word in part.split_whitespace() {
                let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
                if line.is_empty() || self.wide(face, px, &longer) <= wide {
                    line = longer;
                } else {
                    out.push(std::mem::replace(&mut line, word.to_owned()));
                }
            }
            out.push(line);
        }
        if out.len() > most {
            let rest = out.split_off(most).join(" ");
            if let Some(last) = out.last_mut() {
                *last = format!("{last} {rest}");
            }
        }
        out.iter().map(|l| self.fit(face, px, l, wide)).collect()
    }
}

/// What the held button has taken hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grab {
    Strength,
    Slope,
    Height,
    Depth,
    Size,
    /// The bar of a list.
    Bar(u8),
}

pub fn grown(r: Rect, x: f32, y: f32) -> Rect {
    Rect::new(r.l - x, r.t - y, r.r + x, r.b + y)
}

/// Writes the page's pieces down and answers what the pointer does to them.
pub struct Pen<'a> {
    pub faces: &'a Faces,
    pub out: Vec<Piece>,
    /// The pointer in design pixels; none while a question lies over the page.
    pub mouse: Option<Vec2>,
    pub pressed: bool,
    pub wheel: f32,
    /// An open list: nothing under it takes the pointer.
    pub over: Option<Rect>,
    pub grab: Option<Grab>,
    /// What the thing under the pointer does.
    pub tip: Option<String>,
}

impl Pen<'_> {
    pub fn hot(&self, at: Rect) -> bool {
        self.grab.is_none() && self.mouse.is_some_and(|p| at.contains(p.x, p.y) && !self.over.is_some_and(|o| o.contains(p.x, p.y)))
    }

    pub fn clicked(&self, at: Rect) -> bool {
        self.pressed && self.hot(at)
    }

    fn tell(&mut self, tip: &str) {
        if !tip.is_empty() {
            self.tip = Some(tip.to_owned());
        }
    }

    pub fn fill(&mut self, at: Rect, ink: Ink) {
        self.out.push(Piece::Fill { at, ink });
    }

    /// One line of words around the height `mid`. Returns where it ends.
    pub fn words(&mut self, l: f32, mid: f32, words: &str, face: Face, px: f32, ink: Ink) -> f32 {
        let r = l + self.faces.wide(face, px, words);
        if !words.is_empty() {
            self.out.push(Piece::Words { at: Rect::new(l, mid - px, r + 2.0, mid + px), words: words.to_owned(), face, px, ink, side: Side::Left });
        }
        r
    }

    /// Words that end at `r`. Returns where they begin.
    pub fn words_to(&mut self, r: f32, mid: f32, words: &str, face: Face, px: f32, ink: Ink) -> f32 {
        let l = r - self.faces.wide(face, px, words);
        self.out.push(Piece::Words { at: Rect::new(l - 2.0, mid - px, r, mid + px), words: words.to_owned(), face, px, ink, side: Side::Right });
        l
    }

    /// Words in several lines, `step` apart, the first around `mid`. Returns the
    /// height of the line after them.
    #[allow(clippy::too_many_arguments)]
    pub fn prose(&mut self, l: f32, mid: f32, words: &str, px: f32, step: f32, wide: f32, most: usize, ink: Ink) -> f32 {
        let mut at = mid;
        for line in self.faces.lines(Face::Text, px, words, wide, most) {
            self.words(l, at, &line, Face::Text, px, ink);
            at += step;
        }
        at
    }

    pub fn heading(&mut self, l: f32, mid: f32, words: &str) -> f32 {
        self.words(l, mid, words, Face::Show, 28.0, Ink::Linen)
    }

    /// One of several choices, the lamp behind the chosen one. `l` is where its
    /// words begin and `pad` how far it reaches around them. Returns whether it
    /// was clicked, and where its words end.
    #[allow(clippy::too_many_arguments)]
    pub fn choice(&mut self, l: f32, mid: f32, words: &str, face: Face, px: f32, pad: (f32, f32), on: bool, enabled: bool, tip: &str) -> (bool, f32) {
        let r = l + self.faces.wide(face, px, words);
        let at = Rect::new(l - pad.0, mid - pad.1, r + pad.0, mid + pad.1);
        let hot = self.hot(at);
        if hot {
            self.tell(tip);
        }
        let hot = hot && enabled;
        self.lamp(at, on, hot);
        let ink = match (enabled, on || hot) {
            (false, _) => Ink::Off,
            (_, true) => Ink::Linen,
            _ => Ink::Dim,
        };
        self.words(l, mid, words, face, px, ink);
        (hot && self.pressed, r)
    }

    pub fn lamp(&mut self, at: Rect, on: bool, hot: bool) {
        if on || hot {
            self.out.push(Piece::Glow { at: grown(at, 14.0, 8.0), light: if on { 1.0 } else { 0.75 } });
        }
    }

    /// A lesser action: only words, brighter under the pointer.
    pub fn act(&mut self, l: f32, mid: f32, words: &str, px: f32, enabled: bool, tip: &str) -> (bool, f32) {
        let r = l + self.faces.wide(Face::Show, px, words);
        let at = Rect::new(l - 12.0, mid - px, r + 12.0, mid + px);
        let hot = self.hot(at);
        if hot {
            self.tell(tip);
        }
        let hot = hot && enabled;
        self.words(l, mid, words, Face::Show, px, if !enabled { Ink::Off } else if hot { Ink::Bright } else { Ink::Quiet });
        (hot && self.pressed, r)
    }

    /// A sign to press, `px` wide around its middle.
    #[allow(clippy::too_many_arguments)]
    pub fn sign(&mut self, x: f32, mid: f32, name: &'static str, turn: f32, px: f32, enabled: bool, tip: &str) -> bool {
        let at = Rect::new(x - px * 0.5, mid - px * 0.5, x + px * 0.5, mid + px * 0.5);
        let reach = grown(at, 12.0, 12.0);
        let hot = self.hot(reach);
        if hot {
            self.tell(tip);
        }
        let hot = hot && enabled;
        self.lamp(reach, false, hot);
        self.out.push(Piece::Icon { at, name, turn, ink: if enabled { Ink::Linen } else { Ink::Off } });
        hot && self.pressed
    }

    /// The page's main action.
    pub fn strap(&mut self, at: Rect, words: &str, px: f32, enabled: bool) -> bool {
        let hot = enabled && self.hot(at);
        self.out.push(Piece::Strap { at, light: if !enabled { 0.0 } else if hot { 1.13 } else { 1.0 } });
        self.out.push(Piece::Words { at, words: words.to_owned(), face: Face::Show, px, ink: if enabled { Ink::Strap } else { Ink::Off }, side: Side::Middle });
        hot && self.pressed
    }

    /// The dark well of a field, with a line under it.
    fn well(&mut self, at: Rect, lit: bool) {
        self.fill(at, Ink::Shade(0.62));
        self.fill(Rect::new(at.l, at.b - 2.0, at.r, at.b), if lit { Ink::Rgb(0xFF, 0xE6, 0xB4) } else { Ink::Rgb(0x6B, 0x5F, 0x49) });
    }

    /// Words the player types. `typed` is what has been typed so far, and
    /// whether the next letter replaces it all. True when clicked.
    pub fn field(&mut self, at: Rect, value: &str, hint: &str, typed: Option<(&str, bool)>, lines: usize, tip: &str) -> bool {
        let hot = self.hot(at);
        if hot {
            self.tell(tip);
        }
        self.well(at, typed.is_some());
        let (l, wide) = (at.l + 16.0, at.width() - 32.0);
        let (face, px) = (Face::Text, if lines > 1 { 19.0 } else { 20.0 });
        let (shown, ink) = match typed {
            Some((t, _)) => (t, Ink::Linen),
            None if value.is_empty() => (hint, Ink::Off),
            None => (value, Ink::Linen),
        };
        let caret = |p: &mut Self, x: f32, mid: f32| p.fill(Rect::new(x + 1.0, mid - 12.0, x + 3.0, mid + 12.0), Ink::Linen);
        if lines > 1 {
            let rows = self.faces.lines(face, px, shown, wide, lines);
            let step = 24.0;
            let first = at.t + 22.0;
            for (i, row) in rows.iter().enumerate() {
                let mid = first + i as f32 * step;
                let end = l + self.faces.wide(face, px, row);
                if let Some((_, true)) = typed
                    && !row.is_empty()
                {
                    self.fill(Rect::new(l - 3.0, mid - 12.0, end + 3.0, mid + 12.0), Ink::Light(0.24));
                }
                self.words(l, mid, row, face, px, ink);
                if typed.is_some() && i + 1 == rows.len() {
                    caret(self, end, mid);
                }
            }
            if typed.is_some() && rows.is_empty() {
                caret(self, l, first);
            }
        } else {
            let mid = (at.t + at.b) * 0.5 - 1.0;
            let row = if typed.is_some() { self.faces.tail(face, px, shown, wide) } else { self.faces.fit(face, px, shown, wide) };
            let end = l + self.faces.wide(face, px, &row);
            if let Some((_, true)) = typed
                && !row.is_empty()
            {
                self.fill(Rect::new(l - 3.0, mid - 13.0, end + 3.0, mid + 13.0), Ink::Light(0.24));
            }
            self.words(l, mid, &row, face, px, ink);
            if typed.is_some() {
                caret(self, end, mid);
            }
        }
        hot && self.pressed
    }

    /// A value chosen from a list, in a well of its own.
    pub fn drop_well(&mut self, at: Rect, words: &str, open: bool, enabled: bool, tip: &str) -> bool {
        let hot = self.hot(at);
        if hot {
            self.tell(tip);
        }
        let hot = hot && enabled;
        self.well(at, open);
        let mid = (at.t + at.b) * 0.5 - 1.0;
        let shown = self.faces.fit(Face::Text, 20.0, words, at.width() - 56.0);
        self.words(at.l + 16.0, mid, &shown, Face::Text, 20.0, if !enabled { Ink::Off } else if hot { Ink::Bright } else { Ink::Linen });
        let a = at.r - 22.0;
        self.out.push(Piece::Icon { at: Rect::new(a - 6.0, mid - 6.0, a + 6.0, mid + 6.0), name: "f_down", turn: 0.0, ink: if enabled { Ink::Web } else { Ink::Off } });
        hot && self.pressed
    }

    /// A slider's track, `wide` long. Returns the share it was drawn to.
    #[allow(clippy::too_many_arguments)]
    pub fn slider(&mut self, id: Grab, l: f32, mid: f32, wide: f32, share: f32, tip: &str) -> Option<f32> {
        let at = Rect::new(l, mid - 15.0, l + wide, mid + 15.0);
        if self.hot(grown(at, 10.0, 6.0)) {
            self.tell(tip);
            if self.pressed {
                self.grab = Some(id);
            }
        }
        let new = (self.grab == Some(id)).then_some(self.mouse).flatten().map(|p| ((p.x - l) / wide).clamp(0.0, 1.0));
        self.out.push(Piece::Slider { at, share: share.clamp(0.0, 1.0) });
        new
    }

    /// A switch that ends at `r`, its word before it.
    pub fn switch(&mut self, r: f32, mid: f32, on: bool, enabled: bool, tip: &str) -> bool {
        let at = Rect::new(r - 52.0, mid - 15.0, r, mid + 15.0);
        let reach = Rect::new(at.l - 44.0, at.t - 6.0, at.r + 4.0, at.b + 6.0);
        let hot = self.hot(reach);
        if hot {
            self.tell(tip);
        }
        let hot = hot && enabled;
        self.words_to(at.l - 14.0, mid, if on { "On" } else { "Off" }, Face::Bold, 20.0, if !enabled { Ink::Off } else if on || hot { Ink::Linen } else { Ink::Dim });
        self.out.push(Piece::Switch { at, on });
        hot && self.pressed
    }

    /// A list's row, lit when it is chosen or under the pointer.
    pub fn row(&mut self, at: Rect, on: bool) -> (bool, bool) {
        let hot = self.hot(at);
        if on || hot {
            self.out.push(Piece::Band { at, light: if on { 1.0 } else { 0.5 } });
        }
        (hot && self.pressed, hot)
    }

    /// The wheel and the bar of a list that shows `shown` of `total` rows from
    /// `first`. Returns where it now begins.
    pub fn scroll(&mut self, id: u8, at: Rect, first: usize, shown: usize, total: usize) -> usize {
        let most = total.saturating_sub(shown);
        let mut first = first.min(most);
        if most == 0 {
            return first;
        }
        if self.wheel != 0.0 && self.hot(at) {
            first = if self.wheel < 0.0 { (first + 1).min(most) } else { first.saturating_sub(1) };
        }
        let track = Rect::new(at.r - 8.0, at.t, at.r - 2.0, at.b);
        if self.clicked(grown(track, 6.0, 0.0)) {
            self.grab = Some(Grab::Bar(id));
        }
        if self.grab == Some(Grab::Bar(id))
            && let Some(p) = self.mouse
        {
            let row = (p.y - at.t) / at.height().max(1.0) * total as f32 - shown as f32 * 0.5;
            first = (row.round().max(0.0) as usize).min(most);
        }
        self.fill(track, Ink::Rgb(0x40, 0x38, 0x2D));
        let tall = at.height() * shown as f32 / total as f32;
        let top = at.t + (at.height() - tall) * first as f32 / most as f32;
        self.fill(Rect::new(track.l, top, track.r, top + tall), Ink::Web);
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_cut_to_their_place() {
        let faces = Faces::load();
        let long = "Regiments of every nation cross the bridge at dawn";
        let short = faces.fit(Face::Text, 20.0, long, 160.0);
        assert!(short.ends_with('\u{2026}') && faces.wide(Face::Text, 20.0, &short) <= 160.0);
        assert_eq!(faces.fit(Face::Text, 20.0, "Berlin", 160.0), "Berlin");
        let lines = faces.lines(Face::Text, 20.0, long, 200.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| faces.wide(Face::Text, 20.0, l) <= 200.0));
        assert!(long.ends_with(&faces.tail(Face::Text, 20.0, long, 120.0)));
    }

    #[test]
    fn the_page_is_built_again_only_when_it_changed() {
        let mut sheet = Sheet::default();
        let page = vec![Piece::Veil];
        sheet.show(page.clone(), Vec::new(), Rect::default(), None, String::new());
        let turn = sheet.page_turn;
        sheet.show(page.clone(), Vec::new(), Rect::default(), None, "Berlin".into());
        assert_eq!(sheet.page_turn, turn);
        sheet.show(Vec::new(), Vec::new(), Rect::default(), None, String::new());
        assert_ne!(sheet.page_turn, turn);
    }
}
