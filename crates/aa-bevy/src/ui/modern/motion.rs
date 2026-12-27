//! How the pages move. A page is drawn anew whenever something on it changes;
//! here what became another fades and slides, and the rest stays as it is.
//!
//! A page marks its pieces with [`Kit::part`]. Whoever draws one page in place
//! of another says so with [`redraw`], [`turn`], [`open`] or [`leave`] and does
//! not remove the old one itself.

use super::ModernUiBlocksWorld;
use super::kit::{Band, Glow, Kit, Knob, Warm};
use super::look::Lamp;
use super::pages::parts::Scroll;
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy::render::sync_world::MainEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::ui::{FocusPolicy, UiGlobalTransform, UiSystems};
use bevy::ui_render::{ExtractedUiItem, ExtractedUiNodes, RenderUiSystems, box_shadow::ExtractedBoxShadows, ui_texture_slice_pipeline::ExtractedUiTextureSlices};
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Seconds: what goes away, what comes, and when it starts to.
const GO: f32 = 0.12;
const COME: f32 = 0.26;
const LATER: f32 = 0.06;
/// A picture over another, and a whole page over another.
const OVER: f32 = 0.36;
/// So long an old picture waits for a new one that is still being read.
const WAIT: f32 = 2.0;
const TURN: f32 = 0.24;
/// How soon the words of a page that leaves are gone.
const WORDS: f32 = 0.09;
/// From one row to the next, and after how many the rest come together.
const STEP: f32 = 0.024;
const MOST: usize = 14;
/// How far a piece slides, in design pixels.
const ACROSS: f32 = 34.0;
const ALONG: f32 = 20.0;

/// How a piece becomes another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The old goes, the new comes in from the side it lies on.
    Slide,
    /// The same, its rows one after the other.
    Rows,
    /// The new is there at once and the old fades from it: for two that are
    /// nearly alike.
    Blend,
    /// The new fades in over the old: for whole pictures.
    Over,
    /// A list that drops from its button.
    Drop,
}

/// A piece of a page. It moves when a page drawn anew has another one under the
/// same key.
#[derive(Component, Clone, Debug)]
pub struct Part {
    key: String,
    sig: u64,
    place: IVec2,
    how: How,
    ready: bool,
    wait: f32,
    /// Where it comes from when there was none before.
    from: Vec2,
    unit: f32,
}

impl Kit<'_> {
    /// Marks a piece: `what` is all it shows, `place` where it stands among its
    /// like, across and down, which tells the side it comes from.
    pub fn part(&self, key: impl Into<String>, what: impl Hash, place: (usize, usize), how: How) -> Part {
        let mut h = DefaultHasher::new();
        what.hash(&mut h);
        let place = IVec2::new(place.0 as i32, place.1 as i32);
        Part { key: key.into(), sig: h.finish(), place, how, ready: true, wait: 0.0, from: Vec2::new(0.0, 12.0), unit: self.s.0 }
    }
}

impl Part {
    /// Comes this much later than the others.
    pub fn after(mut self, seconds: f32) -> Self {
        self.wait = seconds;
        self
    }

    /// Whether its picture has been read. Until then the old one stays.
    pub fn ready(mut self, ready: bool) -> Self {
        self.ready = ready;
        self
    }

    pub fn from(mut self, x: f32, y: f32) -> Self {
        self.from = Vec2::new(x, y);
        self
    }

    /// The way from the old piece to this one, in interface pixels.
    fn way(&self, old: &Part) -> Vec2 {
        let d = self.place - old.place;
        let way = if d.x != 0 { Vec2::new(d.x.signum() as f32 * ACROSS, 0.0) } else { Vec2::new(0.0, if d.y < 0 { -ALONG } else { ALONG }) };
        way * self.unit
    }
}

/// What a newly drawn page is to the one before it.
#[derive(Component, Clone, Copy, Debug)]
pub enum Move {
    /// The same page with something changed.
    Redrawn(Entity),
    /// Another page.
    Turned(Entity),
    /// Something that opens; it slides this far, or its last child does.
    Opens { whole: f32, last: f32 },
    /// Something that closes, in so many seconds; a page's words go first.
    Leaves { take: f32, page: bool },
    /// A page over what was there.
    Covers,
    /// A page that lay under another.
    Shows,
    /// Stays as it is under what covers it, for so many seconds.
    Stays(f32),
}

/// `new` is the page `old` with something changed.
pub fn redraw(commands: &mut Commands, old: Entity, new: Entity) {
    commands.entity(new).insert(Move::Redrawn(old));
}

/// Another page takes the place of `old`.
pub fn turn(commands: &mut Commands, old: Entity, new: Entity) {
    commands.entity(new).insert(Move::Turned(old));
}

