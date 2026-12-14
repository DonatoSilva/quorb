//! XDG GlobalShortcuts portal client (#312, T3a–T3c).
//!
//! Linux-only module: the real D-Bus implementation lives behind
//! `PortalBackend` (session) and `PortalProbeBackend` (probe) so batching, id
//! mapping, trigger conversion, the session lifecycle and the probe decision
//! are testable without a desktop or D-Bus; D-Bus error classification lives
//! in `errors`.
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
//!
//! The probe (T3b) and the app-id resolution (T3c) only read: the interface
//! version plus `org.freedesktop.host.portal.Registry.Register` on the
//! connection the session will use.

mod app_id;
mod convert;
mod errors;
mod intent;
mod probe;
mod session;

use std::future::Future;
use std::pin::Pin;

/// Default application id for the portal host registry (#312, S4). T3c
/// resolves it through `Register`; the value is injected so it is not a
/// hard-coded assumption inside the probe.
pub(crate) const DEFAULT_APP_ID: &str = "es.egdev.quorb";

pub(crate) use errors::{is_interface_missing, is_portal_absent};
pub(crate) use intent::{action_for_shortcut_id, BoundShortcut, PortalIntent, PortalRegistrar};
pub(crate) use probe::PortalProbe;
pub(crate) use session::{run_session, AshpdBackend, PortalUpdate};

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[cfg(test)]
pub(crate) use errors::test_errors;
