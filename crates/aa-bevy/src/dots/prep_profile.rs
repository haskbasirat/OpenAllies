//! Set AA_RENDER_PREP_PROFILE to a separate CSV path alongside AA_FRAME_PROFILE.
//! Frame is the source Update number from Bevy's FrameCount. The older frame
//! profile samples the last completed render at Last, usually two rows later
//! on a pipelined client. Join by the source frame for main-thread costs.
//!
//! Times are wall intervals at schedule boundaries. allocator_window_us is
//! inside assets_us and may include interleaved systems. The layout buckets
//! match typical UI, effects, track and terrain meshes, respectively, but
//! don't prove asset ownership. Byte counts are extracted payloads, before
//! any GPU throttling. DOTS writes happen later in PrepareResources.

use super::bridge::ExtractedDotsDelta;
use bevy::app::SubApp;
use bevy::diagnostic::FrameCount;
use bevy::prelude::*;
use bevy::render::{
    RenderSystems,
    mesh::{RenderMesh, allocator::allocate_and_free_meshes},
    render_asset::{ExtractedAssets, RenderAsset, prepare_assets},
    storage::GpuShaderBuffer,
    texture::GpuImage,
};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::mem::size_of_val;
use std::time::Instant;

const HEADER: &str = "frame,prep_us,commands_us,probe_us,assets_us,allocator_window_us,meshes_us,create_views_us,specialize_us,prepare_views_us,\
mesh_count,mesh_modified,mesh_removed,mesh_bytes,mesh_max_bytes,color_only_count,color_uv1_count,color_normal_count,normal_uv1_count,other_count,\
image_count,image_modified,image_bytes,storage_count,storage_bytes,dots_meshes,dots_mesh_bytes,dots_ranges,dots_instance_bytes,dots_batch_count,ui_bytes,fx_bytes,track_bytes,terrain_bytes,other_bytes";

pub(super) fn install(app: &mut SubApp) {
    let Some(path) = std::env::var_os("AA_RENDER_PREP_PROFILE").filter(|v| !v.is_empty()) else {
        return;
    };
    if std::env::var_os("AA_FRAME_PROFILE").as_ref() == Some(&path) {
        warn!("Choose a separate CSV path for AA_RENDER_PREP_PROFILE");
        return;
    }
    let file = match File::create(&path) {
        Ok(file) => file,
        Err(error) => {
            warn!("Cannot open render preparation log {path:?} ({error})");
            return;
        }
    };
    let mut output = BufWriter::with_capacity(64 * 1024, file);
    if let Err(error) = writeln!(output, "{HEADER}") {
        warn!("Cannot write render preparation log {path:?} ({error})");
        return;
    }
    use RenderSystems::*;
    app.insert_resource(PrepLog {
        output: Some(output),
        start: Instant::now(),
        row: Row::default(),
    })
    .add_systems(First, begin)
    .add_systems(
        bevy::render::Render,
        (
            inspect.after(ExtractCommands).before(PrepareAssets),
            allocator_begin
                .in_set(PrepareAssets)
                .before(allocate_and_free_meshes),
            allocator_end
                .in_set(PrepareAssets)
                .after(allocate_and_free_meshes)
                .before(prepare_assets::<RenderMesh>),
            mark::<2>.after(PrepareAssets).before(PrepareMeshes),
            mark::<3>.after(PrepareMeshes).before(CreateViews),
            mark::<4>.after(CreateViews).before(Specialize),
            mark::<5>.after(Specialize).before(PrepareViews),
            mark::<6>.after(PrepareViews).before(Queue),
            write_row.after(PostCleanup),
        )
            .chain_ignore_deferred(),
    );
}

#[derive(Resource)]
struct PrepLog {
    output: Option<BufWriter<File>>,
    start: Instant,
    row: Row,
}

#[derive(Default)]
struct Row {
    marks: [u64; 7],
    allocator: u64,
    counts: [u64; 25],
}

impl Row {
    fn write(&self, frame: u32, output: &mut impl Write) -> std::io::Result<()> {
        let [cmd, probe, assets, meshes, created, specialized, views] = self.marks;
        let spans = [
            views,
            cmd,
            probe - cmd,
            assets - probe,
            self.allocator,
            meshes - assets,
            created - meshes,
            specialized - created,
            views - specialized,
        ];
        write!(output, "{frame}")?;
        for n in spans.into_iter().chain(self.counts) {
            write!(output, ",{n}")?;
        }
        writeln!(output)
    }
}

fn begin(mut log: ResMut<PrepLog>) {
    log.row = Row::default();
    log.start = Instant::now();
}

