//! Drawing the original effects: every effect quad of a frame (NIF sprites,
//! NiPSys particles, tracers) goes into one camera-sorted mesh drawn with
//! one premultiplied-alpha material over a texture array of the original
//! effect textures, the same scheme as the wgpu client's particles.wgsl
//! (alpha-blended, additive src-alpha/one and one/one particles share the
//! pipeline and the back-to-front order). Projected textures (scorch marks)
//! are terrain-conforming grids in a second mesh drawn before the particles.
//! Colours are the original's gamma-space values; the shader converts them
//! to linear for Bevy's sRGB target.
use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::storage::ShaderBuffer;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, Extent3d, TextureDataOrder, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension};
use bevy::shader::{Shader, ShaderRef};

pub const SHADER: Handle<Shader> = uuid_handle!("6c2d9a41-58e3-4f0b-a7c6-1e93b04d2f85");
/// Texture array layer size (the client resamples to 128; 256 keeps the
/// larger original explosion sheets sharper).
pub const LAYER_SIZE: u32 = 256;

/// Camera basis for camera-facing quads (render space).
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub back: Vec3,
    /// World size of one screen pixel at one metre (line widths).
    pub pixel: f32,
    /// `tan(vertical_fov / 2)` of the active camera projection (15 deg Legacy,
    /// 32..55 deg Modern).
    pub tan_half_y: f32,
    /// Viewport width / height aspect ratio (for widescreen weather culling).
    pub aspect: f32,
}

impl Default for View {
    fn default() -> Self {
        let tan_half_y = (crate::camera::FOV_DEG.to_radians() * 0.5).tan();
        Self { eye: Vec3::new(0.0, 100.0, 0.0), right: Vec3::X, up: Vec3::Y, back: Vec3::Z, pixel: 0.0005, tan_half_y, aspect: 16.0 / 9.0 }
    }
}

impl View {
    /// One of the Modern camera's wide views (32..55 deg), not the original's narrow one.
    pub fn is_wide(&self) -> bool {
        self.tan_half_y > 0.2
    }
    /// How strong a flash at `place` is: full on the screen, gone a little outside it.
    pub fn flash_strength(&self, place: Vec3) -> f32 {
        let r = place - self.eye;
        let ahead = -r.dot(self.back);
        if ahead <= 0.0 {
            return 0.0;
        }
        let y = r.dot(self.up).abs() / (ahead * self.tan_half_y);
        let x = r.dot(self.right).abs() / (ahead * self.tan_half_y * self.aspect);
        ((1.3 - x.max(y)) / 0.3).clamp(0.0, 1.0)
    }
}

/// The layer of a flash over the whole screen: no quad of the battle, `take_flash` hands it
/// to the interface, which lays it over everything the battle drew.
pub const FLASH_LAYER: u16 = u16::MAX;

/// Take the whole-screen flashes out of the quads; the strongest one's alpha.
pub fn take_flash(quads: &mut Vec<Quad>) -> f32 {
    let mut flash = 0.0_f32;
    quads.retain(|q| {
        let is_flash = q.layer == FLASH_LAYER;
        if is_flash {
            flash = flash.max(q.color[3]);
        }
        !is_flash
    });
    flash
}

#[test]
fn a_flash_is_full_anywhere_on_the_screen_in_every_shape_of_window() {
    for (w, h) in [(4.0, 3.0), (16.0, 10.0), (16.0, 9.0), (21.0, 9.0), (32.0, 9.0), (5.0, 4.0)] {
        for fov in [32.0_f32, 40.0, 55.0] {
            let turn = Quat::from_euler(EulerRot::YXZ, 0.7, -0.6, 0.0);
            let view = View {
                eye: Vec3::new(120.0, 45.0, -80.0),
                right: turn * Vec3::X,
                up: turn * Vec3::Y,
                back: turn * Vec3::Z,
                tan_half_y: (fov.to_radians() * 0.5).tan(),
                aspect: w / h,
                ..default()
            };
            assert!(view.is_wide());
            let camera = Transform::from_translation(view.eye).with_rotation(turn);
            let clip = Mat4::perspective_infinite_reverse_rh(fov.to_radians(), w / h, crate::camera::MODERN_NEAR) * camera.to_matrix().inverse();
            for (x, y) in [(0.0, 0.0), (-0.99, -0.99), (0.99, 0.99), (0.99, 0.0), (0.0, -0.99)] {
                let place = clip.inverse().project_point3(Vec3::new(x, y, 0.01));
                assert!(view.flash_strength(place) > 0.999, "{w}:{h} at {fov} deg: ({x}, {y})");
            }
            // well beside the screen, and behind the camera
            assert_eq!(view.flash_strength(clip.inverse().project_point3(Vec3::new(1.4, 0.0, 0.01))), 0.0);
            assert_eq!(view.flash_strength(view.eye + view.back * 60.0), 0.0);
        }
    }
    assert!(!View::default().is_wide());
}

