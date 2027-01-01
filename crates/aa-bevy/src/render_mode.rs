//! Selectable rendering modes (Modes A/B/C/D), Bevy 0.20.1 GPU preprocessing /
//! indirect rendering integration, hardware capability detection with automatic
//! cross-platform fallbacks, and adaptive hybrid workload selection.
//!
//! Environment controls:
//! - `AA_RENDER_MODE=cpu|bevy_gpu|custom_gpu|hybrid`
//! - `AA_OCCLUSION_CULLING=off|shadow|camera` (Mode B optional Hi-Z culling; default `off`)
//! - `AA_NO_CPU_CULLING=1|0` (Mode B GPU-only culling toggle; default `0` — CPU+GPU dual culling is +12–15% faster on large maps)
//! - `AA_HYBRID_THRESHOLD=<u32>` (Mode D instance threshold to engage GPU path)
//! - `AA_WGPU_INDIRECT_VALIDATION=1` (force wgpu indirect-call validation on Vulkan/Metal)
//! - `AA_FAST_RENDER_SUBMIT=0` (disable 1-submit `fast_render_system` optimization)
//! - `AA_SKIP_LATE_SHADOW_PASS=0` (disable gating of unused `LATE_SHADOW_PASS`)

use bevy::camera::NormalizedRenderTarget;
use bevy::camera::visibility::NoCpuCulling;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::ecs::system::SystemState;
use bevy::light::DirectionalLight;
use bevy::light::cluster::GlobalClusterSettings;
use bevy::mesh::Mesh3d;
use bevy::pbr::{
    EARLY_SHADOW_PASS, LATE_SHADOW_PASS, late_prepass_build_indirect_parameters,
    main_build_indirect_parameters, per_view_shadow_pass,
};
use bevy::prelude::*;
use bevy::render::batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport};
use bevy::render::camera::ExtractedCamera;
use bevy::render::gpu_readback::Readback;
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::render::render_resource::{DownlevelFlags, PipelineCache, WgpuFeatures};
use bevy::render::renderer::{
    RenderAdapter, RenderAdapterInfo, RenderDevice, RenderGraph, RenderQueue, render_system,
};
use bevy::render::settings::{Backends, InstanceFlags, WgpuSettings};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::screenshot::Screenshot;
use bevy::render::view::{ExtractedWindow, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

use crate::camera::RtsCamera;
use crate::session::{AppState, Battle};

/// Default Mode D (Hybrid) instance threshold to switch from CPU batching to
/// GPU-driven rendering (`dots::DotsRenderPlugin`). Tunable via `AA_HYBRID_THRESHOLD`
/// and refined from Phase 5 multi-scenario benchmarks.
pub const DEFAULT_HYBRID_ENTER_THRESHOLD: u32 = 160;

fn env_is_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|v| {
            let trimmed = v.trim();
            !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("0")
                && !trimmed.eq_ignore_ascii_case("false")
                && !trimmed.eq_ignore_ascii_case("off")
                && !trimmed.eq_ignore_ascii_case("no")
        })
        .unwrap_or(false)
}

fn env_is_disabled(name: &str) -> bool {
    std::env::var(name)
        .map(|v| {
            let trimmed = v.trim();
            trimmed == "0"
                || trimmed.eq_ignore_ascii_case("false")
                || trimmed.eq_ignore_ascii_case("off")
                || trimmed.eq_ignore_ascii_case("no")
        })
        .unwrap_or(false)
}

const VK_API_VERSION_1_1: u32 = (1 << 22) | (1 << 12);
const VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: u32 = 1;
const VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU: u32 = 2;
const VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU: u32 = 3;

/// Returns `true` when a Vulkan physical device is a Vulkan 1.1+ hardware GPU
/// (integrated, discrete, or virtualized hardware GPU — rejecting Vulkan 1.0
/// and CPU software renderers like llvmpipe/SwiftShader so those fall back to
/// `Backends::all()` / DX12).
fn is_hardware_vulkan_device(api_version: u32, device_type: u32) -> bool {
    api_version >= VK_API_VERSION_1_1
        && matches!(
            device_type,
            VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU
                | VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
                | VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU
        )
}