/// Something opens. `whole` is how far all of it rises, `last` its last child.
pub fn open(commands: &mut Commands, new: Entity, whole: f32, last: f32) {
    commands.entity(new).insert(Move::Opens { whole, last });
}

/// Something closes. It takes no clicks from now on, and removes itself.
pub fn leave(commands: &mut Commands, old: Entity, seconds: f32) {
    commands.entity(old).insert(Move::Leaves { take: seconds, page: false });
}

/// The same for a whole page.
pub fn close(commands: &mut Commands, old: Entity, seconds: f32) {
    commands.entity(old).insert(Move::Leaves { take: seconds, page: true });
}

/// A page opens over everything.
pub fn cover(commands: &mut Commands, new: Entity) {
    commands.entity(new).insert(Move::Covers);
}

/// A page is seen again when what covered it goes.
pub fn show(commands: &mut Commands, new: Entity) {
    commands.entity(new).insert(Move::Shows);
}

/// Something is covered: it stays until the cover is there, and removes itself.
pub fn stay(commands: &mut Commands, old: Entity, seconds: f32) {
    commands.entity(old).insert(Move::Stays(seconds));
}

/// A piece on its way.
#[derive(Component, Clone, Debug)]
pub struct Fade {
    t: f32,
    begun: bool,
    wait: f32,
    take: f32,
    /// How much of it is seen at the start and at the end.
    seen: [f32; 2],
    /// How far it is from its place then, in interface pixels.
    off: [Vec2; 2],
    /// The list whose children come one after the other.
    rows: Option<Entity>,
    /// How dark its ground is then, when it takes over another's.
    ground: Option<[f32; 2]>,
    /// Is removed at the end.
    last: bool,
}

impl Fade {
    fn new(wait: f32, take: f32, seen: [f32; 2], off: [Vec2; 2]) -> Self {
        Self { t: 0.0, begun: false, wait, take, seen, off, rows: None, ground: None, last: false }
    }

    fn goes(take: f32, from: f32) -> Self {
        Self { last: true, ..Self::new(0.0, take, [from, 0.0], [Vec2::ZERO; 2]) }
    }

    fn holds(take: f32, at: f32) -> Self {
        Self { last: true, ..Self::new(0.0, take, [at, at], [Vec2::ZERO; 2]) }
    }

    /// From 0 to 1, quick at first and gentle at the end.
    fn share(&self, row: usize) -> f32 {
        let t = ((self.t - self.wait - row.min(MOST) as f32 * STEP) / self.take).clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    fn seen(&self, share: f32) -> f32 {
        self.seen[0] + (self.seen[1] - self.seen[0]) * share
    }

    fn off(&self, share: f32) -> Vec2 {
        self.off[0].lerp(self.off[1], share)
    }

    fn done(&self, rows: usize) -> bool {
        self.t >= self.wait + self.take + rows.saturating_sub(1).min(MOST) as f32 * STEP
    }

    /// How much of the piece is seen now, its rows taken together.
    fn now(&self) -> f32 {
        self.seen(self.share(if self.rows.is_some() { MOST / 3 } else { 0 }))
    }
}

/// What is left of a piece that has become another.
#[derive(Component, Clone, Debug)]
pub struct Ghost {
    key: String,
    how: How,
    /// Waits for the new picture.
    holds: bool,
}

/// How much is seen of everything that is on its way.
#[derive(Resource, Default)]
struct Seen(EntityHashMap<f32>);

#[derive(bevy::ecs::system::SystemParam)]
pub struct Trees<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    parents: Query<'w, 's, &'static ChildOf>,
    places: Query<'w, 's, (&'static Node, &'static ComputedNode, &'static UiGlobalTransform, &'static UiTransform)>,
    texts: Query<'w, 's, &'static Text>,
    grounds: Query<'w, 's, (Option<&'static BackgroundColor>, Has<BackgroundGradient>)>,
}

impl Trees<'_, '_> {
    fn all(&self, root: Entity) -> Vec<Entity> {
        std::iter::once(root).chain(self.children.iter_descendants(root)).collect()
    }

    fn up(&self, e: Entity) -> Option<Entity> {
        self.parents.get(e).ok().map(|p| p.parent())
    }

    /// How dark a box makes what lies behind it.
    fn dark(&self, root: Entity) -> f32 {
        self.grounds.get(root).ok().and_then(|(plain, _)| plain).map_or(0.0, |b| b.0.alpha())
    }

    /// What stands on a page, without the grounds it stands on.
    fn contents(&self, root: Entity) -> Vec<Entity> {
        let mut out = Vec::new();
        for c in self.children.get(root).into_iter().flat_map(|c| c.iter()) {
            if !self.all(c).into_iter().any(|e| self.texts.contains(e)) {
                continue;
            }
            let ground = self.grounds.get(c).is_ok_and(|(plain, shade)| shade || plain.is_some_and(|b| b.0.alpha() > 0.0));
            match self.children.get(c) {
                Ok(kids) if ground => out.extend(kids.iter()),
                _ => out.push(c),
            }
        }
        out
    }

