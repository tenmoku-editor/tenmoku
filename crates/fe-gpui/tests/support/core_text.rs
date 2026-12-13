//! An app that shapes text as Tenmoku does, shared by the font tests
//! (`tests/default_fonts.rs`) and, in-crate, the placed line numbers'
//! (`element/scroll_jump_shape_tests.rs`), each including this file with
//! `#[path]`.

use gpui::{TestAppContext, TestDispatcher};

/// CoreText, which GPUI only builds with its Mac platform, and that only
/// on the main thread: built before `main`, as `non_latin_text` does.
#[cfg(target_os = "macos")]
mod shaped {
    use std::sync::{Arc, OnceLock};

    use gpui::PlatformTextSystem;

    pub(super) static TEXT_SYSTEM: OnceLock<Arc<dyn PlatformTextSystem>> = OnceLock::new();

    extern "C" fn build_text_system() {
        let platform = gpui_platform::current_platform(true);
        TEXT_SYSTEM.get_or_init(|| platform.text_system());
        // Kept: its text system holds on to what the platform made.
        std::mem::forget(platform);
    }

    #[used]
    #[unsafe(link_section = "__DATA,__mod_init_func")]
    static BUILD_TEXT_SYSTEM: extern "C" fn() = build_text_system;
}

/// Runs `test` in an app with the bundled fonts registered, and shuts it
/// down.
pub(super) fn with_app(name: &'static str, test: impl FnOnce(&mut TestAppContext)) {
    #[cfg(target_os = "macos")]
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        Some(name),
        shaped::TEXT_SYSTEM
            .get()
            .expect("built before main")
            .clone(),
    );
    #[cfg(not(target_os = "macos"))]
    let mut cx = TestAppContext::build(TestDispatcher::new(0), Some(name));
    cx.update(|cx| {
        cx.text_system()
            .add_fonts(fe_fonts::all())
            .expect("the bundled fonts register");
    });
    test(&mut cx);
    cx.run_until_parked();
    cx.update(|cx| {
        cx.background_executor().forbid_parking();
        cx.quit();
    });
    cx.run_until_parked();
}