#[cfg(target_os = "windows")]
fn windows_has_hardware_vulkan() -> bool {
    use core::ffi::{CStr, c_char, c_void};
    use core::ptr;

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const VK_SUCCESS: i32 = 0;
    const VK_INCOMPLETE: i32 = 5;
    const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
    const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
    const VK_QUEUE_GRAPHICS_BIT: u32 = 0x0000_0001;

    type HModule = *mut c_void;
    type FarProc = *const c_void;
    type VkInstance = *mut c_void;
    type VkPhysicalDevice = *mut c_void;

    #[repr(C)]
    struct VkApplicationInfo {
        s_type: u32,
        p_next: *const c_void,
        p_application_name: *const c_char,
        application_version: u32,
        p_engine_name: *const c_char,
        engine_version: u32,
        api_version: u32,
    }

    #[repr(C)]
    struct VkInstanceCreateInfo {
        s_type: u32,
        p_next: *const c_void,
        flags: u32,
        p_application_info: *const VkApplicationInfo,
        enabled_layer_count: u32,
        pp_enabled_layer_names: *const *const c_char,
        enabled_extension_count: u32,
        pp_enabled_extension_names: *const *const c_char,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VkExtensionProperties {
        extension_name: [c_char; 256],
        spec_version: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VkQueueFamilyProperties {
        queue_flags: u32,
        queue_count: u32,
        timestamp_valid_bits: u32,
        min_image_transfer_granularity: [u32; 3],
    }

    type PfnVkGetInstanceProcAddr =
        unsafe extern "system" fn(VkInstance, *const c_char) -> *const c_void;
    type PfnVkEnumerateInstanceVersion = unsafe extern "system" fn(*mut u32) -> i32;
    type PfnVkEnumerateInstanceExtensionProperties =
        unsafe extern "system" fn(*const c_char, *mut u32, *mut VkExtensionProperties) -> i32;
    type PfnVkCreateInstance =
        unsafe extern "system" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> i32;
    type PfnVkDestroyInstance = unsafe extern "system" fn(VkInstance, *const c_void);
    type PfnVkEnumeratePhysicalDevices =
        unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> i32;
    type PfnVkGetPhysicalDeviceProperties =
        unsafe extern "system" fn(VkPhysicalDevice, *mut c_void);
    type PfnVkEnumerateDeviceExtensionProperties = unsafe extern "system" fn(
        VkPhysicalDevice,
        *const c_char,
        *mut u32,
        *mut VkExtensionProperties,
    ) -> i32;
    type PfnVkGetPhysicalDeviceQueueFamilyProperties =
        unsafe extern "system" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(lp_lib_file_name: *const u16, h_file: *mut c_void, dw_flags: u32)
            -> HModule;
        fn GetProcAddress(h_module: HModule, lp_proc_name: *const c_char) -> FarProc;
        fn FreeLibrary(h_lib_module: HModule) -> i32;
    }

    struct LibGuard(HModule);
    impl Drop for LibGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = FreeLibrary(self.0);
                }
            }
        }
    }

    struct InstanceGuard {
        instance: VkInstance,
        destroy: PfnVkDestroyInstance,
    }
    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            if !self.instance.is_null() {
                unsafe {
                    (self.destroy)(self.instance, ptr::null());
                }
            }
        }
    }

    fn has_extension(exts: &[VkExtensionProperties], want: &CStr) -> bool {
        exts.iter().any(|ext| {
            let bytes: &[u8] = unsafe {
                core::slice::from_raw_parts(ext.extension_name.as_ptr().cast::<u8>(), 256)
            };
            let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            &bytes[..nul] == want.to_bytes()
        })
    }

    // Load vulkan-1.dll strictly from System32 so no untrusted local DLL is loaded.
    let dll_name: Vec<u16> = "vulkan-1.dll\0".encode_utf16().collect();
    let module = unsafe { LoadLibraryExW(dll_name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return false;
    }
    let _lib = LibGuard(module);

    let gipa_ptr = unsafe { GetProcAddress(module, c"vkGetInstanceProcAddr".as_ptr()) };
    if gipa_ptr.is_null() {
        return false;
    }
    let get_instance_proc_addr: PfnVkGetInstanceProcAddr = unsafe { core::mem::transmute(gipa_ptr) };

    macro_rules! load_vk {
        ($inst:expr, $name:literal, $ty:ty) => {{
            let p = unsafe { get_instance_proc_addr($inst, $name.as_ptr()) };
            if p.is_null() {
                return false;
            }
            unsafe { core::mem::transmute::<*const c_void, $ty>(p) }
        }};
    }

    // Require Vulkan loader >= 1.1 (wgpu 30 targets Vulkan 1.1+ features).
    let enum_ver = load_vk!(ptr::null_mut(), c"vkEnumerateInstanceVersion", PfnVkEnumerateInstanceVersion);
    let mut loader_version = 0u32;
    if unsafe { enum_ver(&mut loader_version) } != VK_SUCCESS || loader_version < VK_API_VERSION_1_1 {
        return false;
    }

    // Verify Win32 presentation extensions are advertised by the loader/ICD.
    let enum_inst_exts = load_vk!(
        ptr::null_mut(),
        c"vkEnumerateInstanceExtensionProperties",
        PfnVkEnumerateInstanceExtensionProperties
    );
    let mut ext_count = 0u32;
    if unsafe { enum_inst_exts(ptr::null(), &mut ext_count, ptr::null_mut()) } != VK_SUCCESS
        || ext_count == 0
    {
        return false;
    }
    let mut inst_exts = vec![
        VkExtensionProperties {
            extension_name: [0; 256],
            spec_version: 0,
        };
        ext_count as usize
    ];
    let ext_res = unsafe { enum_inst_exts(ptr::null(), &mut ext_count, inst_exts.as_mut_ptr()) };
    if ext_res != VK_SUCCESS && ext_res != VK_INCOMPLETE {
        return false;
    }
    inst_exts.truncate(ext_count as usize);
    if !has_extension(&inst_exts, c"VK_KHR_surface")
        || !has_extension(&inst_exts, c"VK_KHR_win32_surface")
    {
        return false;
    }

    // Create a minimal Vulkan 1.1 probe instance with Win32 surface extensions.
    let create_instance = load_vk!(ptr::null_mut(), c"vkCreateInstance", PfnVkCreateInstance);
    let app_info = VkApplicationInfo {
        s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
        p_next: ptr::null(),
        p_application_name: c"OpenAlliesProbe".as_ptr(),
        application_version: 1,
        p_engine_name: c"OpenAllies".as_ptr(),
        engine_version: 1,
        api_version: VK_API_VERSION_1_1,
    };
    let req_exts = [c"VK_KHR_surface".as_ptr(), c"VK_KHR_win32_surface".as_ptr()];
    let create_info = VkInstanceCreateInfo {
        s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        p_application_info: &app_info,
        enabled_layer_count: 0,
        pp_enabled_layer_names: ptr::null(),
        enabled_extension_count: req_exts.len() as u32,
        pp_enabled_extension_names: req_exts.as_ptr(),
    };
    let mut instance: VkInstance = ptr::null_mut();
    if unsafe { create_instance(&create_info, ptr::null(), &mut instance) } != VK_SUCCESS
        || instance.is_null()
    {
        return false;
    }
    let destroy_instance = load_vk!(instance, c"vkDestroyInstance", PfnVkDestroyInstance);
    let _inst_guard = InstanceGuard {
        instance,
        destroy: destroy_instance,
    };

    let enum_devices = load_vk!(instance, c"vkEnumeratePhysicalDevices", PfnVkEnumeratePhysicalDevices);
    let get_props = load_vk!(instance, c"vkGetPhysicalDeviceProperties", PfnVkGetPhysicalDeviceProperties);
    let enum_dev_exts = load_vk!(
        instance,
        c"vkEnumerateDeviceExtensionProperties",
        PfnVkEnumerateDeviceExtensionProperties
    );
    let get_queue_props = load_vk!(
        instance,
        c"vkGetPhysicalDeviceQueueFamilyProperties",
        PfnVkGetPhysicalDeviceQueueFamilyProperties
    );

    let mut dev_count = 0u32;
    if unsafe { enum_devices(instance, &mut dev_count, ptr::null_mut()) } != VK_SUCCESS
        || dev_count == 0
    {
        return false;
    }
    let mut devices = vec![ptr::null_mut(); dev_count as usize];
    let dev_res = unsafe { enum_devices(instance, &mut dev_count, devices.as_mut_ptr()) };
    if dev_res != VK_SUCCESS && dev_res != VK_INCOMPLETE {
        return false;
    }
    devices.truncate(dev_count as usize);

    // Oversized 8-byte-aligned buffer for VkPhysicalDeviceProperties (824 B in spec).
    let mut props_buf = [0u64; 256];
    for dev in devices {
        if dev.is_null() {
            continue;
        }
        props_buf.fill(0);
        unsafe { get_props(dev, props_buf.as_mut_ptr().cast::<c_void>()) };
        let words = unsafe { core::slice::from_raw_parts(props_buf.as_ptr().cast::<u32>(), 8) };
        let api_version = words[0];
        let device_type = words[4];
        if !is_hardware_vulkan_device(api_version, device_type) {
            continue;
        }

        // Require at least one graphics queue family.
        let mut q_count = 0u32;
        unsafe { get_queue_props(dev, &mut q_count, ptr::null_mut()) };
        if q_count == 0 {
            continue;
        }
        let mut queues = vec![
            VkQueueFamilyProperties {
                queue_flags: 0,
                queue_count: 0,
                timestamp_valid_bits: 0,
                min_image_transfer_granularity: [0; 3],
            };
            q_count as usize
        ];
        unsafe { get_queue_props(dev, &mut q_count, queues.as_mut_ptr()) };
        if !queues
            .iter()
            .any(|q| q.queue_count > 0 && (q.queue_flags & VK_QUEUE_GRAPHICS_BIT) != 0)
        {
            continue;
        }

        // Require VK_KHR_swapchain so the device can present to a window surface.
        let mut d_ext_count = 0u32;
        if unsafe { enum_dev_exts(dev, ptr::null(), &mut d_ext_count, ptr::null_mut()) }
            != VK_SUCCESS
            || d_ext_count == 0
        {
            continue;
        }
        let mut d_exts = vec![
            VkExtensionProperties {
                extension_name: [0; 256],
                spec_version: 0,
            };
            d_ext_count as usize
        ];
        let d_res = unsafe { enum_dev_exts(dev, ptr::null(), &mut d_ext_count, d_exts.as_mut_ptr()) };
        if d_res != VK_SUCCESS && d_res != VK_INCOMPLETE {
            continue;
        }
        d_exts.truncate(d_ext_count as usize);
        if has_extension(&d_exts, c"VK_KHR_swapchain") {
            return true;
        }
    }

    false
}

