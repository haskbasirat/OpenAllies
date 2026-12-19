//! Editor UI artwork and terrain metadata loaded from the installed original
//! `Data/UI/Editor/` and `Data/Terrain/` TGI files.
use crate::ui::{datafile, datafile::Node, gamedata};
use aa_ui::{
    draw::{Blend, DrawCmd, DrawKind, DrawList},
    layout::{Bounds, Rect},
    ui::Ui,
};
use std::collections::HashMap;

pub type Rgba = [f32; 4];

/// Art is resolved in the installed data tree just like other menu widgets.
/// No baked image paths or copies are carried in a saved scenario.
pub struct Image {
    pub path: String,
    pub size: (u32, u32),
}

impl Image {
    pub fn from(ui: &Ui, path: &str) -> Option<Self> {
        let root = &ui.store.root;
        let path = aa_ui::fs::resolve_resolution_path(path, ui.screen.width, |p| root.exists(p));
        let path = root.canonical(&path)?;
        let size = aa_ui::fs::image_size(&root.read(&path).ok()?)?;
        Some(Self { path, size })
    }

    pub fn draw(&self, ui: &Ui, list: &mut DrawList, r: Rect, uv: [f32; 4], tile: (bool, bool)) {
        let mut pieces = Vec::new();
        aa_ui::sprite::piece_quads(
            &mut pieces,
            Some(&self.path),
            Some(self.size),
            r,
            uv,
            tile,
            &aa_ui::sprite::PieceStyle {
                color: [1.; 4],
                blend: Blend::Alpha,
            },
            ui.screen,
            ui.reference,
            ui.precision,
        );
        list.commands.extend(pieces.into_iter().map(|q| DrawCmd {
            widget: "TerrainEditor".into(),
            ve: String::new(),
            kind: DrawKind::Quad(q),
        }));
    }
}

/// Toggle icon button loaded from an original editor TGI widget definition.
pub struct IconButton {
    pub bounds: Bounds,
    pub images: [Option<Image>; 2],
    pub tooltip: String,
}

impl IconButton {
    fn read(ui: &Ui, group: &Node, name: &str) -> Option<Self> {
        let node = group.child(name)?;
        let view = node.child("View")?;
        let mut bounds = Bounds::default();
        if !aa_ui::layout::parse_bounds(
            &mut bounds,
            view.get("L")?,
            view.get("T")?,
            view.get("R")?,
            view.get("B")?,
        ) {
            return None;
        }
        let images = ["UNSELECTED", "SELECTED"].map(|state| {
            let child = view.children_named("Child").find(|c| {
                c.get("when")
                    .is_some_and(|w| w == state || w.starts_with(&format!("{state} +")))
            })?;
            Image::from(ui, child.get("texture")?)
        });
        Some(Self {
            bounds,
            images,
            tooltip: ui.strings.resolve(node.get("ToolTip").unwrap_or("")),
        })
    }
}

pub struct Variation {
    pub name: String,
    pub texture: Option<String>,
    pub color: Option<Rgba>,
    pub max_depth: f32,
}

pub struct EditorArt {
    pub header: [Option<Image>; 2],
    pub panel: [Option<Image>; 6],
    /// `[CircleBrushButton, SquareBrushButton]` from `layer_terrain.tgi`.
    pub shapes: [Option<IconButton>; 2],
    /// `[Paint, Raise, Lower, Plateau, Smooth]` from `layer_terrain.tgi` `PaintModeWidget`.
    pub paint_modes: [Option<IconButton>; 5],
    pub variations: HashMap<String, Variation>,
    pub brush_label: String,
    pub size_label: String,
    pub strength_label: String,
    pub slope_label: String,
    pub terrain_tab_label: String,
    pub actors_tab_label: String,
    pub add_noise_label: String,
}