    /// The words on a button, which tell it from the others.
    fn words(&self, e: Entity) -> String {
        let mut out = String::new();
        for x in self.all(e) {
            if let Ok(t) = self.texts.get(x) {
                out.push_str(&t.0);
                out.push('\n');
            }
        }
        out
    }

    /// Its node when it no longer takes room beside its neighbours.
    fn taken_out(&self, e: Entity) -> Option<Node> {
        let (node, size, at, by) = self.places.get(e).ok()?;
        if node.position_type == PositionType::Absolute || size.is_empty() {
            return None;
        }
        let (_, room, around, _) = self.places.get(self.up(e)?).ok()?;
        let unit = size.inverse_scale_factor();
        let corner = (at.translation - size.size() * 0.5) - (around.translation - room.size() * 0.5);
        let px = |v: Val| if let Val::Px(v) = v { v } else { 0.0 };
        Some(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(corner.x * unit - px(by.translation.x)),
            top: Val::Px(corner.y * unit - px(by.translation.y)),
            width: Val::Px(size.size().x * unit),
            height: Val::Px(size.size().y * unit),
            min_width: Val::Auto,
            max_width: Val::Auto,
            min_height: Val::Auto,
            max_height: Val::Auto,
            margin: UiRect::ZERO,
            ..node.clone()
        })
    }
}

/// Takes the clicks from everything in `all`.
fn hush(commands: &mut Commands, all: &[Entity]) {
    for e in all {
        commands.entity(*e).remove::<(Interaction, ModernUiBlocksWorld, Scroll)>().insert(FocusPolicy::Pass);
    }
}