#[cfg(not(target_os = "windows"))]
fn windows_has_hardware_vulkan() -> bool {
    false
}

/// Pure, cross-platform selector for `WgpuSettings::backends` and `instance_flags`.
///
/// Phase 3 profiling showed that leaving `Backends::DX12` in `WgpuSettings::backends`
/// forces Bevy to keep `InstanceFlags::VALIDATION_INDIRECT_CALL` enabled even when
/// Vulkan is selected on Windows, adding ~56.5 us/frame (and GPU validation compute
/// dispatches) to MDI workloads. Selecting `Backends::VULKAN` on Windows x86_64 ONLY
/// when a live Vulkan 1.1+ hardware physical device with Win32 surface, swapchain,
/// and graphics queue is confirmed (and not forcing a fallback/named adapter) avoids
/// DX12's slower path and safely strips indirect-call validation while preserving
/// automatic DX12 fallback on Windows ARM64, stale/headless `vulkan-1.dll` systems,
/// software adapters, and explicit `WGPU_BACKEND=dx12`.
pub fn resolve_wgpu_backends_and_flags(
    env_backends: Option<Backends>,
    force_fallback_adapter: bool,
    target_os: &str,
    target_arch: &str,
    has_hardware_vulkan: bool,
    release_build: bool,
    force_indirect_validation: bool,
) -> (Backends, InstanceFlags) {
    let backends = if let Some(explicit) = env_backends {
        explicit
    } else if force_fallback_adapter {
        // Software adapters on Windows (WARP) require DX12; allow all backends.
        Backends::all()
    } else {
        match (target_os, target_arch) {
            ("windows", "x86_64") if has_hardware_vulkan => Backends::VULKAN,
            ("macos", _) => Backends::METAL,
            ("linux", _) => Backends::VULKAN | Backends::GL,
            _ => Backends::all(),
        }
    };

    let mut flags = InstanceFlags::default();
    if release_build && !force_indirect_validation && !backends.contains(Backends::DX12) {
        flags.remove(InstanceFlags::VALIDATION_INDIRECT_CALL);
    }
    (backends, flags)
}

/// Builds tuned `WgpuSettings` for OpenAllies across Windows x64/ARM64, Linux,
/// and macOS.
pub fn build_wgpu_settings() -> WgpuSettings {
    let mut settings = WgpuSettings::default();
    let env_backends = Backends::from_env();
    let has_named_adapter = std::env::var_os("WGPU_ADAPTER_NAME").is_some()
        || settings.adapter_name.is_some();
    let force_fallback = env_is_truthy("WGPU_FORCE_FALLBACK_ADAPTER")
        || settings.force_fallback_adapter
        || has_named_adapter;
    let force_indirect_validation = env_is_truthy("AA_WGPU_INDIRECT_VALIDATION");
    // Only probe Vulkan on Windows x86_64 when no explicit backend or fallback/named adapter was requested.
    let has_hardware_vulkan = env_backends.is_none()
        && !force_fallback
        && cfg!(all(target_os = "windows", target_arch = "x86_64"))
        && windows_has_hardware_vulkan();
    let (backends, flags) = resolve_wgpu_backends_and_flags(
        env_backends,
        force_fallback,
        std::env::consts::OS,
        std::env::consts::ARCH,
        has_hardware_vulkan,
        !cfg!(debug_assertions),
        force_indirect_validation,
    );
    settings.backends = Some(backends);
    settings.instance_flags = flags.with_env();
    // Never request hardware pipeline statistics queries (unused by the game;
    // keeps opt-in GPU timestamp profiling minimal and free of pass-stat stalls).
    settings.disabled_features = Some(
        settings
            .disabled_features
            .unwrap_or(WgpuFeatures::empty())
            | WgpuFeatures::PIPELINE_STATISTICS_QUERY,
    );
    settings
}

/// User-selected top-level rendering mode (`AA_RENDER_MODE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderMode {
    /// Mode A: Optimized CPU batching (`use_gpu_instance_buffer_builder: false`,
    /// `GpuPreprocessingMode::None`).
    Cpu,
    /// Mode B: Bevy 0.20.1 GPU preprocessing, GPU frustum culling, optional
    /// Hi-Z occlusion culling, and multi-draw-indirect / MDI-count.
    BevyGpu,
    /// Mode C: Custom DOTS / GPU Resident Drawer (`dots::DotsRenderPlugin`) with
    /// persistent GPU-resident instance buffers, compute culling, compaction,
    /// and indirect / MDI rendering.
    CustomGpu,
    /// Mode D: Adaptive hybrid mode choosing CPU batching for small scenes /
    /// menus and GPU-driven instancing/indirect rendering for larger battles.
    Hybrid,
}

impl RenderMode {
    /// Parse `AA_RENDER_MODE`, defaulting to `Hybrid` (Mode D: CPU batching
    /// for menus and small battles, automatic GPU-driven DOTS rendering for
    /// large battles, with safe hardware fallback to CPU).
    pub fn from_env() -> Self {
        match std::env::var("AA_RENDER_MODE") {
            Ok(raw) => match Self::parse(&raw) {
                Some(mode) => mode,
                None => {
                    let fallback = Self::default_mode();
                    warn!(
                        "Unknown AA_RENDER_MODE='{raw}', falling back to {}",
                        fallback.as_str()
                    );
                    fallback
                }
            },
            Err(_) => Self::default_mode(),
        }
    }

    pub const fn default_mode() -> Self {
        Self::Hybrid
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" => Some(Self::default_mode()),
            "cpu" | "a" | "mode_a" | "mode-a" => Some(Self::Cpu),
            "bevy_gpu" | "bevy-gpu" | "gpu" | "b" | "mode_b" | "mode-b" => Some(Self::BevyGpu),
            "custom_gpu" | "custom-gpu" | "dots" | "c" | "mode_c" | "mode-c" => {
                Some(Self::CustomGpu)
            }
            "hybrid" | "adaptive" | "d" | "mode_d" | "mode-d" => Some(Self::Hybrid),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::BevyGpu => "bevy_gpu",
            Self::CustomGpu => "custom_gpu",
            Self::Hybrid => "hybrid",
        }
    }

    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Cpu => 0,
            Self::BevyGpu => 1,
            Self::CustomGpu => 2,
            Self::Hybrid => 3,
        }
    }

    /// True when Bevy's built-in `PbrPlugin { use_gpu_instance_buffer_builder: true }`
    /// pipeline should be enabled for this app instance.
    pub const fn uses_bevy_gpu_preprocessing(self) -> bool {
        matches!(self, Self::BevyGpu)
    }

    /// True when Mode C (`dots::DotsRenderPlugin`) may be used by this mode.
    pub const fn allows_dots_renderer(self) -> bool {
        matches!(self, Self::CustomGpu | Self::Hybrid)
    }
}

