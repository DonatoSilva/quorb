//! Real probe of the GlobalShortcuts portal (#312, T3b).
//!
//! Two operations only: the app-id `Register` (T3c, on the connection the
//! session will use) and a real read of the interface `version` property.
//! There is no session and no `BindShortcuts` anywhere in the seam, so the
//! probe cannot open a dialog.
//!
//! Absence of the portal does **not** show up when ashpd builds its proxy:
//! the proxy constructor swallows the failure of the `version` read and falls
//! back to version 1, so the probe has to perform a real call whose error
//! reaches the decision.

use crate::shortcuts::{ProbeOutcome, ShortcutProbe};

use super::app_id::{resolve_app_id, AppIdResolution, AshpdHostRegistry, HostRegistry};
use super::{is_interface_missing, is_portal_absent, BoxFuture};

/// Interface whose `version` property the probe reads.
const GLOBAL_SHORTCUTS_INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const PORTAL_DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// D-Bus operations the probe needs: everything [`HostRegistry`] offers (the
/// app-id `Register`) plus the interface version read. Deliberately nothing
/// else: with this surface the probe cannot create a session or bind shortcuts.
pub(crate) trait PortalProbeBackend: HostRegistry {
    /// Reads the `version` property of `org.freedesktop.portal.GlobalShortcuts`
    /// with a real D-Bus call, so a missing frontend surfaces as an error.
    fn global_shortcuts_version<'a>(&'a mut self) -> BoxFuture<'a, Result<u32, ashpd::Error>>;
}

/// The probe decision: the app-id state plus the interface version. Every
/// error ⇒ state rule lives here, behind the seam, so the tests cover the
/// whole matrix without a bus or a desktop.
pub(crate) async fn probe_portal_with(
    backend: &mut impl PortalProbeBackend,
    app_id: &str,
) -> ProbeOutcome {
    // The app-id `Register` goes first, on the connection the session will use
    // and before any other portal call (T3c) — and it is the call that tells a
    // missing portal apart from a portal that refused the app id.
    let app_id = match resolve_app_id(backend, app_id).await {
        AppIdResolution::State(state) => state,
        AppIdResolution::PortalAbsent => return ProbeOutcome::Absent,
        AppIdResolution::PortalUnknown => return ProbeOutcome::Unknown,
    };
    match backend.global_shortcuts_version().await {
        Ok(version) => ProbeOutcome::Present { version, app_id },
        Err(error) => classify_version_error(&error),
    }
}

/// Error ⇒ outcome for the version read (#312, T3b).
fn classify_version_error(error: &ashpd::Error) -> ProbeOutcome {
    if is_portal_absent(error) || is_interface_missing(error, GLOBAL_SHORTCUTS_INTERFACE) {
        // No frontend on the bus, or a frontend that does not export
        // `GlobalShortcuts`: there is no shortcuts portal in this session.
        ProbeOutcome::Absent
    } else {
        // The portal is there and the call failed: never reported as absent.
        ProbeOutcome::Unknown
    }
}

/// Real backend: one session-bus connection shared by the app-id `Register`
/// and the version read.
struct AshpdProbeBackend {
    registry: AshpdHostRegistry,
}

impl HostRegistry for AshpdProbeBackend {
    fn is_sandboxed(&self) -> bool {
        self.registry.is_sandboxed()
    }

    fn register<'a>(&'a mut self, app_id: &'a str) -> BoxFuture<'a, Result<(), ashpd::Error>> {
        self.registry.register(app_id)
    }
}

impl PortalProbeBackend for AshpdProbeBackend {
    fn global_shortcuts_version<'a>(&'a mut self) -> BoxFuture<'a, Result<u32, ashpd::Error>> {
        Box::pin(async move {
            let connection = self.registry.connection().clone();
            // `ashpd`'s `GlobalShortcuts::with_connection` already reads this
            // property, but it collapses every failure into version 1, so its
            // `version()` cannot tell "portal absent" from "v1". The property
            // read itself is the real call that can: it goes to the same
            // object and the same connection, with no property cache in front.
            let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(&connection)
                .destination(PORTAL_DESTINATION)?
                .path(PORTAL_PATH)?
                .interface(GLOBAL_SHORTCUTS_INTERFACE)?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await?;
            let version = proxy.get_property::<u32>("version").await?;
            Ok(version)
        })
    }
}

/// Real probe over D-Bus (#312, T3b/T3c).
///
/// Owns the session-bus connection that carries the app-id `Register` so a
/// later shortcut session can reuse it, and caches nothing: every probe sends
/// `Register` again, which is how a portal restart gets re-resolved.
pub(crate) struct PortalProbe {
    app_id: String,
    connection: Option<zbus::Connection>,
}

