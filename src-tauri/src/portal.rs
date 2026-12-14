//! XDG GlobalShortcuts portal client (#312, T3a).
//!
//! Linux-only module: the real D-Bus implementation lives behind
//! `PortalBackend` so batching, id mapping, trigger conversion and the
//! session lifecycle are testable without a desktop or D-Bus.
//!
//! Trigger syntax follows the XDG shortcuts specification: modifiers `CTRL`,
//! `ALT`, `SHIFT`, `NUM`, `LOGO` plus an xkbcommon keysym without the
//! `XKB_KEY_` prefix, joined by `+` (for example `CTRL+ALT+u`). Fine-grained
//! per-DE normalization belongs to slice 3; this module only converts Quorb's
//! saved combinations (`Ctrl+Alt+U`) there and back.
//!
//! The synchronous [`crate::shortcuts::ShortcutRegistrar`] seam records an
//! intent here and never opens D-Bus. The single `BindShortcuts` batch runs
//! once on the long-lived task started at app boot.

mod convert;

/// One shortcut returned by `BindShortcuts`, `ListShortcuts` or a signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoundShortcut {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) trigger_description: String,
}