/// Actual runtime rendering path active on a given frame (reflecting hardware
/// fallbacks and Mode D adaptive switching).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectiveRenderPath {
    Cpu,
    BevyGpuIndirect,
    BevyGpuPreprocessingOnly,
    CustomGpuDots,
}

impl EffectiveRenderPath {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::BevyGpuIndirect => "bevy_gpu_indirect",
            Self::BevyGpuPreprocessingOnly => "bevy_gpu_preprocess",
            Self::CustomGpuDots => "custom_gpu_dots",
        }
    }

    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Cpu => 0,
            Self::BevyGpuIndirect => 1,
            Self::BevyGpuPreprocessingOnly => 2,
            Self::CustomGpuDots => 3,
        }
    }
}

/// Optional Hi-Z occlusion culling policy for Mode B (`AA_OCCLUSION_CULLING`).
///
/// Note: `ShadowOnlyMaterial` (`look.rs`) sets `enable_prepass() = true` and
/// branches on `ALL_PREPASS_BITS`. Enabling a main-camera `DepthPrepass`
/// renders authored double-sided shadow volume hulls into the main camera depth
/// buffer, so camera Hi-Z is kept opt-in (`AA_OCCLUSION_CULLING=camera`) while
/// shadow-cascade Hi-Z (`AA_OCCLUSION_CULLING=shadow`) can be toggled cleanly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OcclusionCullingPolicy {
    Off,
    Shadow,
    CameraAndShadow,
}

impl OcclusionCullingPolicy {
    pub fn from_env() -> Self {
        match std::env::var("AA_OCCLUSION_CULLING") {
            Ok(raw) => Self::parse(&raw).unwrap_or(Self::Off),
            Err(_) => Self::Off,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "0" | "off" | "false" | "none" => Some(Self::Off),
            "shadow" | "shadows" => Some(Self::Shadow),
            "1" | "on" | "true" | "camera" | "all" => Some(Self::CameraAndShadow),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Shadow => "shadow",
            Self::CameraAndShadow => "camera",
        }
    }
}

/// Hardware capabilities detected on the active `wgpu` device during `RenderStartup`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HardwareRenderCaps {
    pub detected: bool,
    pub compute_shaders: bool,
    /// Effective Bevy `GpuPreprocessingMode`: `0=None`, `1=PreprocessingOnly`, `2=Culling`.
    pub gpu_preprocessing_mode: u8,
    pub indirect_first_instance: bool,
    pub immediates: bool,
    pub multi_draw_indirect: bool,
    pub multi_draw_indirect_count: bool,
    pub timestamp_query: bool,
    pub timestamp_query_inside_encoders: bool,
    pub texture_binding_array: bool,
}

static CAPS_DETECTED: AtomicBool = AtomicBool::new(false);
static CAPS_COMPUTE: AtomicBool = AtomicBool::new(false);
static CAPS_GPU_PREPROCESS: AtomicU8 = AtomicU8::new(0);
static CAPS_INDIRECT_FIRST: AtomicBool = AtomicBool::new(false);
static CAPS_IMMEDIATES: AtomicBool = AtomicBool::new(false);
static CAPS_MDI: AtomicBool = AtomicBool::new(false);
static CAPS_MDI_COUNT: AtomicBool = AtomicBool::new(false);
static CAPS_TS_QUERY: AtomicBool = AtomicBool::new(false);
static CAPS_TS_ENCODERS: AtomicBool = AtomicBool::new(false);
static CAPS_TEX_BIND_ARRAY: AtomicBool = AtomicBool::new(false);

/// Latest mode/path codes mirrored to atomics for zero-lock telemetry reads.
static ACTIVE_REQUESTED_MODE: AtomicU8 = AtomicU8::new(0);
static ACTIVE_EFFECTIVE_PATH: AtomicU8 = AtomicU8::new(0);

/// Returns the latest GPU capabilities detected during `RenderStartup`.
pub fn current_hardware_caps() -> HardwareRenderCaps {
    HardwareRenderCaps {
        detected: CAPS_DETECTED.load(Relaxed),
        compute_shaders: CAPS_COMPUTE.load(Relaxed),
        gpu_preprocessing_mode: CAPS_GPU_PREPROCESS.load(Relaxed),
        indirect_first_instance: CAPS_INDIRECT_FIRST.load(Relaxed),
        immediates: CAPS_IMMEDIATES.load(Relaxed),
        multi_draw_indirect: CAPS_MDI.load(Relaxed),
        multi_draw_indirect_count: CAPS_MDI_COUNT.load(Relaxed),
        timestamp_query: CAPS_TS_QUERY.load(Relaxed),
        timestamp_query_inside_encoders: CAPS_TS_ENCODERS.load(Relaxed),
        texture_binding_array: CAPS_TEX_BIND_ARRAY.load(Relaxed),
    }
}

pub fn active_requested_mode_code() -> u8 {
    ACTIVE_REQUESTED_MODE.load(Relaxed)
}

pub fn active_effective_path_code() -> u8 {
    ACTIVE_EFFECTIVE_PATH.load(Relaxed)
}

fn publish_hardware_caps(caps: HardwareRenderCaps) {
    CAPS_COMPUTE.store(caps.compute_shaders, Relaxed);
    CAPS_GPU_PREPROCESS.store(caps.gpu_preprocessing_mode, Relaxed);
    CAPS_INDIRECT_FIRST.store(caps.indirect_first_instance, Relaxed);
    CAPS_IMMEDIATES.store(caps.immediates, Relaxed);
    CAPS_MDI.store(caps.multi_draw_indirect, Relaxed);
    CAPS_MDI_COUNT.store(caps.multi_draw_indirect_count, Relaxed);
    CAPS_TS_QUERY.store(caps.timestamp_query, Relaxed);
    CAPS_TS_ENCODERS.store(caps.timestamp_query_inside_encoders, Relaxed);
    CAPS_TEX_BIND_ARRAY.store(caps.texture_binding_array, Relaxed);
    CAPS_DETECTED.store(caps.detected, Relaxed);
}

pub fn gpu_preprocessing_mode_to_u8(mode: GpuPreprocessingMode) -> u8 {
    match mode {
        GpuPreprocessingMode::None => 0,
        GpuPreprocessingMode::PreprocessingOnly => 1,
        GpuPreprocessingMode::Culling => 2,
    }
}

pub const fn gpu_preprocessing_mode_name(code: u8) -> &'static str {
    match code {
        1 => "PreprocessingOnly",
        2 => "Culling",
        _ => "None",
    }
}

