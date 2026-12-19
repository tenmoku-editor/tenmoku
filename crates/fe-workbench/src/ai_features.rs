//! Whether this run of the app offers the AI features: the user's
//! `[experimental] ai` setting as it was at launch
//! ([`fe_config::settings::ExperimentalSettings::ai_enabled`]). The app sets
//! it once, before its windows open ([`set_ai_features`]); a window built
//! with it off has no Chat or Agents panel, its rail none of them and its
//! palette none of their commands (the `ai` flag of its key context,
//! [`crate::AI_CONTEXT`]). A change to the setting applies at the next
//! launch: it says so in a toast ([`init`]).

use gpui::{App, Global};
use kiln_l10n::tr;

use crate::workbench::toast::{self, Toast};

/// The launch value, set once by the app.
struct AiFeatures(bool);

impl Global for AiFeatures {}

/// Sets whether this run offers the AI features, before any window opens:
/// windows read it as they're built.
pub fn set_ai_features(cx: &mut App, enabled: bool) {
    cx.set_global(AiFeatures(enabled));
}

/// Whether this run offers the AI features: on unless the app set them off
/// ([`set_ai_features`]), as in test apps, which never set it.
pub(crate) fn enabled(cx: &App) -> bool {
    cx.try_global::<AiFeatures>().is_none_or(|ai| ai.0)
}

/// The settings service's `experimental.ai`, once it has settings.
fn given(cx: &App) -> Option<bool> {
    let global = cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>()?;
    Some(global.settings().experimental.ai_enabled())
}

/// Follows the settings service's `experimental.ai`: a change away from the
/// launch value shows a toast saying the AI features turn on, or off, when
/// the app restarts, and changes nothing until then; a change back to it
/// shows nothing. Kiln has no restart action, so the toast has no button.
/// Called once from [`crate::init`].
pub(crate) fn init(cx: &mut App) {
    let mut previous = given(cx);
    cx.observe_global::<kiln::GlobalSettings<fe_config::Settings>>(move |cx| {
        let Some(now) = given(cx) else {
            return;
        };
        // The first settings installed are what the app launched with.
        let Some(was) = previous.replace(now) else {
            return;
        };
        if now == was || now == enabled(cx) {
            return;
        }
        let message = match now {
            true => tr!("workbench-ai-restart-on"),
            false => tr!("workbench-ai-restart-off"),
        };
        toast::show(cx, Toast::info(message.to_string()));
    })
    .detach();
}