/// Sets everything on its way that has been drawn, opened or closed just now.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn take_over(
    mut commands: Commands,
    moves: Query<(Entity, &Move)>,
    trees: Trees,
    (parts, ghosts, fades, scrolls): (Query<&Part>, Query<&Ghost>, Query<&Fade>, Query<&Scroll>),
    layers: Query<&GlobalZIndex>,
    mut lights: Query<(&mut ImageNode, Option<&Glow>, Has<Band>, Has<Lamp>), Or<(With<Glow>, With<Band>, With<Lamp>)>>,
    mut warm: Query<&mut TextColor, With<Warm>>,
    knobs: Query<&Knob>,
) {
    // One box in place of another: the ground behind them stays dark.
    let boxes = |opens: bool| moves.iter().find(|(e, m)| matches!((m, opens), (Move::Opens { .. }, true) | (Move::Leaves { page: false, .. }, false)) && trees.dark(*e) > 0.0).map(|(e, _)| e);
    let swap = boxes(false).zip(boxes(true));
    for (root, what) in &moves {
        commands.entity(root).remove::<Move>();
        let now = |e: Entity| fades.get(e).map_or(1.0, Fade::now);
        // The words of one page go before those of the next come: together
        // nobody could read either.
        let go = |commands: &mut Commands, page: Entity| {
            for e in trees.contents(page) {
                commands.entity(e).insert(Fade::goes(WORDS, now(e)));
            }
        };
        let come = |commands: &mut Commands, page: Entity| {
            for e in trees.contents(page) {
                commands.entity(e).insert(Fade::new(WORDS * 0.8, TURN, [0.0, 1.0], [Vec2::ZERO; 2]));
            }
        };
        match *what {
            Move::Leaves { take, page } => {
                hush(&mut commands, &trees.all(root));
                if swap.is_some_and(|(old, _)| old == root) {
                    commands.entity(root).insert(BackgroundColor(Color::NONE));
                }
                commands.entity(root).insert(Fade::goes(take, now(root)));
                if page {
                    go(&mut commands, root);
                }
            }
            Move::Stays(seconds) => {
                hush(&mut commands, &trees.all(root));
                commands.entity(root).insert(Fade::holds(seconds, now(root)));
                go(&mut commands, root);
            }
            Move::Covers => {
                commands.entity(root).insert(Fade::new(0.0, TURN, [0.0, 1.0], [Vec2::ZERO; 2]));
                come(&mut commands, root);
            }
            Move::Shows => come(&mut commands, root),
            Move::Opens { last, .. } if let Some((old, _)) = swap.filter(|(_, new)| *new == root) => {
                let ground = Some([trees.dark(old) * now(old), trees.dark(root)]);
                commands.entity(root).insert(Fade { ground, ..Fade::new(0.0, 0.17, [1.0, 1.0], [Vec2::ZERO; 2]) });
                for e in trees.children.get(root).into_iter().flat_map(|c| c.iter()) {
                    commands.entity(e).insert(Fade::new(0.02, 0.2, [0.0, 1.0], [Vec2::new(0.0, last), Vec2::ZERO]));
                }
            }
            Move::Opens { whole, last } => {
                commands.entity(root).insert(Fade::new(0.0, 0.17, [0.0, 1.0], [Vec2::new(0.0, whole), Vec2::ZERO]));
                if last != 0.0
                    && let Some(e) = trees.children.get(root).ok().and_then(|c| c.last())
                {
                    commands.entity(*e).insert(Fade::new(0.0, 0.22, [1.0, 1.0], [Vec2::new(0.0, last), Vec2::ZERO]));
                }
            }
            Move::Turned(old) => {
                if trees.places.contains(old) {
                    hush(&mut commands, &trees.all(old));
                    let under = layers.get(old).map_or(0, |z| z.0 - 1);
                    commands.entity(old).insert((GlobalZIndex(under), Fade::holds(TURN + 0.03, now(old))));
                    go(&mut commands, old);
                }
                commands.entity(root).insert(Fade::new(0.0, TURN, [0.0, 1.0], [Vec2::ZERO; 2]));
                come(&mut commands, root);
            }
            Move::Redrawn(old) => {
                if !trees.places.contains(old) {
                    continue;
                }
                let (had, has) = (trees.all(old), trees.all(root));
                if let Ok(f) = fades.get(old) {
                    // It was still opening.
                    commands.entity(root).insert(f.clone());
                    if let (Some(a), Some(b)) = (trees.children.get(old).ok().and_then(|c| c.last()), trees.children.get(root).ok().and_then(|c| c.last()))
                        && let Ok(f) = fades.get(*a)
                        && !parts.contains(*a)
                    {
                        commands.entity(*b).insert(f.clone());
                    }
                }
                // Its words were still coming.
                let (a, b) = (trees.contents(old), trees.contents(root));
                if a.len() == b.len() {
                    for (a, b) in a.into_iter().zip(b) {
                        if let Ok(f) = fades.get(a)
                            && !parts.contains(a)
                            && !ghosts.contains(a)
                        {
                            commands.entity(b).insert(f.clone());
                        }
                    }
                }
                carry_lights(&trees, &mut lights, &mut warm, &had, &has);

                // Where pieces have been put among their new neighbours.
                let mut put: HashMap<Entity, Vec<usize>> = HashMap::new();
                let mut place = |commands: &mut Commands, e: Entity, beside: Entity, how: How| {
                    let Some(up) = trees.up(beside) else { return };
                    let at = trees.children.get(up).ok().and_then(|c| c.iter().position(|x| x == beside)).unwrap_or(0) + usize::from(how != How::Over);
                    let before = put.entry(up).or_default();
                    let at = at + before.iter().filter(|b| **b < at || **b == at && how != How::Over).count();
                    before.push(at);
                    commands.entity(up).insert_children(at, &[e]);
                };
                let list = |e: Entity, how: How| (how == How::Rows).then(|| scrolls.get(e).map_or(e, Scroll::list));
                let mut changed = false;
                let mut met: Vec<&str> = Vec::new();
                for &n in &has {
                    let Ok(part) = parts.get(n) else { continue };
                    met.push(&part.key);
                    // What was leaving already goes on.
                    for &g in &had {
                        if let Ok(ghost) = ghosts.get(g)
                            && ghost.key == part.key
                        {
                            place(&mut commands, g, n, ghost.how);
                            if ghost.holds && part.ready {
                                commands.entity(g).insert((Fade::holds(OVER, now(g)), Ghost { holds: false, ..ghost.clone() }));
                            }
                        }
                    }
                    let come = |from: Vec2| {
                        let (wait, take, from) = match part.how {
                            How::Over => (0.0, OVER, Vec2::ZERO),
                            How::Drop => (0.0, 0.16, from),
                            _ => (LATER + part.wait, COME, from),
                        };
                        Fade { rows: list(n, part.how), ..Fade::new(wait, take, [0.0, 1.0], [from, Vec2::ZERO]) }
                    };
                    let before = had.iter().copied().find(|o| parts.get(*o).is_ok_and(|p| p.key == part.key));
                    let Some(o) = before else {
                        if part.ready && part.how != How::Blend {
                            commands.entity(n).insert(come(part.from * part.unit));
                        }
                        continue;
                    };
                    let was = parts.get(o).expect("it has just been found among the parts");
                    if was.sig == part.sig {
                        if let Ok(f) = fades.get(o) {
                            commands.entity(n).insert(Fade { rows: list(n, part.how), ..f.clone() });
                        }
                        continue;
                    }
                    changed = true;
                    let way = part.way(was);
                    if part.ready && part.how != How::Blend {
                        commands.entity(n).insert(come(way));
                    }
                    // The old piece moves over to the new page and leaves there.
                    hush(&mut commands, &trees.all(o));
                    let holds = part.how == How::Over && !part.ready;
                    let gone = match part.how {
                        How::Over => Fade::holds(if holds { WAIT } else { OVER }, now(o)),
                        How::Blend => Fade::goes(0.2, now(o)),
                        _ => {
                            let from = fades.get(o).ok().filter(|f| f.rows.is_none()).map_or(Vec2::ZERO, |f| f.off(f.share(0)));
                            Fade { off: [from, from - way * 0.4], ..Fade::goes(GO, now(o)) }
                        }
                    };
                    if let Some(node) = trees.taken_out(o) {
                        commands.entity(o).insert(node);
                    }
                    commands.entity(o).remove::<Part>().insert((gone, Ghost { key: part.key.clone(), how: part.how, holds }));
                    place(&mut commands, o, n, part.how);
                }
                // An open list that has been shut lies on the page itself.
                for &o in &had {
                    if let Ok(part) = parts.get(o)
                        && !met.contains(&part.key.as_str())
                        && trees.up(o) == Some(old)
                        && !has.is_empty()
                    {
                        hush(&mut commands, &trees.all(o));
                        commands.entity(o).remove::<Part>().insert((Fade::goes(GO, now(o)), Ghost { key: part.key.clone(), how: part.how, holds: false }));
                        commands.entity(root).add_child(o);
                    }
                }
                if !changed {
                    let of = |all: &[Entity]| all.iter().filter_map(|e| knobs.get(*e).ok().map(|k| (*e, *k))).collect::<Vec<_>>();
                    let (a, b) = (of(&had), of(&has));
                    if a.len() == b.len() {
                        for ((o, was), (n, is)) in a.into_iter().zip(b) {
                            if was.on != is.on {
                                let from = if is.on { -is.travel } else { is.travel };
                                commands.entity(n).insert(Fade::new(0.0, 0.16, [1.0, 1.0], [Vec2::new(from, 0.0), Vec2::ZERO]));
                            } else if let Ok(f) = fades.get(o) {
                                commands.entity(n).insert(f.clone());
                            }
                        }
                    }
                }
                commands.entity(old).despawn();
            }
        }
    }
}