/// Shared Main-world resource queried by `dots::DotsRenderPlugin`, `battle_view`,
/// `ui/banners`, and telemetry systems.
#[derive(Resource, Clone, Debug)]
pub struct RenderModeState {
    /// Requested top-level mode (`AA_RENDER_MODE`).
    pub requested: RenderMode,
    /// Currently active execution path (reflects hardware fallback & Mode D).
    pub active: EffectiveRenderPath,
    /// True when `dots::DotsRenderPlugin` should render battlefield actors/banners
    /// this frame. Updated in `First` before `Update` so ECS & DOTS agree all frame.
    pub dots_active: bool,
    /// True when `dots::DotsRenderPlugin` is compiled and wired into the `App`.
    pub dots_registered: bool,
    /// True when `PbrPlugin { use_gpu_instance_buffer_builder: true }` is configured.
    pub bevy_gpu_enabled: bool,
    /// True when the active GPU supports compute shaders.
    pub hardware_compute: bool,
    /// True when Bevy `GpuPreprocessingMode::Culling` is active on this device.
    pub hardware_gpu_culling: bool,
    /// True when hardware supports `MULTI_DRAW_INDIRECT`.
    pub hardware_mdi: bool,
    /// True when hardware supports `MULTI_DRAW_INDIRECT_COUNT`.
    pub hardware_mdi_count: bool,
    /// Optional Hi-Z occlusion culling policy for Mode B.
    pub occlusion_culling: OcclusionCullingPolicy,
    /// Mode B: opt `Mesh3d` entities out of CPU frustum culling when GPU culling
    /// is active (`AA_NO_CPU_CULLING=1|0`, default `false` — keeping CPU frustum
    /// culling ahead of GPU preprocessing/MDI avoids extracting off-screen map
    /// chunks and measured +12–15% faster FPS / -20–25% GPU time on RTX 5070 Ti).
    pub no_cpu_culling: bool,
    /// Mode D: switch to GPU path once active battlefield workload reaches this count.
    pub hybrid_enter_threshold: u32,
    /// Mode D: switch back to CPU path once workload drops to or below this count
    /// (hysteresis prevents frame-to-frame flapping).
    pub hybrid_exit_threshold: u32,
    /// Most recent observed battlefield dynamic workload count.
    pub active_instance_count: u32,
    /// Optional explicit workload hint set by `ecs-battle` via [`Self::report_workload`].
    reported_workload: Option<u32>,
    /// Number of runtime adaptive transitions performed in Mode D.
    pub hybrid_transitions: u32,
}

impl RenderModeState {
    pub fn new(requested: RenderMode, dots_registered: bool) -> Self {
        let enter = std::env::var("AA_HYBRID_THRESHOLD")
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(DEFAULT_HYBRID_ENTER_THRESHOLD);
        let exit = (enter * 3) / 4;
        let no_cpu_culling = env_is_truthy("AA_NO_CPU_CULLING");
        let initial_dots = matches!(requested, RenderMode::CustomGpu) && dots_registered;
        let initial_active = match requested {
            RenderMode::Cpu => EffectiveRenderPath::Cpu,
            RenderMode::BevyGpu => EffectiveRenderPath::BevyGpuIndirect,
            RenderMode::CustomGpu if dots_registered => EffectiveRenderPath::CustomGpuDots,
            RenderMode::CustomGpu | RenderMode::Hybrid => EffectiveRenderPath::Cpu,
        };
        ACTIVE_REQUESTED_MODE.store(requested.as_u8(), Relaxed);
        ACTIVE_EFFECTIVE_PATH.store(initial_active.as_u8(), Relaxed);
        Self {
            requested,
            active: initial_active,
            dots_active: initial_dots,
            dots_registered,
            bevy_gpu_enabled: requested.uses_bevy_gpu_preprocessing(),
            hardware_compute: true,
            hardware_gpu_culling: requested.uses_bevy_gpu_preprocessing(),
            hardware_mdi: false,
            hardware_mdi_count: false,
            occlusion_culling: OcclusionCullingPolicy::from_env(),
            no_cpu_culling,
            hybrid_enter_threshold: enter,
            hybrid_exit_threshold: exit,
            active_instance_count: 0,
            reported_workload: None,
            hybrid_transitions: 0,
        }
    }

    /// Returns `true` when `dots::DotsRenderPlugin` should drive battlefield
    /// actor/banner rendering this frame.
    #[inline]
    pub fn use_dots_renderer(&self) -> bool {
        self.dots_active
    }

    /// Returns `true` when `battle_view` / `banners` should register mesh and
    /// material assets with `DotsSceneBridge` at creation time (needed both for
    /// `CustomGpu` and for seamless mid-battle `Hybrid` transitions).
    #[inline]
    pub fn should_register_dots_assets(&self) -> bool {
        self.dots_registered && self.requested.allows_dots_renderer()
    }

    /// Optional per-frame workload hint from `ecs-battle` (e.g. live actors +
    /// banners). When omitted, `render_mode` automatically inspects `Battle`.
    #[allow(dead_code)]
    #[inline]
    pub fn report_workload(&mut self, instance_count: u32) {
        self.reported_workload = Some(instance_count);
    }
}

/// Pure, deterministic state transition for selecting the active rendering path
/// given requested mode, real hardware capabilities, battle state, and workload.
pub fn resolve_effective_path(
    requested: RenderMode,
    caps: HardwareRenderCaps,
    dots_registered: bool,
    in_battle: bool,
    workload: u32,
    currently_dots: bool,
    enter_threshold: u32,
    exit_threshold: u32,
) -> (EffectiveRenderPath, bool) {
    let compute_ok = !caps.detected || caps.compute_shaders;
    match requested {
        RenderMode::Cpu => (EffectiveRenderPath::Cpu, false),
        RenderMode::BevyGpu => {
            if !caps.detected {
                return (EffectiveRenderPath::BevyGpuIndirect, false);
            }
            match caps.gpu_preprocessing_mode {
                2 => (EffectiveRenderPath::BevyGpuIndirect, false),
                1 => (EffectiveRenderPath::BevyGpuPreprocessingOnly, false),
                _ => (EffectiveRenderPath::Cpu, false),
            }
        }
        RenderMode::CustomGpu => {
            if dots_registered && compute_ok {
                (EffectiveRenderPath::CustomGpuDots, true)
            } else {
                (EffectiveRenderPath::Cpu, false)
            }
        }
        RenderMode::Hybrid => {
            if !dots_registered || !compute_ok || !in_battle {
                return (EffectiveRenderPath::Cpu, false);
            }
            let use_dots = if currently_dots {
                workload > exit_threshold
            } else {
                workload >= enter_threshold
            };
            if use_dots {
                (EffectiveRenderPath::CustomGpuDots, true)
            } else {
                (EffectiveRenderPath::Cpu, false)
            }
        }
    }
}

/// Configures Bevy's GPU/CPU batching, hardware capability detection, Mode B
/// camera/light/mesh culling components, and Mode D adaptive switching.
pub struct RenderModePlugin {
    pub mode: RenderMode,
    pub dots_registered: bool,
}

