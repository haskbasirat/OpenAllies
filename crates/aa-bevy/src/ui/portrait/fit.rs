//! The UnitPortraitButton's ModelPortrait view. Character portraits take
//! their own NiCamera path and never go through this fit.
use super::super::datafile;
use super::{NifCamera, f, to_render, world_transform};
use aa_formats::nif::{NifFile, is_kind_of};
use aa_ui::fs::DataRoot;
use bevy::prelude::*;

/// Normal aspects in the supplied Units and Buildings files can override
/// either footprint axis. Shared models have a different folder and Thing ID.
pub(super) fn ground_size(data: &DataRoot, model: &str, id: &str) -> Option<Vec2> {
    let (folder, _) = model.rsplit_once('/')?.0.rsplit_once('/')?;
    let nodes = datafile::load(data, &format!("{folder}/{id}.tgi"));
    let thing = nodes.iter().find(|n| n.name.eq_ignore_ascii_case("Thing")
        && n.get("ids").is_some_and(|v| v.eq_ignore_ascii_case(id)))?;
    let value = thing.child("View")?.child("AspectNormal")?.get("ground_size")?;
    let (x, y) = value.split_once(',')?;
    Some(Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// The 0x878790 pass skips equipment, including children of an Eq node.
fn equipment(file: &NifFile, mut i: usize) -> bool {
    for _ in 0..64 {
        let fields = &file.objects[i].fields;
        if fields.links("extra_data_list").unwrap_or_default().iter()
            .filter_map(|&link| file.object(link))
            .any(|extra| ["extra_name", "string"].iter().any(|key| {
                extra.fields.string(key).flatten().is_some_and(|s| s.eq_ignore_ascii_case(b"Eq"))
            }))
        {
            return true;
        }
        let Some(parent) = file.parents[i] else { return false };
        i = parent;
    }
    false
}

/// 0x87AC5B and 0x878790 measure the largest |x| and |y| within 0.1
/// of the ground. This second pass includes shadow geometry, which the
/// converted colour meshes omit (e.g. the rear wheel of GERTruck).
fn footprint(file: &NifFile, min_height: f32) -> Vec2 {
    let floor = min_height.max(0.0);
    let mut extents = Vec2::ZERO;
    for (i, obj) in file.objects.iter().enumerate() {
        if !is_kind_of(obj.class, "NiTriBasedGeom") || obj.fields.u16("flags").unwrap_or(0) & 1 != 0
            || equipment(file, i)
        {
            continue;
        }
        let Some(vertices) = file.linked(i, "data").and_then(|data| file.objects[data].fields.f32s("vertices")) else { continue };
        let Some((rotation, scale, offset)) = world_transform(file, i) else { continue };
        for v in vertices.chunks_exact(3) {
            let p = offset + rotation * Vec3::new(f(v[0]), f(v[1]), f(v[2])) * scale;
            if p.z - floor < 0.1 {
                extents = extents.max(p.truncate().abs());
            }
        }
    }
    extents
}

/// 0x469AE0/0x469B00 select a positive aspect override or that axis of
/// the model's footprint. Retain the visible mesh height. With converted
/// art alone, keep the original mesh extents available as a fallback.
pub(super) fn bounds(file: Option<&NifFile>, min: Vec3, max: Vec3, ground: Vec2) -> (Vec3, Vec3) {
    let measured = file.map_or(Vec2::ZERO, |nif| footprint(nif, min.y));
    let axis = |value: f32, extent: f32| if value.is_finite() && value > 0.0 { value } else { extent };
    let x = axis(ground.x, measured.x);
    let z = axis(ground.y, measured.y);
    if x.max(z) > 0.0 {
        (Vec3::new(-x, min.y, -z), Vec3::new(x, max.y, z))
    } else {
        (min, max)
    }
}

pub(super) fn camera(min: Vec3, max: Vec3, size: UVec2) -> NifCamera {
    // The ModelVE camera uses the same 15° horizontal lens and 4:3
    // frustum as the scene (0x5EA17D -> 0x700E30, 0x6FE920).
    let horizontal = crate::camera::FOV_DEG.to_radians();
    let native_aspect = 4.0 / 3.0;
    let h = ((max.y - min.y) * 0.5).max(0.05);
    let r = min.x.abs().max(max.x.abs()).max(min.z.abs()).max(max.z.abs()).max(0.05);
    // 0x5EA730 computes the *distance* with the linear half-angle
    // FOV / (2 * right/top) and template_ve.tgi's default position.
    let half = horizontal / (2.0 * native_aspect);
    let pos = Vec3::new(1.0, -1.0, 1.0);
    let elevation = std::f32::consts::FRAC_PI_2 - (pos.x.hypot(pos.y) / pos.z).atan();
    let angle = std::f32::consts::PI - (h / r).atan() - half - elevation;
    let radius = r.hypot(h);
    let distance = radius * angle.sin() / half.sin();
    let dir = -to_render(pos).normalize();
    let eye = Vec3::Y * h - dir * distance;
    // 0x5EA3D0 centres a 4:3 viewport inside the actual VE rectangle.
    // Expand the lens on the spare axis to get the same pixel scale in
    // the full black render target without resizing it or stretching art.
    let aspect = size.x as f32 / size.y as f32;
    let fov = 2.0 * ((horizontal * 0.5).tan() / aspect.min(native_aspect)).atan();
    NifCamera {
        eye, dir, up: Vec3::Y, aspect, fov,
        near: (distance - radius * 2.0).max(0.05),
        far: distance + radius * 2.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_fits_on_the_shorter_axis_without_stretching() {
        let view = |w, h| camera(-Vec3::ONE, Vec3::ONE, UVec2::new(w, h));
        let focal = |c: NifCamera, height: f32| height * 0.5 / (c.fov * 0.5).tan();
        let normal = view(160, 120);
        let wide = view(240, 120);
        let tall = view(160, 200);
        assert_eq!(normal.eye, wide.eye);
        assert_eq!(normal.eye, tall.eye);
        assert!((focal(normal, 120.) - focal(wide, 120.)).abs() < 0.001);
        assert!((focal(normal, 120.) - focal(tall, 200.)).abs() < 0.001);
    }

    #[test]
    #[ignore = "requires the supplied vehicle and building assets"]
    fn truck_fits_the_original_widget_and_building_overrides_win() {
        let data = DataRoot::workspace_default();
        let path = "Units/GER/GERTruck/GERTruck.nif";
        let file = aa_formats::nif::load(&data.read(path).unwrap()).unwrap();
        let converted = DataRoot::new(DataRoot::reconstruction_dir().join("assets/converted/models"));
        let json = format!("{}.json", path.trim_end_matches(".nif"));
        let model: serde_json::Value = serde_json::from_slice(&converted.read(&json).unwrap()).unwrap();
        let mut points = Vec::new();
        for mesh in model["meshes"].as_array().unwrap() {
            for xyz in mesh["positions"].as_array().unwrap().chunks_exact(3) {
                points.push(Vec3::from_array(std::array::from_fn(|i| xyz[i].as_f64().unwrap() as f32)));
            }
        }
        let min = points.iter().copied().reduce(Vec3::min).unwrap();
        let max = points.iter().copied().reduce(Vec3::max).unwrap();
        let (lo, hi) = bounds(Some(&file), min, max, Vec2::ZERO);
        assert!((hi.z - 1.440166).abs() < 0.0001);
        let c = camera(lo, hi, UVec2::new(195, 135));
        let right = c.dir.cross(c.up).normalize();
        let up = right.cross(c.dir);
        let focal = 67.5 / (c.fov * 0.5).tan();
        let mut lo = Vec2::splat(f32::MAX);
        let mut hi = Vec2::splat(f32::MIN);
        for point in points {
            let d = point - c.eye;
            let pixel = Vec2::new(585.0, 799.5) + Vec2::new(d.dot(right), -d.dot(up)) * focal / d.dot(c.dir);
            lo = lo.min(pixel);
            hi = hi.max(pixel);
        }
        // A&A_0005 and A&A_0006 at 1600x900. Allow pixel rounding and filtering.
        assert!((lo - Vec2::new(513., 735.)).abs().max_element() < 2.0, "{lo:?}");
        assert!((hi - Vec2::new(656., 861.)).abs().max_element() < 2.0, "{hi:?}");
        let model = "Buildings/GBR/GBRBrigadeEngineer/GBRBrigadeEngineer.nif";
        let ground = ground_size(&data, model, "gbr_brigade_engineer").unwrap();
        assert_eq!(ground, Vec2::splat(4.0));
        let (_, hi) = bounds(None, min, max, ground);
        assert_eq!(hi, Vec3::new(4., max.y, 4.));
    }
}
