// Mode C GPU Compute Culling + Stream Compaction + Indirect Draw Generation.
// Three entry points executed in one compute pass per view (main camera + directional shadow cascades):
//   1. `reset_batches`: initializes DrawIndexedIndirectArgs per batch, zeros compacted draws & stats.
//   2. `cull_and_compact`: per-instance frustum sphere test + pass/flag filtering -> atomic stream compaction.
//   3. `compact_draws`: compacts non-empty batches into bucket-contiguous indirect arrays for MDI / MDI-Count.

const FLAG_VISIBLE: u32 = 1u << 0u;
const FLAG_CAST_SHADOW: u32 = 1u << 1u;
const FLAG_SHADOW_ONLY: u32 = 1u << 5u;

const CULL_FLAG_USE_FIRST_INSTANCE: u32 = 1u << 0u;
const CULL_FLAG_COMPACT_BY_BUCKET: u32 = 1u << 1u;
const CULL_FLAG_COLLECT_STATS: u32 = 1u << 2u;
const CULL_FLAG_CLEAR_TAIL: u32 = 1u << 3u;

const NUM_MAIN_BUCKETS: u32 = 6u;
const NUM_SHADOW_BUCKETS: u32 = 4u;
const MAX_BUCKETS: u32 = 8u;

struct CullUniform {
    frustum: array<vec4<f32>, 6>,
    // x = instance_count, y = batch_count, z = pass_kind (0=main, 1=shadow), w = cull_flags
    counts: vec4<u32>,
    // Packed 8 bucket base offsets in compacted_indirect[]
    bucket_bases: array<vec4<u32>, 2>,
    // xy = optional Hi-Z dimensions, z = near, w = mip_count
    hiz_info: vec4<f32>,
};

struct GpuInstance {
    world_row0: vec4<f32>,
    world_row1: vec4<f32>,
    world_row2: vec4<f32>,
    bounds_sphere: vec4<f32>,
    tint_mul: vec4<f32>,
    tint_lirp: vec4<f32>,
    batch_id: u32,
    material_id: u32,
    flags: u32,
    anim_lod: u32,
    extra: vec4<f32>,
};

struct GpuBatchMeta {
    index_count: u32,
    first_index: u32,
    base_vertex: i32,
    base_instance_offset: u32,
    pso_bucket: u32,
    shadow_bucket: u32,
    texture_index: u32,
    material_id: u32,
};

struct AtomicDrawIndexedIndirectArgs {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};

struct DrawIndexedIndirectArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};

struct AtomicCullStats {
    visible_instances: atomic<u32>,
    culled_instances: atomic<u32>,
    active_batches: atomic<u32>,
    _pad: u32,
};

@group(0) @binding(0) var<uniform> cull: CullUniform;
@group(0) @binding(1) var<storage, read> instances: array<GpuInstance>;
@group(0) @binding(2) var<storage, read> batches: array<GpuBatchMeta>;
@group(0) @binding(3) var<storage, read_write> batch_indirect: array<AtomicDrawIndexedIndirectArgs>;
@group(0) @binding(4) var<storage, read_write> compacted_indirect: array<DrawIndexedIndirectArgs>;
@group(0) @binding(5) var<storage, read_write> bucket_draw_counts: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read_write> visible_indices: array<u32>;
@group(0) @binding(7) var<storage, read_write> stats: AtomicCullStats;

fn bucket_base(bucket: u32) -> u32 {
    let vec_idx = bucket >> 2u;
    let lane = bucket & 3u;
    let v = cull.bucket_bases[vec_idx];
    switch lane {
        case 0u: { return v.x; }
        case 1u: { return v.y; }
        case 2u: { return v.z; }
        default: { return v.w; }
    }
}

fn sphere_in_frustum(sphere: vec4<f32>) -> bool {
    let r = sphere.w;
    if r <= 0.0 {
        return false;
    }
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let p = cull.frustum[i];
        if dot(p.xyz, sphere.xyz) + p.w + r < 0.0 {
            return false;
        }
    }
    return true;
}