impl Plugin for RenderModePlugin {
    fn build(&self, app: &mut App) {
        let mode = self.mode;
        let initial_state = RenderModeState::new(mode, self.dots_registered);
        let occlusion_str = initial_state.occlusion_culling.as_str();
        let no_cpu_culling = initial_state.no_cpu_culling;
        let fast_submit = !env_is_disabled("AA_FAST_RENDER_SUBMIT");
        let skip_late_shadow = !env_is_disabled("AA_SKIP_LATE_SHADOW_PASS");
        app.insert_resource(initial_state)
            .add_systems(First, update_render_mode_state)
            .add_systems(
                PostUpdate,
                apply_bevy_gpu_components
                    .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
            );

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .init_resource::<NeedsPostRenderSubmit>()
                .add_systems(ExtractSchedule, extract_post_render_submit_needed);

            render_app.add_systems(
                RenderStartup,
                (move |device: Res<RenderDevice>,
                       adapter: Res<RenderAdapter>,
                       adapter_info: Res<RenderAdapterInfo>,
                       mut support: ResMut<GpuPreprocessingSupport>| {
                    let features = device.features();
                    let limits = device.limits();
                    let downlevel = adapter.get_downlevel_capabilities().flags;
                    let backend_name = format!("{:?}", adapter_info.backend);
                    let backend_is_gl = backend_name == "Gl";
                    let backend_is_dx12 = backend_name == "Dx12";
                    let compute_shaders = limits.max_compute_workgroup_size_x > 0
                        && limits.max_compute_workgroup_storage_size > 0
                        && downlevel.contains(DownlevelFlags::COMPUTE_SHADERS)
                        && !backend_is_gl;

                    if !mode.uses_bevy_gpu_preprocessing() {
                        support.max_supported_mode = GpuPreprocessingMode::None;
                    }

                    let mdi_count = features.contains(WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT)
                        && !backend_is_dx12;
                    let caps = HardwareRenderCaps {
                        detected: true,
                        compute_shaders,
                        gpu_preprocessing_mode: gpu_preprocessing_mode_to_u8(
                            support.max_supported_mode,
                        ),
                        indirect_first_instance: features
                            .contains(WgpuFeatures::INDIRECT_FIRST_INSTANCE),
                        immediates: features.contains(WgpuFeatures::IMMEDIATES),
                        multi_draw_indirect: downlevel.contains(DownlevelFlags::INDIRECT_EXECUTION),
                        multi_draw_indirect_count: mdi_count,
                        timestamp_query: features.contains(WgpuFeatures::TIMESTAMP_QUERY),
                        timestamp_query_inside_encoders: features
                            .contains(WgpuFeatures::TIMESTAMP_QUERY_INSIDE_ENCODERS),
                        texture_binding_array: features
                            .contains(WgpuFeatures::TEXTURE_BINDING_ARRAY),
                    };
                    publish_hardware_caps(caps);

                    info!(
                        "render mode: requested={} backend={:?} adapter=\"{}\" gpu_preprocess={} \
                         occlusion={} no_cpu_cull={} fast_submit={} skip_late_shadow={} \
                         compute={} mdi={} mdi_count={} indirect_first_instance={} immediates={} \
                         ts_query={} ts_encoders={} bindless_tex={}",
                        mode.as_str(),
                        adapter_info.backend,
                        adapter_info.name,
                        gpu_preprocessing_mode_name(caps.gpu_preprocessing_mode),
                        occlusion_str,
                        no_cpu_culling,
                        fast_submit,
                        skip_late_shadow,
                        caps.compute_shaders,
                        caps.multi_draw_indirect,
                        caps.multi_draw_indirect_count,
                        caps.indirect_first_instance,
                        caps.immediates,
                        caps.timestamp_query,
                        caps.timestamp_query_inside_encoders,
                        caps.texture_binding_array,
                    );
                })
                .after(bevy::render::init_gpu_resource::<GpuPreprocessingSupport>),
            );
        }
    }

    fn finish(&self, app: &mut App) {
        // Our battlefield camera uses `ClusterConfig::None` (1 directional sun,
        // 0 point/spot lights). Disable GPU light clustering in every mode so
        // Bevy never dispatches idle light-cluster compute shaders.
        if let Some(mut cluster) = app.world_mut().get_resource_mut::<GlobalClusterSettings>() {
            cluster.gpu_clustering = None;
        }
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            if !self.mode.uses_bevy_gpu_preprocessing() {
                render_app.insert_resource(GpuPreprocessingSupport {
                    max_supported_mode: GpuPreprocessingMode::None,
                });
            }
            if let Some(mut cluster) = render_app
                .world_mut()
                .get_resource_mut::<GlobalClusterSettings>()
            {
                cluster.gpu_clustering = None;
            }
        }
    }

    fn cleanup(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        // Phase 3 Tier-1 Win #2: eliminate Bevy's unconditional 2nd empty
        // `CommandEncoder` + `render_queue.submit()` (`bevy_render/src/renderer/mod.rs`)
        // on frames with no active `Screenshot` or `Readback` entities (-29 to -52 us/frame).
        if !env_is_disabled("AA_FAST_RENDER_SUBMIT") {
            let removed = {
                let world = render_app.world_mut();
                world.resource_scope(|world, mut schedules: Mut<Schedules>| {
                    schedules.remove_systems_in_set(
                        Render,
                        RenderSystems::Render,
                        world,
                        ScheduleCleanupPolicy::RemoveSystemsOnly,
                    )
                })
            };
            if removed.is_ok_and(|count| count > 0) {
                render_app.add_systems(
                    Render,
                    (
                        |mut cache: ResMut<PipelineCache>| cache.process_queue(),
                        render_system
                            .run_if(|needs: Res<NeedsPostRenderSubmit>| needs.remaining_frames > 0),
                        fast_render_system.run_if(|needs: Res<NeedsPostRenderSubmit>| {
                            needs.remaining_frames == 0
                        }),
                    )
                        .chain()
                        .in_set(RenderSystems::Render),
                );
            }
        }

        // Phase 3 Tier-1 Win #4: gate `per_view_shadow_pass::<LATE_SHADOW_PASS>`
        // on active `OcclusionCulling` views. Keeps the system registered in `Core3d`
        // so `dots_cull_and_shadow_pass`'s `.after(LATE_SHADOW_PASS)` ordering stays
        // intact while skipping the eager empty `CommandEncoder` (~10-12 us/frame)
        // whenever Hi-Z occlusion culling is off.
        if !env_is_disabled("AA_SKIP_LATE_SHADOW_PASS") {
            let removed = {
                let world = render_app.world_mut();
                world.resource_scope(|world, mut schedules: Mut<Schedules>| {
                    schedules.remove_systems_in_set(
                        Core3d,
                        per_view_shadow_pass::<LATE_SHADOW_PASS>,
                        world,
                        ScheduleCleanupPolicy::RemoveSystemsOnly,
                    )
                })
            };
            if removed.is_ok_and(|count| count > 0) {
                render_app.add_systems(
                    Core3d,
                    per_view_shadow_pass::<LATE_SHADOW_PASS>
                        .after(per_view_shadow_pass::<EARLY_SHADOW_PASS>)
                        .after(late_prepass_build_indirect_parameters)
                        .before(main_build_indirect_parameters)
                        .before(Core3dSystems::MainPass)
                        .run_if(any_occlusion_culling_view),
                );
            }
        }
    }
}

/// Tracks whether Bevy's stock `render_system` (which creates a post-RenderGraph
/// encoder + submit for `Screenshot` and `Readback`) must run on the current frame.
#[derive(Resource, Default)]
struct NeedsPostRenderSubmit {
    remaining_frames: u8,
}

fn extract_post_render_submit_needed(
    mut needs: ResMut<NeedsPostRenderSubmit>,
    screenshots: Extract<Query<(), With<Screenshot>>>,
    readbacks: Extract<Query<(), With<Readback>>>,
) {
    if !screenshots.is_empty() || !readbacks.is_empty() {
        needs.remaining_frames = 4;
    } else {
        needs.remaining_frames = needs.remaining_frames.saturating_sub(1);
    }
}