/// The lamps and the words of the page drawn anew begin as they were lit on the
/// old one, so a light goes from one choice to the next.
#[allow(clippy::type_complexity)]
fn carry_lights(
    trees: &Trees,
    lights: &mut Query<(&mut ImageNode, Option<&Glow>, Has<Band>, Has<Lamp>), Or<(With<Glow>, With<Band>, With<Lamp>)>>,
    warm: &mut Query<&mut TextColor, With<Warm>>,
    had: &[Entity],
    has: &[Entity],
) {
    let name = |e: Entity, lights: &Query<(&mut ImageNode, Option<&Glow>, Has<Band>, Has<Lamp>), Or<(With<Glow>, With<Band>, With<Lamp>)>>| {
        let (img, glow, band, _) = lights.get(e).ok()?;
        let of = if glow.is_some() { trees.up(e)? } else { e };
        Some(((if glow.is_some() { 0u8 } else { 1 + u8::from(band) }, trees.words(of)), img.color.alpha()))
    };
    let mut lit: HashMap<(u8, String), VecDeque<f32>> = HashMap::new();
    for &e in had {
        if let Some((key, a)) = name(e, lights) {
            lit.entry(key).or_default().push_back(a);
        }
    }
    let mut now: HashMap<(u8, String), Vec<Entity>> = HashMap::new();
    for &e in has {
        if let Some((key, _)) = name(e, lights) {
            now.entry(key).or_default().push(e);
        }
    }
    for (key, all) in now {
        let Some(was) = lit.get(&key) else { continue };
        // Buttons without words are told apart by their order alone.
        if key.1.is_empty() && was.len() != all.len() {
            continue;
        }
        for (e, a) in all.into_iter().zip(was) {
            if let Ok((mut img, ..)) = lights.get_mut(e) {
                img.color.set_alpha(*a);
            }
        }
    }
    let mut inks: HashMap<String, VecDeque<Color>> = HashMap::new();
    for &e in had {
        if let (Ok(ink), Ok(t)) = (warm.get(e), trees.texts.get(e)) {
            inks.entry(t.0.clone()).or_default().push_back(ink.0);
        }
    }
    for &e in has {
        if let Ok(t) = trees.texts.get(e)
            && let Ok(mut ink) = warm.get_mut(e)
            && let Some(was) = inks.get_mut(&t.0).and_then(VecDeque::pop_front)
        {
            ink.0 = was;
        }
    }
}

/// How much slower everything goes, for whoever looks at it picture by picture.
fn slower() -> f32 {
    static SLOWER: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SLOWER.get_or_init(|| std::env::var("AA_UI_SLOWER").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0f32).max(0.1))
}

