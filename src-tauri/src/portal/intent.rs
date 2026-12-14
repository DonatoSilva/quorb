//! Portal shortcut ids, batch entries and the synchronous intent registrar.

use std::sync::{Arc, Mutex};

use tauri_plugin_global_shortcut::Shortcut;

use crate::shortcuts::ShortcutRegistrar;

use super::convert::quorb_to_portal_trigger;

/// Stable portal shortcut ids; they match the action names used by the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShortcutAction {
    Toggle,
    OpenPeak,
    Refresh,
}

impl ShortcutAction {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::OpenPeak => "open_peak",
            Self::Refresh => "refresh",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            "toggle" => Some(Self::Toggle),
            "open_peak" => Some(Self::OpenPeak),
            "refresh" => Some(Self::Refresh),
            _ => None,
        }
    }
}

/// Maps a portal shortcut id back to the action handled by `on_shortcut`.
pub(crate) fn action_for_shortcut_id(id: &str) -> Option<&'static str> {
    ShortcutAction::from_id(id).map(ShortcutAction::id)
}

/// One entry of the single `BindShortcuts` batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PortalShortcut {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) preferred_trigger: Option<String>,
}

/// One shortcut returned by `BindShortcuts`, `ListShortcuts` or a signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoundShortcut {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) trigger_description: String,
}

/// Shortcut registers waiting for the startup portal bind.
#[derive(Clone, Default)]
pub(crate) struct PortalIntent {
    shortcuts: Arc<Mutex<Vec<PortalShortcut>>>,
}

impl PortalIntent {
    pub(crate) fn clear(&self) {
        self.shortcuts.lock().unwrap().clear();
    }

    pub(crate) fn shortcuts(&self) -> Vec<PortalShortcut> {
        self.shortcuts.lock().unwrap().clone()
    }

    fn push(&self, shortcut: PortalShortcut) {
        self.shortcuts.lock().unwrap().push(shortcut);
    }
}

/// Synchronous registrar that records the portal intent and delegates to the
/// real backend (X11 today). `register_entry` never performs D-Bus I/O.
pub(crate) struct PortalRegistrar<R> {
    inner: R,
    intent: PortalIntent,
}

impl<R> PortalRegistrar<R> {
    pub(crate) fn new(inner: R, intent: PortalIntent) -> Self {
        Self { inner, intent }
    }
}

impl<R: ShortcutRegistrar> ShortcutRegistrar for PortalRegistrar<R> {
    fn register(&mut self, shortcut: &Shortcut) -> Result<(), String> {
        self.inner.register(shortcut)
    }

    fn register_entry(
        &mut self,
        action: &'static str,
        label: &'static str,
        combo: &str,
        shortcut: &Shortcut,
    ) -> Result<(), String> {
        let result = self.inner.register_entry(action, label, combo, shortcut);
        if result.is_ok() {
            self.intent.push(PortalShortcut {
                id: action.to_owned(),
                description: label.to_owned(),
                preferred_trigger: quorb_to_portal_trigger(combo),
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::ShortcutRegistrar;

    fn shortcut(text: &str) -> Shortcut {
        text.parse().expect("valid shortcut")
    }

    #[test]
    fn maps_portal_ids_to_quorb_actions() {
        assert_eq!(action_for_shortcut_id("toggle"), Some("toggle"));
        assert_eq!(action_for_shortcut_id("open_peak"), Some("open_peak"));
        assert_eq!(action_for_shortcut_id("refresh"), Some("refresh"));
        assert_eq!(action_for_shortcut_id("unknown"), None);
        assert_eq!(
            ShortcutAction::from_id("toggle"),
            Some(ShortcutAction::Toggle)
        );
        assert_eq!(ShortcutAction::OpenPeak.id(), "open_peak");
    }

    #[derive(Default)]
    struct RecordingInner {
        registered: Vec<Shortcut>,
    }

    impl ShortcutRegistrar for RecordingInner {
        fn register(&mut self, shortcut: &Shortcut) -> Result<(), String> {
            self.registered.push(*shortcut);
            Ok(())
        }
    }

    #[test]
    fn register_entry_records_the_intent_without_async_portal_calls() {
        let intent = PortalIntent::default();
        let mut registrar = PortalRegistrar::new(RecordingInner::default(), intent.clone());
        let entries = [
            ("toggle", "Show / hide", "Ctrl+Alt+U"),
            ("open_peak", "Open peak", "Ctrl+Alt+I"),
            ("refresh", "Refresh", "Ctrl+Alt+R"),
        ];
        for &(action, label, combo) in &entries {
            registrar
                .register_entry(action, label, combo, &shortcut(combo))
                .unwrap();
        }
        let batch = intent.shortcuts();
        assert_eq!(batch.len(), 3);
        assert_eq!(batch[0].id, "toggle");
        assert_eq!(batch[0].description, "Show / hide");
        assert_eq!(batch[0].preferred_trigger.as_deref(), Some("CTRL+ALT+u"));
        assert_eq!(batch[1].id, "open_peak");
        assert_eq!(batch[2].id, "refresh");
        assert_eq!(registrar.inner.registered.len(), 3);
    }

    #[test]
    fn compute_shortcuts_records_three_entries_for_one_batch() {
        let intent = PortalIntent::default();
        let mut registrar = PortalRegistrar::new(RecordingInner::default(), intent.clone());
        let entries = [
            ("toggle", "Show / hide", "Ctrl+Alt+U"),
            ("open_peak", "Open peak", "Ctrl+Alt+I"),
            ("refresh", "Refresh", "Ctrl+Alt+R"),
        ];
        let (map, errors, warnings) =
            crate::compute_shortcuts(true, false, &entries, &mut registrar);
        assert_eq!(map.len(), 3);
        assert!(errors.is_empty());
        assert!(warnings.is_empty());
        let batch = intent.shortcuts();
        assert_eq!(
            batch.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            vec!["toggle", "open_peak", "refresh"]
        );
    }

    #[test]
    fn compute_shortcuts_skips_empty_or_invalid_entries_in_the_batch() {
        let intent = PortalIntent::default();
        let mut registrar = PortalRegistrar::new(RecordingInner::default(), intent.clone());
        let entries = [
            ("toggle", "Show / hide", ""),
            ("open_peak", "Open peak", "not-a-shortcut"),
            ("refresh", "Refresh", "Ctrl+Alt+R"),
        ];
        let (map, errors, _) = crate::compute_shortcuts(true, false, &entries, &mut registrar);
        assert_eq!(map.len(), 1);
        assert_eq!(errors.len(), 1);
        let batch = intent.shortcuts();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].id, "refresh");
    }
}