/// Fast 1-submit replacement for `bevy::render::renderer::render_system` used on
/// normal frames when no `Screenshot` or `Readback` entities exist.
fn fast_render_system(
    world: &mut World,
    present_state: &mut SystemState<(
        Query<(&ViewTarget, &ExtractedCamera)>,
        Query<(MainEntity, &mut ExtractedWindow)>,
        Res<RenderQueue>,
    )>,
) {
    world.run_schedule(RenderGraph);

    if let Ok((views, mut windows, render_queue)) = present_state.get_mut(world) {
        for (window_entity, mut window) in &mut windows {
            let view_needs_present = views.iter().any(|(view_target, camera)| {
                matches!(
                    camera.target,
                    Some(NormalizedRenderTarget::Window(w)) if w.entity() == window_entity
                ) && view_target.needs_present()
            });
            if view_needs_present || window.needs_initial_present {
                window.present(&render_queue);
                window.needs_initial_present = false;
            }
        }
    }
}

fn any_occlusion_culling_view(occluded: Query<(), With<OcclusionCulling>>) -> bool {
    !occluded.is_empty()
}

/// Runs in `First` so `RenderModeState` reflects real hardware caps and Mode D's
/// adaptive decision consistently before any `Update` / `PostUpdate` systems run.
fn update_render_mode_state(
    mut state: ResMut<RenderModeState>,
    app_state: Option<Res<State<AppState>>>,
    battle: Option<Res<Battle>>,
) {
    let caps = current_hardware_caps();
    if caps.detected {
        state.hardware_compute = caps.compute_shaders;
        state.hardware_gpu_culling = caps.gpu_preprocessing_mode == 2;
        state.hardware_mdi = caps.multi_draw_indirect;
        state.hardware_mdi_count = caps.multi_draw_indirect_count;
    }

    let in_battle = app_state
        .as_deref()
        .is_some_and(|s| *s.get() == AppState::Battle);
    // During interpolation the simulation owns the battle. Keep the last
    // confirmed workload so the GPU path doesn't switch twice per tick.
    let auto_workload = battle.as_deref().map_or_else(
        || if in_battle { state.active_instance_count } else { 0 },
        |b| b.world.actors.iter().filter(|a| !a.removed).count() as u32,
    );
    let workload = state.reported_workload.take().unwrap_or(auto_workload);
    state.active_instance_count = workload;

    let prev_active = state.active;
    let prev_dots = state.dots_active;
    let (next_active, next_dots) = resolve_effective_path(
        state.requested,
        caps,
        state.dots_registered,
        in_battle,
        workload,
        prev_dots,
        state.hybrid_enter_threshold,
        state.hybrid_exit_threshold,
    );

    if next_active != prev_active || next_dots != prev_dots {
        if state.requested == RenderMode::Hybrid {
            state.hybrid_transitions = state.hybrid_transitions.saturating_add(1);
            info!(
                "render mode hybrid transition #{}: {} -> {} (workload={}, enter={}, exit={})",
                state.hybrid_transitions,
                prev_active.as_str(),
                next_active.as_str(),
                workload,
                state.hybrid_enter_threshold,
                state.hybrid_exit_threshold,
            );
        } else {
            info!(
                "render mode path updated: {} -> {} (requested={})",
                prev_active.as_str(),
                next_active.as_str(),
                state.requested.as_str(),
            );
        }
        state.active = next_active;
        state.dots_active = next_dots;
    }

    ACTIVE_REQUESTED_MODE.store(state.requested.as_u8(), Relaxed);
    ACTIVE_EFFECTIVE_PATH.store(state.active.as_u8(), Relaxed);
}