/// One textured quad: corners in order 00, 10, 01, 11; colour in the
/// original's gamma space with alpha; blend 0 alpha, 1 additive
/// (src alpha, one), 2 additive (one, one).
#[derive(Clone, Copy, Debug)]
pub struct Quad {
    pub corners: [Vec3; 4],
    pub uv: [[f32; 2]; 4],
    pub color: [f32; 4],
    pub layer: u16,
    pub blend: u8,
    /// A particle with NiVertexColorProperty source 2, lighting 1.
    pub vertex_lit: bool,
    /// The previous quad belongs to this same unsplit NiParticleSystem draw.
    pub continues_system: bool,
}

impl Quad {
    /// A camera-facing particle of half-size `size`, rotated in the view plane.
    pub fn billboard(view: &View, pos: Vec3, size: f32, angle: f32, color: Vec4, layer: u16, blend: u8) -> Self {
        let (s, c) = angle.sin_cos();
        let mut corners = [Vec3::ZERO; 4];
        let mut uv = [[0.0; 2]; 4];
        for k in 0..4 {
            let fx = (k & 1) as f32;
            let fy = (k >> 1) as f32;
            let (sx, sy) = (fx * 2.0 - 1.0, fy * 2.0 - 1.0);
            let o = Vec2::new(c * sx - s * sy, s * sx + c * sy) * size;
            corners[k] = pos + view.right * o.x + view.up * o.y;
            uv[k] = [fx, 1.0 - fy];
        }
        Self { corners, uv, color: color.to_array(), layer, blend, vertex_lit: false, continues_system: false }
    }
    /// A streak from `tail` to `head`, `width` wide, facing the camera.
    pub fn streak(view: &View, tail: Vec3, head: Vec3, width: f32, color: [f32; 4], layer: u16, blend: u8) -> Self {
        let dir = head - tail;
        let to_cam = (view.eye - head).normalize_or_zero();
        let mut side = dir.cross(to_cam);
        if side.length_squared() < 1e-10 {
            side = view.up;
        }
        let side = side.normalize() * (width * 0.5);
        Self {
            corners: [tail - side, head - side, tail + side, head + side],
            uv: [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
            color,
            layer,
            blend,
            vertex_lit: false,
            continues_system: false,
        }
    }
    fn center(&self) -> Vec3 {
        (self.corners[0] + self.corners[3]) * 0.5
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct FxMaterial {
    #[texture(0, dimension = "2d_array")]
    #[sampler(1)]
    pub atlas: Handle<Image>,
    #[storage(2, read_only)]
    pub scene: Handle<ShaderBuffer>,
    #[storage(3, read_only)]
    pub layer_kinds: Handle<ShaderBuffer>,
    pub depth_bias: f32,
}

/// Tracers share the flat white layer with ribbons and the full-screen flash.
pub const WHITE_LAYER: u32 = 7;

/// Per-atlas table shared by the two draws. Frame numbers and layer order
/// can change with the data folder. Classify once, never in the quad loop.
/// Match particles.wesl. Leave UI, weather, lamps and unrecognised sheets alone.
pub fn layer_kind(name: &str) -> u32 {
    let path = name.replace('\\', "/").to_ascii_lowercase();
    let file = path.rsplit('/').next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    match stem {
        "tankdust" | "tankdust2" | "dirtsmoke" | "sand2" | "sandexplosion" => 2,
        "smoke1" | "whitesmoke01" | "blacksmoke01" | "smokeone" | "trailsmoke"
        | "airplaneenginesmoke" | "tankmuzzlesmoke" | "muzzle smoke" | "smoke flash"
        | "smoke-flash" | "mist" => 1,
        s if s.starts_with("embedded:effects_burningeffects_") && s.contains("smoke") => 1,
        "fire01" | "firetest" | "fireball2" | "flameb-01" | "airplaneenginefire"
        | "fire-flamethrowerstart" | "fire-explosion2" | "explosion" | "fire128x128" => 3,
        "muzzleflash" | "muzzleflash2" | "muzzle flash2" | "fireflash2" | "fire flash2"
        | "fire-mgheavy" | "radiationspark" => 4,
        "atomicscorch" => 5,
        s if s.starts_with("scorchmark") => 5,
        "lightbeam" => 6,
        _ => 0,
    }
}

#[test]
fn atlas_kinds_only_target_combat_effects() {
    assert_eq!(layer_kind(r"Effects\BurningEffects\smoke1.DDS"), 1);
    assert_eq!(layer_kind("embedded:effects_burningeffects_lingeringsmoke_1.png"), 1);
    assert_eq!(layer_kind("Shared/SharedTextures/DirtSmoke.dds"), 2);
    assert_eq!(layer_kind("Shared/SharedTextures/Fire01.dds"), 3);
    assert_eq!(layer_kind("Shared/SharedTextures/fireflash2.DDS"), 4);
    assert_eq!(layer_kind("Effects/scorchmarks/ScorchMarkS01.DDS"), 5);
    assert_eq!(layer_kind("Shared/SharedTextures/LightBeam.dds"), 6);
    for name in ["Effects/Selection/SelectedCircle.dds", "Effects/Headlight/Headlight.dds",
        "SpecialOps/Buildings/SmokeGrenade/Orangesmoke.dds", "Effects/SpecialOps/Resupply/Target.dds"] {
        assert_eq!(layer_kind(name), 0);
    }
}

impl Material for FxMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(SHADER)
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
    fn depth_bias(&self) -> f32 {
        self.depth_bias
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
    /// Effect quads are two-sided (NIF sprites, streaks, billboards).
    fn specialize(_: &MaterialPipeline, descriptor: &mut RenderPipelineDescriptor, _: &MeshVertexBufferLayoutRef, _: MaterialPipelineKey<Self>) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

pub fn add_render(app: &mut App) {
    app.add_plugins(MaterialPlugin::<FxMaterial>::default());
    let _ = app.world_mut().resource_mut::<Assets<Shader>>().insert(SHADER.id(), Shader::from_wesl(include_str!("particles.wesl"), "aa_bevy/effects/particles.wesl"));
}

/// Build the texture array from decoded RGBA layers (any size; resampled).
pub fn atlas_image(layers: &[image::RgbaImage]) -> Image {
    let n = layers.len().max(2) as u32;
    let mips = LAYER_SIZE.ilog2() + 1;
    let mut data = Vec::new();
    for i in 0..n as usize {
        let base = match layers.get(i) {
            Some(img) if img.width() == LAYER_SIZE && img.height() == LAYER_SIZE => img.clone(),
            Some(img) => image::imageops::resize(img, LAYER_SIZE, LAYER_SIZE, image::imageops::FilterType::Triangle),
            None => image::RgbaImage::from_pixel(LAYER_SIZE, LAYER_SIZE, image::Rgba([255, 255, 255, 255])),
        };
        let mut level = base;
        for m in 0..mips {
            data.extend_from_slice(level.as_raw());
            if m + 1 < mips {
                let s = (LAYER_SIZE >> (m + 1)).max(1);
                level = image::imageops::resize(&level, s, s, image::imageops::FilterType::Triangle);
            }
        }
    }
    let mut image = Image::new_uninit(
        Extent3d { width: LAYER_SIZE, height: LAYER_SIZE, depth_or_array_layers: n },
        TextureDimension::D2,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.data_order = TextureDataOrder::LayerMajor;
    image.texture_descriptor.mip_level_count = mips;
    image.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// A dynamic mesh rebuilt every frame from quads.
pub fn empty_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    write(&mut mesh, &[], None);
    mesh
}

/// Sort along the camera axis. NiDX9Renderer 0x88EA80 submits a particle
/// system as one draw in particle slot order. For these runs use one sort
/// depth at the centre of their position bounds (0x8E70F6 -> 0x89F5F0).
fn draw_runs(quads: &[Quad], axis: Vec3) -> Vec<(f32, u32, u32)> {
    let mut order = Vec::with_capacity(quads.len());
    let mut start = 0;
    while start < quads.len() {
        let mut end = start + 1;
        let mut lo = quads[start].center();
        let mut hi = lo;
        while end < quads.len() && quads[end].continues_system {
            let pos = quads[end].center();
            lo = lo.min(pos);
            hi = hi.max(pos);
            end += 1;
        }
        let depth = ((lo + hi) * 0.5).dot(axis);
        // All slots have exactly this depth. Sort once per system and
        // expand the contiguous interval only while writing vertices.
        order.push((depth, start as u32, end as u32));
        start = end;
    }
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    order
}

fn draw_order(quads: &[Quad], back: Option<Vec3>) -> impl Iterator<Item = (f32, u32)> + use<> {
    let runs = match back {
        Some(axis) => draw_runs(quads, axis),
        None => vec![(0., 0, quads.len() as u32)],
    };
    runs.into_iter().flat_map(|(depth, start, end)| (start..end).map(move |i| (depth, i)))
}

#[test]
fn a_particle_system_keeps_slot_order_at_its_own_depth() {
    let view = View::default();
    let particle = |z: f32| Quad::billboard(&view, Vec3::NEG_Z * z, 4., 0., Vec4::ONE, 0, 0);
    let mut quads = [particle(6.), particle(12.), particle(10.), particle(8.)];
    quads[1].continues_system = true;
    let order = draw_order(&quads, Some(view.back)).collect::<Vec<_>>();
    assert_eq!(order, [(-10., 2), (-9., 0), (-9., 1), (-8., 3)]);
}

#[test]
fn smoke_sorts_by_depth_and_preserves_coplanar_order() {
    let view = View::default();
    let smoke = |p| Quad::billboard(&view, p, 4.0, 0.0, Vec4::ONE, 0, 0);
    let quads = [smoke(Vec3::new(5.0, 0.0, -9.0)), smoke(Vec3::NEG_Z * 10.0), smoke(Vec3::NEG_Z * 9.0)];
    let order = |back| draw_order(&quads, back).map(|(_, i)| i).collect::<Vec<_>>();
    assert_eq!(order(Some(view.back)), [1, 0, 2]);
    assert_eq!(order(Some(Vec3::NEG_Z)), [0, 2, 1]);
    assert_eq!(order(None), [0, 1, 2]);
}

#[test]
fn sorting_runs_matches_sorting_each_slot_including_ties() {
    let view = View::default();
    let mut quads = Vec::new();
    for i in 0..513 {
        let center = Vec3::new((i % 11) as f32, 0., (i % 5) as f32);
        let mut q = Quad::billboard(&view, center, 2., 0., Vec4::ONE, 0, 0);
        q.continues_system = i % 13 != 0 && i % 7 != 0;
        quads.push(q);
    }
    for axis in [Vec3::X, Vec3::NEG_Z, Vec3::Y, Vec3::new(0.5, 0.25, -0.7)] {
        let mut expected = Vec::new();
        let mut start = 0;
        for end in 1..=quads.len() {
            if end < quads.len() && quads[end].continues_system {
                continue;
            }
            let mut min = quads[start].center();
            let mut max = min;
            for q in &quads[start + 1..end] {
                min = min.min(q.center());
                max = max.max(q.center());
            }
            let depth = ((min + max) * 0.5).dot(axis);
            expected.extend((start..end).map(|i| (depth, i as u32)));
            start = end;
        }
        expected.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        assert_eq!(draw_order(&quads, Some(axis)).collect::<Vec<_>>(), expected);
    }
}

/// Decals already contain triangles in draw order. The old quad path
/// repeated vertex 2 as vertex 3, then emitted a second, zero-area
/// triangle. Send just the original triangle with identical attributes.
pub(super) fn write_decals(mesh: &mut Mesh, decals: &[super::Decal], order: &[usize], origin: Vec3) {
    let n: usize = order.iter().map(|&i| decals[i].geometry.vertices.len()).sum();
    if n == 0 {
        write(mesh, &[], None);
        return;
    }
    let count: usize = order.iter().map(|&i| decals[i].geometry.indices.len()).sum();
    let mut indices = Vec::with_capacity(count);
    let mut positions = Vec::with_capacity(n);
    let mut uvs = Vec::with_capacity(n);
    let mut params = Vec::with_capacity(n);
    let mut colors = Vec::with_capacity(n);
    for &i in order {
        let d = &decals[i];
        let color = [d.color[0], d.color[1], d.color[2], super::decal_alpha(d)];
        let param = [d.layer as f32, if d.additive { 1.0 } else { 0.0 }];
        let base = positions.len() as u32;
        indices.extend(d.geometry.indices.iter().map(|&index| base + index));
        for v in &d.geometry.vertices {
            positions.push((v.pos - origin).to_array());
            uvs.push(v.uv);
            params.push(param);
            colors.push(color);
        }
    }
    *mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, params);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
}

/// Supply the camera's back vector for sorted particles, None for unsorted quads.
pub fn write(mesh: &mut Mesh, quads: &[Quad], back: Option<Vec3>) {
    let order = draw_order(quads, back);
    let n = quads.len().max(1);
    let mut positions = Vec::with_capacity(n * 4);
    let mut uvs = Vec::with_capacity(n * 4);
    let mut params = Vec::with_capacity(n * 4);
    let mut colors = Vec::with_capacity(n * 4);
    let mut indices = Vec::with_capacity(n * 6);
    for (_, i) in order {
        let q = &quads[i as usize];
        let base = positions.len() as u32;
        for k in 0..4 {
            positions.push(q.corners[k].to_array());
            uvs.push(q.uv[k]);
            params.push([q.layer as f32, q.blend as f32]);
            colors.push(q.color);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base + 1, base + 3, base + 2]);
    }
    if positions.is_empty() {
        // A degenerate triangle keeps the vertex layout valid.
        for _ in 0..3 {
            positions.push([0.0, -1.0e4, 0.0]);
            uvs.push([0.0, 0.0]);
            params.push([0.0, 0.0]);
            colors.push([0.0; 4]);
        }
        indices.extend_from_slice(&[0, 1, 2]);
    }
    // A fresh mesh: the extracted one no longer holds its main-world data.
    *mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, params);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
}