fn play(mut commands: Commands, time: Res<Time<Real>>, mut seen: ResMut<Seen>, mut fades: Query<(Entity, &mut Fade, Option<&mut BackgroundColor>)>, children: Query<&Children>, mut moved: Query<&mut UiTransform>) {
    if !seen.0.is_empty() {
        seen.0.clear();
    }
    // A slow frame, as when a page has just been drawn, skips nothing.
    let dt = time.delta_secs().min(0.034) / slower();
    let mut shift = |e: Entity, by: Vec2| {
        if let Ok(mut t) = moved.get_mut(e) {
            let want = Val2::px(by.x, by.y);
            if t.translation != want {
                t.translation = want;
            }
        }
    };
    let mut todo = Vec::new();
    for (e, mut f, ground) in &mut fades {
        if f.begun {
            f.t += dt;
        } else {
            f.begun = true;
        }
        let share = f.share(0);
        if f.rows.is_none() && f.off != [Vec2::ZERO; 2] {
            shift(e, f.off(share));
        }
        if let (Some([a, b]), Some(mut ground)) = (f.ground, ground) {
            ground.0.set_alpha(a + (b - a) * share);
        }
        let mut rows = 0;
        todo.push((e, f.seen(share)));
        while let Some((x, a)) = todo.pop() {
            *seen.0.entry(x).or_insert(1.0) *= a;
            let Ok(kids) = children.get(x) else { continue };
            if f.rows == Some(x) {
                rows = kids.len();
                for (i, k) in kids.iter().enumerate() {
                    let share = f.share(i);
                    shift(k, f.off(share));
                    todo.push((k, f.seen(share)));
                }
            } else {
                todo.extend(kids.iter().map(|k| (k, a)));
            }
        }
        if f.done(rows) {
            if f.last {
                commands.entity(e).try_despawn();
            } else {
                commands.entity(e).try_remove::<Fade>();
            }
        }
    }
}

/// The renderer keeps what does not change. What is on its way is handed over
/// anew each frame, and once more when it has arrived.
fn touch(seen: Res<Seen>, mut nodes: Query<(&mut UiGlobalTransform, Option<&mut BackgroundGradient>)>, mut shades: Local<EntityHashMap<[BackgroundGradient; 2]>>) {
    let mut before = std::mem::take(&mut *shades);
    for (e, a) in &seen.0 {
        let Ok((mut t, shade)) = nodes.get_mut(*e) else { continue };
        t.set_changed();
        // The renderer keeps its gradients to itself, so these are made fainter
        // here: as they are meant to be, and as they are shown.
        if let Some(mut shade) = shade {
            let full = match before.remove(e) {
                Some([full, shown]) if shown == *shade => full,
                _ => shade.clone(),
            };
            let shown = fainter(&full, *a);
            if *shade != shown {
                *shade = shown.clone();
            }
            shades.insert(*e, [full, shown]);
        }
    }
}

fn fainter(all: &BackgroundGradient, a: f32) -> BackgroundGradient {
    let mut all = all.clone();
    if a < 1.0 {
        let faint = |c: &mut Color| c.set_alpha(c.alpha() * a);
        for g in &mut all.0 {
            match g {
                Gradient::Linear(g) => g.stops.iter_mut().for_each(|s| faint(&mut s.color)),
                Gradient::Radial(g) => g.stops.iter_mut().for_each(|s| faint(&mut s.color)),
                Gradient::Conic(g) => g.stops.iter_mut().for_each(|s| faint(&mut s.color)),
            }
        }
    }
    all
}