impl Default for PortalProbe {
    fn default() -> Self {
        Self::new(super::DEFAULT_APP_ID)
    }
}

#[allow(dead_code)] // consumed by T3d (UI) and T3e (capability routing)
impl PortalProbe {
    pub(crate) fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            connection: None,
        }
    }

    /// Connection that carries the app-id `Register`, opened on first use and
    /// reused afterwards. The shortcut session has to reuse it: the portal
    /// ties the registration to the D-Bus peer (#312, T3c).
    pub(crate) async fn connection(&mut self) -> Result<zbus::Connection, ashpd::Error> {
        if let Some(connection) = &self.connection {
            return Ok(connection.clone());
        }
        let connection = zbus::Connection::session().await?;
        self.connection = Some(connection.clone());
        Ok(connection)
    }

    /// Probes the portal without blocking a Tauri thread. Calling it again is
    /// the re-resolution after a portal restart.
    pub(crate) async fn probe_async(&mut self) -> ProbeOutcome {
        // Without a session bus there is no way to know whether the portal is
        // there: unknown, never absent.
        let Ok(connection) = self.connection().await else {
            return ProbeOutcome::Unknown;
        };
        let mut backend = AshpdProbeBackend {
            registry: AshpdHostRegistry::from_connection(connection),
        };
        probe_portal_with(&mut backend, &self.app_id).await
    }
}