/// Attaches Mode B (`BevyGpu`) GPU-culling / Hi-Z occlusion components when
/// supported by hardware. Never attaches GPU-only culling on hardware that fell
/// back to `PreprocessingOnly` or `None`.
fn apply_bevy_gpu_components(
    mut commands: Commands,
    state: Res<RenderModeState>,
    new_meshes: Query<Entity, (With<Mesh3d>, Without<NoCpuCulling>)>,
    battle_cams: Query<Entity, (With<RtsCamera>, Without<OcclusionCulling>)>,
    sun_lights: Query<Entity, (With<DirectionalLight>, Without<OcclusionCulling>)>,
) {
    if !state.bevy_gpu_enabled || !state.hardware_gpu_culling {
        return;
    }

    if state.no_cpu_culling {
        for entity in &new_meshes {
            commands.entity(entity).insert(NoCpuCulling);
        }
    }

    match state.occlusion_culling {
        OcclusionCullingPolicy::Off => {}
        OcclusionCullingPolicy::Shadow => {
            for light in &sun_lights {
                commands.entity(light).insert(OcclusionCulling);
            }
        }
        OcclusionCullingPolicy::CameraAndShadow => {
            for cam in &battle_cams {
                commands
                    .entity(cam)
                    .insert((DepthPrepass, OcclusionCulling));
            }
            for light in &sun_lights {
                commands.entity(light).insert(OcclusionCulling);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_vulkan_caps() -> HardwareRenderCaps {
        HardwareRenderCaps {
            detected: true,
            compute_shaders: true,
            gpu_preprocessing_mode: 2,
            indirect_first_instance: true,
            immediates: true,
            multi_draw_indirect: true,
            multi_draw_indirect_count: true,
            timestamp_query: true,
            timestamp_query_inside_encoders: true,
            texture_binding_array: true,
        }
    }

    fn dx12_caps() -> HardwareRenderCaps {
        HardwareRenderCaps {
            detected: true,
            compute_shaders: true,
            gpu_preprocessing_mode: 1,
            indirect_first_instance: false,
            immediates: false,
            multi_draw_indirect: true,
            multi_draw_indirect_count: true,
            timestamp_query: true,
            timestamp_query_inside_encoders: true,
            texture_binding_array: true,
        }
    }

    fn no_compute_caps() -> HardwareRenderCaps {
        HardwareRenderCaps {
            detected: true,
            compute_shaders: false,
            gpu_preprocessing_mode: 0,
            ..Default::default()
        }
    }

    #[test]
    fn parse_render_modes() {
        assert_eq!(RenderMode::default_mode(), RenderMode::Hybrid);
        assert_eq!(RenderMode::parse(""), Some(RenderMode::Hybrid));
        assert_eq!(RenderMode::parse("cpu"), Some(RenderMode::Cpu));
        assert_eq!(RenderMode::parse("MODE_A"), Some(RenderMode::Cpu));
        assert_eq!(RenderMode::parse("bevy_gpu"), Some(RenderMode::BevyGpu));
        assert_eq!(RenderMode::parse("bevy-gpu"), Some(RenderMode::BevyGpu));
        assert_eq!(RenderMode::parse("custom_gpu"), Some(RenderMode::CustomGpu));
        assert_eq!(RenderMode::parse("dots"), Some(RenderMode::CustomGpu));
        assert_eq!(RenderMode::parse("hybrid"), Some(RenderMode::Hybrid));
        assert_eq!(RenderMode::parse("mode_d"), Some(RenderMode::Hybrid));
        assert_eq!(RenderMode::parse("invalid"), None);
    }

    #[test]
    fn parse_occlusion_policy() {
        assert_eq!(
            OcclusionCullingPolicy::parse("off"),
            Some(OcclusionCullingPolicy::Off)
        );
        assert_eq!(
            OcclusionCullingPolicy::parse("shadow"),
            Some(OcclusionCullingPolicy::Shadow)
        );
        assert_eq!(
            OcclusionCullingPolicy::parse("camera"),
            Some(OcclusionCullingPolicy::CameraAndShadow)
        );
        assert_eq!(OcclusionCullingPolicy::parse("bogus"), None);
    }

    #[test]
    fn bevy_gpu_hardware_fallbacks() {
        assert_eq!(
            resolve_effective_path(
                RenderMode::BevyGpu,
                full_vulkan_caps(),
                true,
                true,
                500,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::BevyGpuIndirect, false)
        );
        assert_eq!(
            resolve_effective_path(
                RenderMode::BevyGpu,
                dx12_caps(),
                true,
                true,
                500,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::BevyGpuPreprocessingOnly, false)
        );
        assert_eq!(
            resolve_effective_path(
                RenderMode::BevyGpu,
                no_compute_caps(),
                true,
                true,
                500,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::Cpu, false)
        );
    }

    #[test]
    fn custom_gpu_falls_back_without_compute_or_registration() {
        assert_eq!(
            resolve_effective_path(
                RenderMode::CustomGpu,
                full_vulkan_caps(),
                true,
                true,
                10,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::CustomGpuDots, true)
        );
        assert_eq!(
            resolve_effective_path(
                RenderMode::CustomGpu,
                no_compute_caps(),
                true,
                true,
                500,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::Cpu, false)
        );
        assert_eq!(
            resolve_effective_path(
                RenderMode::CustomGpu,
                full_vulkan_caps(),
                false,
                true,
                500,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::Cpu, false)
        );
    }

    #[test]
    fn hybrid_hysteresis_and_menu_selection() {
        let caps = full_vulkan_caps();
        // Menus stay on CPU regardless of threshold.
        assert_eq!(
            resolve_effective_path(RenderMode::Hybrid, caps, true, false, 1000, false, 160, 120),
            (EffectiveRenderPath::Cpu, false)
        );
        // Small battle stays on CPU below enter threshold.
        assert_eq!(
            resolve_effective_path(RenderMode::Hybrid, caps, true, true, 159, false, 160, 120),
            (EffectiveRenderPath::Cpu, false)
        );
        // Crossing enter threshold switches to DOTS GPU path.
        assert_eq!(
            resolve_effective_path(RenderMode::Hybrid, caps, true, true, 160, false, 160, 120),
            (EffectiveRenderPath::CustomGpuDots, true)
        );
        // Hysteresis keeps DOTS active between exit and enter thresholds.
        assert_eq!(
            resolve_effective_path(RenderMode::Hybrid, caps, true, true, 121, true, 160, 120),
            (EffectiveRenderPath::CustomGpuDots, true)
        );
        // Dropping to exit threshold returns cleanly to CPU.
        assert_eq!(
            resolve_effective_path(RenderMode::Hybrid, caps, true, true, 120, true, 160, 120),
            (EffectiveRenderPath::Cpu, false)
        );
        // Without compute shaders, Hybrid stays safely on CPU.
        assert_eq!(
            resolve_effective_path(
                RenderMode::Hybrid,
                no_compute_caps(),
                true,
                true,
                1000,
                false,
                160,
                120
            ),
            (EffectiveRenderPath::Cpu, false)
        );
    }

    #[test]
    fn wgpu_backends_and_indirect_validation_flags_by_platform() {
        // Windows x86_64 with Vulkan runtime selects VULKAN and strips indirect validation in release.
        let (backends, flags) =
            resolve_wgpu_backends_and_flags(None, false, "windows", "x86_64", true, true, false);
        assert_eq!(backends, Backends::VULKAN);
        assert!(!flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        // Windows x86_64 without Vulkan runtime falls back to all backends and keeps DX12 validation.
        let (backends, flags) =
            resolve_wgpu_backends_and_flags(None, false, "windows", "x86_64", false, true, false);
        assert_eq!(backends, Backends::all());
        assert!(flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        // Software fallback adapter on Windows keeps all backends (WARP uses DX12).
        let (backends, flags) =
            resolve_wgpu_backends_and_flags(None, true, "windows", "x86_64", true, true, false);
        assert_eq!(backends, Backends::all());
        assert!(flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        // Windows ARM64 keeps all backends (DX12 fallback) and keeps validation.
        let (backends, flags) =
            resolve_wgpu_backends_and_flags(None, false, "windows", "aarch64", false, true, false);
        assert_eq!(backends, Backends::all());
        assert!(flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        // Explicit WGPU_BACKEND=dx12 keeps indirect validation intact.
        let (backends, flags) = resolve_wgpu_backends_and_flags(
            Some(Backends::DX12),
            false,
            "windows",
            "x86_64",
            true,
            true,
            false,
        );
        assert_eq!(backends, Backends::DX12);
        assert!(flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        // macOS and Linux exclude DX12 and strip indirect validation in release.
        let (backends, flags) =
            resolve_wgpu_backends_and_flags(None, false, "macos", "aarch64", false, true, false);
        assert_eq!(backends, Backends::METAL);
        assert!(!flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        let (backends, flags) =
            resolve_wgpu_backends_and_flags(None, false, "linux", "x86_64", false, true, false);
        assert_eq!(backends, Backends::VULKAN | Backends::GL);
        assert!(!flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));

        // Explicit opt-in or debug builds preserve VALIDATION_INDIRECT_CALL.
        let (_, flags) =
            resolve_wgpu_backends_and_flags(None, false, "windows", "x86_64", true, true, true);
        assert!(flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));
        let (_, flags) =
            resolve_wgpu_backends_and_flags(None, false, "windows", "x86_64", true, false, false);
        assert!(flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));
    }

    #[test]
    fn hardware_vulkan_device_filter_rejects_v10_and_cpu() {
        let vk_1_0 = 1u32 << 22;
        let vk_1_1 = VK_API_VERSION_1_1;
        let vk_1_3 = (1u32 << 22) | (3u32 << 12);
        assert!(!is_hardware_vulkan_device(vk_1_0, VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU));
        assert!(!is_hardware_vulkan_device(vk_1_3, 0)); // OTHER
        assert!(!is_hardware_vulkan_device(vk_1_3, 4)); // CPU software renderer
        assert!(is_hardware_vulkan_device(vk_1_1, VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU));
        assert!(is_hardware_vulkan_device(vk_1_3, VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU));
        assert!(is_hardware_vulkan_device(vk_1_1, VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU));
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    #[test]
    fn windows_vulkan_hardware_probe_runs_cleanly() {
        // Exercises the real Win32 vulkan-1.dll + vkCreateInstance +
        // vkEnumeratePhysicalDevices + VK_KHR_swapchain probe without crashing.
        let detected = windows_has_hardware_vulkan();
        // Verify build_wgpu_settings stays consistent with the live probe when env is unset.
        if std::env::var_os("WGPU_BACKEND").is_none()
            && std::env::var_os("WGPU_ADAPTER_NAME").is_none()
            && std::env::var_os("WGPU_FORCE_FALLBACK_ADAPTER").is_none()
        {
            let settings = build_wgpu_settings();
            if detected {
                assert_eq!(settings.backends, Some(Backends::VULKAN));
            } else {
                assert_eq!(settings.backends, Some(Backends::all()));
            }
        }
    }
}