impl EditorArt {
    pub fn load(ui: &Ui) -> Self {
        let root = &ui.store.root;
        let header = datafile::load(root, "UI/Editor/menu_panel.tgi");
        let header = ["ends_texture", "center_texture"]
            .map(|field| Image::from(ui, header.first()?.child("View")?.get(field)?));
        let templates = datafile::load(root, "UI/Editor/editor_templates.tgi");
        let panel = [
            "corners_texture",
            "left_border_texture",
            "right_border_texture",
            "top_border_texture",
            "bottom_border_texture",
            "center_texture",
        ]
        .map(|field| {
            let group = templates
                .iter()
                .find(|n| n.args.first().is_some_and(|v| v == "EditorBackgroundPanelGroupVE"))?;
            Image::from(ui, group.child("Child")?.get(field)?)
        });
        let layer = datafile::load(root, "UI/Editor/layer_terrain.tgi");
        let layer = layer.first();
        let shape_group = layer.and_then(|n| n.child("BrushShapeWidget"));
        let shapes =
            ["CircleBrushButton", "SquareBrushButton"].map(|b| IconButton::read(ui, shape_group?, b));
        let mode_group = layer.and_then(|n| n.child("PaintModeWidget"));
        let paint_modes = [
            "PaintTerrainButton",
            "RaiseHeightmapButton",
            "LowerHeightmapButton",
            "PlateauHeightmapButton",
            "SmoothHeightmapButton",
        ]
        .map(|b| IconButton::read(ui, mode_group?, b));

        let label_from = |node_name: &str, fallback: &str| {
            ui.strings.resolve(
                layer
                    .and_then(|n| n.child(node_name)?.child("Label")?.get("text"))
                    .unwrap_or(fallback),
            )
        };
        let brush_label = ui.strings.resolve(
            shape_group
                .and_then(|g| g.child("View")?.child("Child")?.get("text"))
                .unwrap_or("Brush Type"),
        );
        let size_label = label_from("BrushSizeLabel", "Size");
        let strength_label = label_from("BrushStrengthLabel", "Strength");
        let slope_label = label_from("SlopeFalloffLabel", "Slope");
        let terrain_tab_label = ui.strings.resolve("#menu_panel_ItemEntry_text_3");
        let actors_tab_label = ui.strings.resolve("#menu_panel_ItemEntry_text_4");
        let add_noise_label = ui.strings.resolve("#menu_panel_ItemEntry_text_19");

        let mut variations = HashMap::new();
        for path in gamedata::files_with(root, "Terrain", ".tgi", true) {
            let Some((folder, _)) = path.rsplit_once('/') else {
                continue;
            };
            for terrain in datafile::load(root, &path)
                .iter()
                .filter(|n| n.name.eq_ignore_ascii_case("Terrain"))
            {
                let max_depth = terrain
                    .get("max_depth")
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .unwrap_or(3.0);
                for v in terrain.children_named("Variation") {
                    let Some(id) = v.get("IDS") else {
                        continue;
                    };
                    let name = v
                        .get("name")
                        .and_then(|k| ui.strings.get(k.trim_start_matches('#')))
                        .unwrap_or(id);
                    let texture = v
                        .get("texture")
                        .and_then(|p| root.canonical(&format!("{folder}/{p}")));
                    let color = v
                        .get("terrain_color")
                        .or_else(|| terrain.get("terrain_color"))
                        .and_then(|rgb| {
                            let mut values = rgb.split(',').map(|n| n.trim().parse::<f32>().ok());
                            Some([values.next()??, values.next()??, values.next()??, 1.])
                        });
                    variations.insert(
                        id.to_ascii_lowercase(),
                        Variation {
                            name: name.to_owned(),
                            texture,
                            color,
                            max_depth,
                        },
                    );
                }
            }
        }
        Self {
            header,
            panel,
            shapes,
            paint_modes,
            variations,
            brush_label,
            size_label,
            strength_label,
            slope_label,
            terrain_tab_label,
            actors_tab_label,
            add_noise_label,
        }
    }

    /// One `EditorBackgroundPanelGroupVE` box (a layer panel's frame).
    pub fn panel_box(&self, ui: &Ui, list: &mut DrawList, panel: Rect) {
        use aa_ui::sprite::{NINE_SLICE_PIECES, nine_slice_rects};
        let sizes = self.panel.each_ref().map(|tex| tex.as_ref().map(|t| t.size));
        let rects = nine_slice_rects(panel, sizes);
        for ((i, uv, tx, ty), r) in NINE_SLICE_PIECES.into_iter().zip(rects) {
            if let Some(t) = &self.panel[i] {
                t.draw(ui, list, r, uv, (tx, ty));
            }
        }
    }

    pub fn background(&self, ui: &Ui, list: &mut DrawList, header: Rect, panel: Rect) {
        use aa_ui::sprite::{NINE_SLICE_PIECES, directional_pieces, nine_slice_rects};
        let sizes = self.panel.each_ref().map(|tex| tex.as_ref().map(|t| t.size));
        let rects = nine_slice_rects(panel, sizes);
        for ((i, uv, tx, ty), r) in NINE_SLICE_PIECES.into_iter().zip(rects) {
            if let Some(t) = &self.panel[i] {
                t.draw(ui, list, r, uv, (tx, ty));
            }
        }
        let ends = self.header[0].as_ref().map(|t| t.size);
        for (i, r, uv, tx, ty) in directional_pieces(header, ends, true) {
            if let Some(t) = &self.header[i] {
                t.draw(ui, list, r, uv, (tx, ty));
            }
        }
    }
}