/// Makes what is on its way as faint as it shall be. It has just been handed
/// over in its full strength, whatever it is made of.
fn dim(seen: Extract<Res<Seen>>, mut nodes: ResMut<ExtractedUiNodes>, mut shadows: ResMut<ExtractedBoxShadows>, mut slices: ResMut<ExtractedUiTextureSlices>) {
    for (e, a) in &seen.0 {
        let me = MainEntity::from(*e);
        if *a >= 1.0 || !nodes.changed.contains(&me) {
            continue;
        }
        if let Some((_, all)) = nodes.uinodes.get_mut(&me) {
            for node in all.values_mut() {
                match &mut node.item {
                    ExtractedUiItem::Node { color, .. } => color.alpha *= a,
                    ExtractedUiItem::Glyphs { glyphs } => glyphs.iter_mut().for_each(|g| g.color.alpha *= a),
                }
            }
        }
        if let Some((_, all)) = shadows.box_shadows.get_mut(&me) {
            all.values_mut().for_each(|s| s.color.alpha *= a);
        }
        if let Some((_, all)) = slices.slices.get_mut(&me) {
            all.values_mut().for_each(|s| s.color.alpha *= a);
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Seen>()
        .add_systems(PostUpdate, (play.before(UiSystems::Prepare), touch.after(UiSystems::PostLayout).after(UiSystems::Stack)));
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.add_systems(ExtractSchedule, dim.after(RenderUiSystems::ExtractInlineImages).after(RenderUiSystems::ExtractBoxShadows).after(RenderUiSystems::ExtractTextureSlice));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(key: &str, sig: u64, place: (i32, i32), how: How) -> Part {
        Part { key: key.into(), sig, place: IVec2::from(place), how, ready: true, wait: 0.0, from: Vec2::ZERO, unit: 1.0 }
    }

    fn run(world: &mut World) {
        let mut schedule = Schedule::default();
        schedule.add_systems(take_over);
        schedule.run(world);
    }

    /// A page with one piece on it.
    fn page(world: &mut World, piece: impl Bundle) -> (Entity, Entity, Entity) {
        let one = world.spawn((Node { position_type: PositionType::Absolute, ..default() }, Interaction::None, piece)).id();
        let stage = world.spawn(Node::default()).add_child(one).id();
        let root = world.spawn(Node::default()).add_child(stage).id();
        (root, stage, one)
    }

    #[test]
    fn a_changed_piece_leaves_on_the_new_page_while_the_new_one_comes() {
        let mut world = World::new();
        let (old, _, was) = page(&mut world, part("list", 1, (0, 0), How::Slide));
        let (new, stage, is) = page(&mut world, part("list", 2, (2, 0), How::Slide));
        world.entity_mut(new).insert(Move::Redrawn(old));
        run(&mut world);
        assert!(world.get_entity(old).is_err(), "the old page is gone");
        assert_eq!(world.get::<ChildOf>(was).map(|c| c.parent()), Some(stage));
        assert!(world.get::<Interaction>(was).is_none(), "nobody can click what leaves");
        let (go, come) = (world.get::<Fade>(was).unwrap(), world.get::<Fade>(is).unwrap());
        assert!(go.last && go.off[1].x < 0.0, "it goes to the left");
        assert!(!come.last && come.off[0].x > 0.0, "the next one comes from the right");
        assert!(world.get::<Interaction>(is).is_some());
    }

    #[test]
    fn a_piece_that_is_the_same_does_not_move() {
        let mut world = World::new();
        let (old, _, was) = page(&mut world, part("list", 1, (0, 0), How::Slide));
        let (new, _, is) = page(&mut world, part("list", 1, (0, 0), How::Slide));
        world.entity_mut(new).insert(Move::Redrawn(old));
        run(&mut world);
        assert!(world.get_entity(was).is_err() && world.get::<Fade>(is).is_none());
        // One that was on its way goes on from where it was.
        let (next, _, then) = page(&mut world, part("list", 1, (0, 0), How::Slide));
        world.entity_mut(is).insert(Fade { t: 0.1, begun: true, ..Fade::new(0.0, 0.3, [0.0, 1.0], [Vec2::ZERO; 2]) });
        world.entity_mut(next).insert(Move::Redrawn(new));
        run(&mut world);
        assert_eq!(world.get::<Fade>(then).map(|f| f.t), Some(0.1));
    }

    #[test]
    fn a_page_drawn_anew_while_it_opens_goes_on_opening() {
        let mut world = World::new();
        let mut page = || {
            let words = world.spawn((Node::default(), Text::new("Back"))).id();
            let scene = world.spawn(Node::default()).id();
            (world.spawn(Node::default()).add_children(&[words, scene]).id(), words)
        };
        let (old, new) = (page(), page());
        let half = |e: f32| Fade { t: 0.1, begun: true, ..Fade::new(e, 0.3, [0.0, 1.0], [Vec2::ZERO; 2]) };
        world.entity_mut(old.0).insert(half(0.0));
        world.entity_mut(old.1).insert(half(0.05));
        world.entity_mut(new.0).insert(Move::Redrawn(old.0));
        run(&mut world);
        for (e, wait) in [(new.0, 0.0), (new.1, 0.05)] {
            assert!(world.get::<Fade>(e).is_some_and(|f| f.t == 0.1 && f.wait == wait));
        }
    }

    #[test]
    fn an_old_picture_waits_until_the_new_one_has_been_read() {
        let mut world = World::new();
        let (old, _, was) = page(&mut world, part("picture", 1, (0, 0), How::Over));
        let (new, stage, _) = page(&mut world, part("picture", 2, (0, 0), How::Over).ready(false));
        world.entity_mut(new).insert(Move::Redrawn(old));
        run(&mut world);
        assert_eq!(world.get::<Fade>(was).unwrap().take, WAIT);
        assert_eq!(world.get::<Children>(stage).unwrap()[0], was, "it lies under the new one");
        let (next, stage, is) = page(&mut world, part("picture", 3, (0, 0), How::Over));
        world.entity_mut(next).insert(Move::Redrawn(new));
        run(&mut world);
        assert_eq!(world.get::<Fade>(was).unwrap().take, OVER);
        assert_eq!(world.get::<Children>(stage).unwrap().last(), Some(&is), "the new one lies over all others");
    }

    #[test]
    fn a_light_goes_on_from_the_page_before() {
        let mut world = World::new();
        let mut lamp = |world: &mut World, words: &str, on: bool, a: f32| {
            let t = world.spawn((Text::new(words), Warm { rest: Color::WHITE, hot: Color::WHITE }, TextColor(Color::WHITE.with_alpha(a)))).id();
            world.spawn((Node::default(), Lamp { on, flash: false }, ImageNode { color: Color::WHITE.with_alpha(a), ..default() })).add_child(t).id()
        };
        let (a, b) = (lamp(&mut world, "Allies", true, 1.0), lamp(&mut world, "Axis", false, 0.3));
        let old = world.spawn(Node::default()).add_children(&[a, b]).id();
        let (c, d) = (lamp(&mut world, "Allies", false, 0.0), lamp(&mut world, "Axis", true, 1.0));
        let new = world.spawn((Node::default(), Move::Redrawn(old))).add_children(&[c, d]).id();
        run(&mut world);
        let lit = |e: Entity| world.get::<ImageNode>(e).unwrap().color.alpha();
        assert_eq!((lit(c), lit(d)), (1.0, 0.3));
        assert!(world.get::<Fade>(new).is_none());
    }

    #[test]
    fn it_stays_dark_when_one_box_takes_the_place_of_another() {
        let mut world = World::new();
        let mut open = |dark: f32, what: Move| {
            let sheet = world.spawn((Node::default(), Text::new("Leave?"))).id();
            (world.spawn((Node::default(), BackgroundColor(Color::BLACK.with_alpha(dark)), what)).add_child(sheet).id(), sheet)
        };
        let (old, _) = open(0.8, Move::Leaves { take: 0.12, page: false });
        let (new, sheet) = open(0.6, Move::Opens { whole: 0.0, last: 14.0 });
        run(&mut world);
        assert_eq!(world.get::<BackgroundColor>(old).unwrap().0.alpha(), 0.0);
        let f = world.get::<Fade>(new).unwrap();
        assert!(f.seen == [1.0, 1.0] && f.ground == Some([0.8, 0.6]));
        assert_eq!(world.get::<Fade>(sheet).unwrap().seen, [0.0, 1.0]);
        // Alone, all of it comes.
        let (one, _) = {
            let sheet = world.spawn(Node::default()).id();
            (world.spawn((Node::default(), BackgroundColor(Color::BLACK), Move::Opens { whole: 0.0, last: 14.0 })).add_child(sheet).id(), sheet)
        };
        run(&mut world);
        assert_eq!(world.get::<Fade>(one).unwrap().seen, [0.0, 1.0]);
    }

    #[test]
    fn the_words_of_a_page_go_before_the_next_ones_come() {
        let mut world = World::new();
        let mut page = || {
            let (scene, words, foot) = (world.spawn(Node::default()).id(), world.spawn((Node::default(), Text::new("Back"))).id(), world.spawn((Node::default(), Text::new("Quit"))).id());
            let bar = world.spawn((Node::default(), BackgroundColor(Color::BLACK))).add_child(foot).id();
            (world.spawn((Node::default(), GlobalZIndex(45))).add_children(&[scene, words, bar]).id(), scene, words, bar, foot)
        };
        let (old, new) = (page(), page());
        world.entity_mut(new.0).insert(Move::Turned(old.0));
        run(&mut world);
        let fade = |e: Entity| world.get::<Fade>(e);
        assert!(world.get::<GlobalZIndex>(old.0).unwrap().0 == 44 && fade(old.0).unwrap().last);
        for e in [old.2, old.4] {
            assert!(fade(e).unwrap().seen[1] == 0.0 && fade(e).unwrap().take < TURN);
        }
        for e in [new.2, new.4] {
            assert!(fade(e).unwrap().seen[1] == 1.0 && fade(e).unwrap().wait > 0.0);
        }
        // The grounds go over into each other whole.
        assert!([old.1, old.3, new.1, new.3].into_iter().all(|e| fade(e).is_none()));
    }

    #[test]
    fn a_fade_ends_where_it_belongs() {
        let mut f = Fade::new(0.1, 0.2, [0.0, 1.0], [Vec2::X * 30.0, Vec2::ZERO]);
        assert_eq!((f.seen(f.share(0)), f.off(f.share(0))), (0.0, Vec2::X * 30.0));
        f.t = 0.2;
        assert!(f.seen(f.share(0)) > 0.5 && f.share(3) < f.share(0));
        f.t = 0.31;
        assert_eq!((f.seen(f.share(0)), f.off(f.share(0))), (1.0, Vec2::ZERO));
        assert!(f.done(1) && !f.done(9), "its last row is still coming");
    }
}
