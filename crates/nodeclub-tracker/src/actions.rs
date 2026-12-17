//! App actions: tray click, footer quit, settings, usage-period selection.

use crate::settings::UsagePeriod;

gpui::actions!(
    nodeclub_tracker,
    [
        TogglePopover,
        Quit,
        OpenSettings,
        OpenWrapped,
        PromptWrapped,
        CheckForUpdates,
        InstallUpdate,
        DismissUpdate,
        SkipUpdate,
        OpenReleasePage
    ]
);

/// U6: switch the Usage period (Today/Month/Year); dispatched by the
/// segmented control, handled in `main`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetUsagePeriod(pub UsagePeriod);

impl gpui::Action for SetUsagePeriod {
    fn boxed_clone(&self) -> Box<dyn gpui::Action> {
        Box::new(*self)
    }

    fn partial_eq(&self, action: &dyn gpui::Action) -> bool {
        action
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|other| other.0 == self.0)
    }

    fn name(&self) -> &'static str {
        "Set Usage Period"
    }

    fn name_for_type() -> &'static str {
        "SetUsagePeriod"
    }

    fn build(_: serde_json::Value) -> Result<Box<dyn gpui::Action>, anyhow::Error> {
        Err(anyhow::anyhow!("SetUsagePeriod requires a payload"))
    }
}
