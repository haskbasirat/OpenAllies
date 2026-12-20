//! Set the native game window icon when Winit creates the desktop window.
use bevy::{ecs::system::NonSendMarker, winit::WINIT_WINDOWS};
#[cfg(windows)]
use winit::platform::windows::WindowExtWindows;
use winit::window::Icon;

pub(super) fn install(_: NonSendMarker) {
    // WINIT_WINDOWS lives on the event loop thread. Keep icon setup there as
    // well, even when other startup systems can run on the Bevy worker pool.
    let image = image::load_from_memory_with_format(
        include_bytes!("../../aa-launcher/assets/launcher.png"),
        image::ImageFormat::Png,
    )
    .expect("bundled OpenAllies window icon")
    .resize_exact(256, 256, image::imageops::FilterType::Lanczos3)
    .into_rgba8();
    let Ok(icon) = Icon::from_rgba(image.into_raw(), 256, 256) else {
        return;
    };
    WINIT_WINDOWS.with_borrow(|windows| {
        for window in windows.windows.values() {
            window.set_window_icon(Some(icon.clone()));
            #[cfg(windows)]
            window.set_taskbar_icon(Some(icon.clone()));
        }
    });
}