@compute
@workgroup_size(64)
fn reset_batches(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx == 0u && (cull.counts.w & CULL_FLAG_COLLECT_STATS) != 0u {
        atomicStore(&stats.visible_instances, 0u);
        atomicStore(&stats.culled_instances, 0u);
        atomicStore(&stats.active_batches, 0u);
    }
    if idx < MAX_BUCKETS && (cull.counts.w & CULL_FLAG_COMPACT_BY_BUCKET) != 0u {
        atomicStore(&bucket_draw_counts[idx], 0u);
    }
    let batch_count = cull.counts.y;
    if idx >= batch_count {
        return;
    }
    let batch = batches[idx];
    let use_first = (cull.counts.w & CULL_FLAG_USE_FIRST_INSTANCE) != 0u;
    batch_indirect[idx].index_count = batch.index_count;
    atomicStore(&batch_indirect[idx].instance_count, 0u);
    batch_indirect[idx].first_index = batch.first_index;
    batch_indirect[idx].base_vertex = batch.base_vertex;
    batch_indirect[idx].first_instance = select(0u, batch.base_instance_offset, use_first);

    // Only fixed-count MDI reads beyond the compacted prefix.
    if (cull.counts.w & CULL_FLAG_CLEAR_TAIL) != 0u {
        compacted_indirect[idx] = DrawIndexedIndirectArgs(0u, 0u, 0u, 0, 0u);
    }
}

@compute
@workgroup_size(64)
fn cull_and_compact(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx >= cull.counts.x {
        return;
    }
    let inst = instances[idx];
    if (inst.flags & FLAG_VISIBLE) == 0u {
        return;
    }

    let pass_kind = cull.counts.z;
    let batch_id = inst.batch_id;
    if batch_id >= cull.counts.y {
        return;
    }
    let batch = batches[batch_id];

    if pass_kind == 0u {
        // Main color pass: skip ShadowOnly helper meshes.
        if (inst.flags & FLAG_SHADOW_ONLY) != 0u || batch.pso_bucket >= NUM_MAIN_BUCKETS {
            return;
        }
    } else {
        // Directional shadow pass: only cast shadows if CAST_SHADOW or SHADOW_ONLY.
        if (inst.flags & (FLAG_CAST_SHADOW | FLAG_SHADOW_ONLY)) == 0u || batch.shadow_bucket >= NUM_SHADOW_BUCKETS {
            return;
        }
    }

    let collect_stats = (cull.counts.w & CULL_FLAG_COLLECT_STATS) != 0u;
    if !sphere_in_frustum(inst.bounds_sphere) {
        if collect_stats {
            atomicAdd(&stats.culled_instances, 1u);
        }
        return;
    }

    if collect_stats {
        atomicAdd(&stats.visible_instances, 1u);
    }
    let local_slot = atomicAdd(&batch_indirect[batch_id].instance_count, 1u);
    let out_slot = batch.base_instance_offset + local_slot;
    visible_indices[out_slot] = idx;
}

@compute
@workgroup_size(64)
fn compact_draws(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx >= cull.counts.y {
        return;
    }
    let count = atomicLoad(&batch_indirect[idx].instance_count);
    if count == 0u {
        return;
    }

    let pass_kind = cull.counts.z;
    let batch = batches[idx];
    let bucket = select(batch.shadow_bucket, batch.pso_bucket, pass_kind == 0u);
    let max_bucket = select(NUM_SHADOW_BUCKETS, NUM_MAIN_BUCKETS, pass_kind == 0u);
    if bucket >= max_bucket {
        return;
    }

    if (cull.counts.w & CULL_FLAG_COLLECT_STATS) != 0u {
        atomicAdd(&stats.active_batches, 1u);
    }
    if (cull.counts.w & CULL_FLAG_COMPACT_BY_BUCKET) == 0u {
        return;
    }

    let draw_slot = atomicAdd(&bucket_draw_counts[bucket], 1u);
    let dst = bucket_base(bucket) + draw_slot;
    compacted_indirect[dst] = DrawIndexedIndirectArgs(
        batch_indirect[idx].index_count,
        count,
        batch_indirect[idx].first_index,
        batch_indirect[idx].base_vertex,
        batch_indirect[idx].first_instance,
    );
}