fn mark<const N: usize>(mut log: ResMut<PrepLog>) {
    log.row.marks[N] = log.start.elapsed().as_micros() as u64;
}

fn allocator_begin(mut log: ResMut<PrepLog>) {
    log.row.allocator = log.start.elapsed().as_micros() as u64;
}

fn allocator_end(mut log: ResMut<PrepLog>) {
    log.row.allocator = log.start.elapsed().as_micros() as u64 - log.row.allocator;
}

fn mesh_bucket(mesh: &Mesh) -> usize {
    match (
        mesh.contains_attribute(Mesh::ATTRIBUTE_COLOR),
        mesh.contains_attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1),
    ) {
        (true, false, false) => 0,
        (true, false, true) => 1,
        (true, true, false) => 2,
        (false, true, true) => 3,
        _ => 4,
    }
}

// Bevy consumes extracted before PrepareMeshes, including the allocator
// that frees modified IDs and allocates fresh vertex and index ranges.
fn inspect(
    mut log: ResMut<PrepLog>,
    meshes: Res<ExtractedAssets<RenderMesh>>,
    images: Res<ExtractedAssets<GpuImage>>,
    buffers: Res<ExtractedAssets<GpuShaderBuffer>>,
    dots: Res<ExtractedDotsDelta>,
) {
    log.row.marks[0] = log.start.elapsed().as_micros() as u64;
    let mut buckets = [0; 5];
    let mut sizes = [0; 5];
    let (mut total, mut largest) = (0, 0);
    for (_, mesh) in &meshes.extracted {
        let bytes = RenderMesh::byte_len(mesh).unwrap_or_default() as u64;
        total += bytes;
        largest = largest.max(bytes);
        buckets[mesh_bucket(mesh)] += 1;
        sizes[mesh_bucket(mesh)] += bytes;
    }
    log.row.counts = [
        meshes.extracted.len() as u64,
        meshes.modified.len() as u64,
        meshes.removed.len() as u64,
        total,
        largest,
        buckets[0],
        buckets[1],
        buckets[2],
        buckets[3],
        buckets[4],
        images.extracted.len() as u64,
        images.modified.len() as u64,
        images
            .extracted
            .iter()
            .filter_map(|(_, image)| GpuImage::byte_len(image))
            .sum::<usize>() as u64,
        buffers.extracted.len() as u64,
        buffers
            .extracted
            .iter()
            .map(|(_, buffer)| buffer.buffer_size())
            .sum(),
        dots.pending_meshes.len() as u64,
        dots.pending_meshes
            .iter()
            .map(|m| size_of_val(m.vertices.as_slice()) + size_of_val(m.indices.as_slice()))
            .sum::<usize>() as u64,
        dots.dirty_instances.len() as u64,
        dots.dirty_instances
            .iter()
            .map(|s| size_of_val(s.instances.as_slice()))
            .sum::<usize>() as u64,
        dots.batch_update
            .as_ref()
            .map_or(0, |(batches, _)| batches.len() as u64),
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4],
    ];
    log.row.marks[1] = log.start.elapsed().as_micros() as u64;
}

fn write_row(mut log: ResMut<PrepLog>, frame: Res<FrameCount>) {
    let PrepLog { row, output, .. } = &mut *log;
    let Some(out) = output.as_mut() else { return };
    let result = row.write(frame.0, out).and_then(|()| {
        if frame.0.is_multiple_of(256) {
            out.flush()
        } else {
            Ok(())
        }
    });
    if let Err(error) = result {
        warn!("Stopping render preparation logging ({error})");
        *output = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_prep_mesh_counts_distinguish_common_dynamic_layouts() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::PrimitiveTopology;
        for (bucket, color, normal, uv1) in [
            (0, true, false, false),
            (1, true, false, true),
            (2, true, true, false),
            (3, false, true, true),
            (4, false, true, false),
        ] {
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32; 3]; 3]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0_f32; 2]; 3]);
            if color {
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; 3]);
            }
            if normal {
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0_f32; 3]; 3]);
            }
            if uv1 {
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0_f32; 2]; 3]);
            }
            assert_eq!(mesh_bucket(&mesh), bucket);
        }
    }

    #[test]
    fn render_prep_csv_separates_probe_and_nested_allocator_time() {
        let row = Row {
            marks: [5, 7, 17, 20, 22, 29, 30],
            allocator: 9,
            ..default()
        };
        let mut line = Vec::new();
        row.write(42, &mut line).unwrap();
        let line = String::from_utf8(line).unwrap();
        assert_eq!(line.split(',').count(), HEADER.split(',').count());
        assert!(line.starts_with("42,30,5,2,10,9,3,2,7,1,"));
    }
}