impl ShortcutProbe for PortalProbe {
    fn probe(&mut self) -> ProbeOutcome {
        // The slice 1 seam is synchronous while D-Bus is async. The future
        // runs on Tauri's runtime from its own thread so the probe still works
        // when the caller is already a Tauri task, and a panic becomes
        // `Unknown` — never `Absent`. Async callers await `probe_async`.
        std::thread::scope(|scope| {
            scope
                .spawn(|| tauri::async_runtime::block_on(self.probe_async()))
                .join()
                .unwrap_or(ProbeOutcome::Unknown)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::test_errors;
    use crate::shortcuts::AppIdState;
    use futures::executor::block_on;
    use std::collections::VecDeque;

    const APP_ID: &str = "es.egdev.quorb";

    struct FakeBackend {
        sandboxed: bool,
        register_results: VecDeque<Result<(), ashpd::Error>>,
        version_results: VecDeque<Result<u32, ashpd::Error>>,
        calls: Vec<&'static str>,
        registered: Vec<String>,
    }

    impl FakeBackend {
        fn new(
            sandboxed: bool,
            register_results: Vec<Result<(), ashpd::Error>>,
            version_results: Vec<Result<u32, ashpd::Error>>,
        ) -> Self {
            Self {
                sandboxed,
                register_results: register_results.into(),
                version_results: version_results.into(),
                calls: vec![],
                registered: vec![],
            }
        }
    }

    impl HostRegistry for FakeBackend {
        fn is_sandboxed(&self) -> bool {
            self.sandboxed
        }

        fn register<'a>(&'a mut self, app_id: &'a str) -> BoxFuture<'a, Result<(), ashpd::Error>> {
            self.calls.push("register");
            self.registered.push(app_id.to_owned());
            let result = self.register_results.pop_front().unwrap_or(Ok(()));
            Box::pin(futures::future::ready(result))
        }
    }

    impl PortalProbeBackend for FakeBackend {
        fn global_shortcuts_version<'a>(&'a mut self) -> BoxFuture<'a, Result<u32, ashpd::Error>> {
            self.calls.push("version");
            let result = self
                .version_results
                .pop_front()
                .expect("the probe reads the version once per run");
            Box::pin(futures::future::ready(result))
        }
    }

    #[test]
    fn present_reports_the_version_and_the_resolved_app_id() {
        let mut backend = FakeBackend::new(false, vec![Ok(())], vec![Ok(2)]);
        let outcome = block_on(probe_portal_with(&mut backend, APP_ID));
        assert_eq!(
            outcome,
            ProbeOutcome::Present {
                version: 2,
                app_id: AppIdState::Resolved
            }
        );
        assert_eq!(
            backend.calls,
            vec!["register", "version"],
            "Register goes first, before any other portal call, and nothing else is called"
        );
        assert_eq!(backend.registered, vec![APP_ID.to_owned()]);
    }

    #[test]
    fn register_rejection_still_reports_the_portal_as_present() {
        let mut backend = FakeBackend::new(
            false,
            vec![Err(test_errors::portal_not_allowed())],
            vec![Ok(1)],
        );
        let outcome = block_on(probe_portal_with(&mut backend, APP_ID));
        assert_eq!(
            outcome,
            ProbeOutcome::Present {
                version: 1,
                app_id: AppIdState::Rejected
            }
        );
        assert_ne!(outcome, ProbeOutcome::Absent);
        assert_ne!(outcome, ProbeOutcome::Unknown);
        assert_eq!(backend.calls, vec!["register", "version"]);
    }

    #[test]
    fn empty_app_id_is_present_with_a_missing_app_id() {
        let mut backend = FakeBackend::new(false, vec![Ok(())], vec![Ok(1)]);
        let outcome = block_on(probe_portal_with(&mut backend, "  "));
        assert_eq!(
            outcome,
            ProbeOutcome::Present {
                version: 1,
                app_id: AppIdState::Missing
            }
        );
        assert_eq!(
            backend.calls,
            vec!["version"],
            "nothing to register, so the version read is the only real call"
        );
        assert!(backend.registered.is_empty());
    }

    #[test]
    fn portal_without_registry_is_present_with_registry_unavailable() {
        let mut backend = FakeBackend::new(
            false,
            vec![Err(test_errors::portal_not_found_for(
                "org.freedesktop.host.portal.Registry",
            ))],
            vec![Ok(2)],
        );
        assert_eq!(
            block_on(probe_portal_with(&mut backend, APP_ID)),
            ProbeOutcome::Present {
                version: 2,
                app_id: AppIdState::RegistryUnavailable
            }
        );
    }

    #[test]
    fn missing_portal_on_register_is_absent_and_never_reads_the_version() {
        for error in [
            test_errors::service_unknown(),
            test_errors::name_has_no_owner(),
        ] {
            let mut backend = FakeBackend::new(false, vec![Err(error)], vec![Ok(4)]);
            let outcome = block_on(probe_portal_with(&mut backend, APP_ID));
            assert_eq!(outcome, ProbeOutcome::Absent);
            assert_eq!(
                backend.calls,
                vec!["register"],
                "a missing portal ends the probe: no later call, no half state"
            );
        }
    }

    #[test]
    fn missing_portal_on_the_version_read_is_absent() {
        let mut backend = FakeBackend::new(true, vec![], vec![Err(test_errors::service_unknown())]);
        let outcome = block_on(probe_portal_with(&mut backend, APP_ID));
        assert_eq!(outcome, ProbeOutcome::Absent);
        assert_eq!(backend.calls, vec!["version"]);
        assert!(
            backend.registered.is_empty(),
            "a sandboxed app never sends Register"
        );
    }

    #[test]
    fn portal_without_the_global_shortcuts_interface_is_absent() {
        for error in [
            test_errors::portal_not_found_for("org.freedesktop.portal.GlobalShortcuts"),
            test_errors::unknown_method(),
            test_errors::unknown_interface(),
            test_errors::invalid_args_for("org.freedesktop.portal.GlobalShortcuts"),
        ] {
            let mut backend = FakeBackend::new(true, vec![], vec![Err(error)]);
            assert_eq!(
                block_on(probe_portal_with(&mut backend, APP_ID)),
                ProbeOutcome::Absent,
                "the frontend does not export GlobalShortcuts: no shortcuts portal here"
            );
        }
    }

    #[test]
    fn other_version_failures_are_unknown_never_absent() {
        let mut backend = FakeBackend::new(
            true,
            vec![],
            vec![Err(ashpd::Error::Zbus(zbus::Error::Failure(
                "connection dropped".into(),
            )))],
        );
        let outcome = block_on(probe_portal_with(&mut backend, APP_ID));
        assert_eq!(
            outcome,
            ProbeOutcome::Unknown,
            "the portal is there and the call failed: never reported as absent"
        );
        assert_ne!(outcome, ProbeOutcome::Absent);
    }

    #[test]
    fn probing_again_re_registers_and_does_not_keep_the_previous_state() {
        let mut backend = FakeBackend::new(
            false,
            vec![Err(test_errors::portal_not_allowed()), Ok(())],
            vec![Ok(1), Ok(2)],
        );
        assert_eq!(
            block_on(probe_portal_with(&mut backend, APP_ID)),
            ProbeOutcome::Present {
                version: 1,
                app_id: AppIdState::Rejected
            }
        );
        assert_eq!(
            block_on(probe_portal_with(&mut backend, APP_ID)),
            ProbeOutcome::Present {
                version: 2,
                app_id: AppIdState::Resolved
            },
            "a failed registration leaves nothing behind: the next probe resolves again"
        );
        assert_eq!(
            backend.calls,
            vec!["register", "version", "register", "version"],
            "every probe registers again before reading the version"
        );
    }
}
