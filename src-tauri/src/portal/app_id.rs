//! App-id resolution for the host portal registry (#312, T3c).
//!
//! A non-sandboxed app does not get to pick its portal app id freely (#312,
//! S4): the portal derives it from the systemd scope (`app-<id>-*.scope`) or
//! accepts it through `org.freedesktop.host.portal.Registry.Register`, and
//! both paths require a `.desktop` file with that base name. Resolving the
//! app id is therefore a D-Bus step with four outcomes, not a constant.
//!
//! The step runs on the same connection that later carries the shortcut
//! session and before any portal call, and it is never cached: calling
//! [`resolve_app_id`] again sends `Register` again, which is what a portal
//! restart needs because the portal keeps the registration in memory.

use crate::shortcuts::AppIdState;

use super::{is_interface_missing, is_portal_absent, BoxFuture};

/// One D-Bus step: `org.freedesktop.host.portal.Registry.Register`.
///
/// A trait so every error ⇒ state decision is covered by tests without a bus.
pub(crate) trait HostRegistry {
    /// Whether the process runs inside Flatpak/Snap, where the portal
    /// identifies the app from the sandbox and `Register` does not apply.
    fn is_sandboxed(&self) -> bool;

    /// Sends `Register` for `app_id` over the connection that will carry the
    /// shortcut session, before any other portal call.
    fn register<'a>(&'a mut self, app_id: &'a str) -> BoxFuture<'a, Result<(), ashpd::Error>>;
}

/// Result of the app-id step: one of the four states, or the portal-level
/// reason the state cannot be known at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppIdResolution {
    /// The step finished with a definite app-id state.
    State(AppIdState),
    /// There is no portal frontend on the session bus.
    PortalAbsent,
    /// The portal is there, but the call failed for another reason.
    PortalUnknown,
}

/// Resolves the app-id state. Nothing is cached: every call re-runs the step,
/// so a portal restart is re-resolved by resolving again.
pub(crate) async fn resolve_app_id(
    registry: &mut impl HostRegistry,
    app_id: &str,
) -> AppIdResolution {
    if app_id.trim().is_empty() {
        // Nothing to register, so the portal cannot identify the app.
        return AppIdResolution::State(AppIdState::Missing);
    }
    if registry.is_sandboxed() {
        // Inside Flatpak/Snap the portal derives the app id from the sandbox,
        // so `Register` does not apply (ashpd skips the call). The state is
        // `Resolved` because of that sandbox identity, not because a call that
        // never happened returned `Ok`.
        return AppIdResolution::State(AppIdState::Resolved);
    }
    match registry.register(app_id).await {
        Ok(()) => AppIdResolution::State(AppIdState::Resolved),
        Err(error) => classify_register_error(&error),
    }
}

/// Error ⇒ state for `Register` (#312, T3b/T3c).
fn classify_register_error(error: &ashpd::Error) -> AppIdResolution {
    if is_portal_absent(error) {
        return AppIdResolution::PortalAbsent;
    }
    if is_interface_missing(error, REGISTRY_INTERFACE) {
        // The portal frontend is there but exposes no `Registry` interface
        // (portal older than 1.19.3 in code; 1.19.4 documented).
        return AppIdResolution::State(AppIdState::RegistryUnavailable);
    }
    match error {
        // The registry exists and refused the app id, for example because no
        // `.desktop` with that base name is installed.
        ashpd::Error::Portal(
            ashpd::PortalError::NotAllowed(_)
            | ashpd::PortalError::Failed(_)
            | ashpd::PortalError::NotFound(_)
            | ashpd::PortalError::InvalidArgument(_)
            | ashpd::PortalError::Exist(_),
        ) => AppIdResolution::State(AppIdState::Rejected),
        // Not a valid app id at all: the registry never sees it, so it cannot
        // identify the app either.
        ashpd::Error::InvalidAppID => AppIdResolution::State(AppIdState::Rejected),
        _ => AppIdResolution::PortalUnknown,
    }
}

/// `org.freedesktop.host.portal.Registry`, served by
/// `org.freedesktop.portal.Desktop` at `/org/freedesktop/portal/desktop`.
const REGISTRY_INTERFACE: &str = "org.freedesktop.host.portal.Registry";

/// Real `Register` client over the session-bus connection that later carries
/// the shortcut session (#312, T3c): the portal ties the registration to the
/// D-Bus peer, so both have to share one connection.
pub(crate) struct AshpdHostRegistry {
    connection: zbus::Connection,
}

#[allow(dead_code)]
impl AshpdHostRegistry {
    pub(crate) fn from_connection(connection: zbus::Connection) -> Self {
        Self { connection }
    }

    pub(crate) fn connection(&self) -> &zbus::Connection {
        &self.connection
    }
}

impl HostRegistry for AshpdHostRegistry {
    fn is_sandboxed(&self) -> bool {
        ashpd::is_sandboxed()
    }

    fn register<'a>(&'a mut self, app_id: &'a str) -> BoxFuture<'a, Result<(), ashpd::Error>> {
        Box::pin(async move {
            let app_id: ashpd::AppID = app_id.parse()?;
            // Called on the shared connection, before any other portal call.
            ashpd::register_host_app_with_connection(self.connection.clone(), app_id).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::test_errors;
    use futures::executor::block_on;
    use std::collections::VecDeque;

    struct FakeRegistry {
        sandboxed: bool,
        results: VecDeque<Result<(), ashpd::Error>>,
        registered: Vec<String>,
    }

    impl FakeRegistry {
        fn new(sandboxed: bool, results: Vec<Result<(), ashpd::Error>>) -> Self {
            Self {
                sandboxed,
                results: results.into(),
                registered: vec![],
            }
        }

        fn accepting() -> Self {
            Self::new(false, vec![Ok(())])
        }
    }

    impl HostRegistry for FakeRegistry {
        fn is_sandboxed(&self) -> bool {
            self.sandboxed
        }

        fn register<'a>(&'a mut self, app_id: &'a str) -> BoxFuture<'a, Result<(), ashpd::Error>> {
            self.registered.push(app_id.to_owned());
            let result = self.results.pop_front().unwrap_or(Ok(()));
            Box::pin(futures::future::ready(result))
        }
    }

    #[test]
    fn empty_app_id_is_missing_and_never_calls_register() {
        let mut registry = FakeRegistry::accepting();
        assert_eq!(
            block_on(resolve_app_id(&mut registry, "")),
            AppIdResolution::State(AppIdState::Missing)
        );
        assert!(
            registry.registered.is_empty(),
            "an empty app id cannot be registered: no D-Bus call is attempted"
        );
    }

    #[test]
    fn register_success_resolves_the_app_id() {
        let mut registry = FakeRegistry::accepting();
        let resolution = block_on(resolve_app_id(&mut registry, "es.egdev.quorb"));
        assert_eq!(resolution, AppIdResolution::State(AppIdState::Resolved));
        assert_eq!(
            registry.registered,
            vec!["es.egdev.quorb".to_owned()],
            "Register receives the app id unchanged"
        );
    }

    #[test]
    fn register_rejection_is_rejected_not_resolved() {
        let rejections = [
            test_errors::portal_not_allowed(),
            test_errors::portal_failed(),
            test_errors::portal_not_found_error(),
            test_errors::portal_invalid_argument(),
            test_errors::portal_exist(),
            ashpd::Error::InvalidAppID,
        ];
        for error in rejections {
            let mut registry = FakeRegistry::new(false, vec![Err(error)]);
            let resolution = block_on(resolve_app_id(&mut registry, "es.egdev.quorb"));
            assert_eq!(
                resolution,
                AppIdResolution::State(AppIdState::Rejected),
                "the registry exists and refused this app id"
            );
            assert!(
                !AppIdState::Rejected.is_resolved(),
                "a rejected app id never enables the portal session"
            );
            assert_eq!(
                registry.registered.len(),
                1,
                "the rejection came from a real Register attempt"
            );
        }
    }

    #[test]
    fn portal_without_registry_is_registry_unavailable() {
        let missing = [
            test_errors::portal_not_found_for("org.freedesktop.host.portal.Registry"),
            test_errors::unknown_method(),
            test_errors::unknown_interface(),
        ];
        for error in missing {
            let mut registry = FakeRegistry::new(false, vec![Err(error)]);
            let resolution = block_on(resolve_app_id(&mut registry, "es.egdev.quorb"));
            assert_eq!(
                resolution,
                AppIdResolution::State(AppIdState::RegistryUnavailable),
                "the portal is there but exposes no Registry interface"
            );
            assert!(!AppIdState::RegistryUnavailable.is_resolved());
        }
    }

    #[test]
    fn missing_portal_on_register_is_absent_not_rejected() {
        for error in [
            test_errors::service_unknown(),
            test_errors::name_has_no_owner(),
        ] {
            let mut registry = FakeRegistry::new(false, vec![Err(error)]);
            let resolution = block_on(resolve_app_id(&mut registry, "es.egdev.quorb"));
            assert_eq!(
                resolution,
                AppIdResolution::PortalAbsent,
                "no portal on the bus is not the registry rejecting the app id"
            );
            assert_ne!(resolution, AppIdResolution::State(AppIdState::Rejected));
        }
    }

    #[test]
    fn other_register_failures_are_unknown() {
        let failures = [
            ashpd::Error::Zbus(zbus::Error::Failure("connection dropped".into())),
            ashpd::Error::Portal(ashpd::PortalError::Cancelled("cancelled".into())),
        ];
        for error in failures {
            let mut registry = FakeRegistry::new(false, vec![Err(error)]);
            assert_eq!(
                block_on(resolve_app_id(&mut registry, "es.egdev.quorb")),
                AppIdResolution::PortalUnknown,
                "the portal is there and failed: unknown, never a plain state"
            );
        }
    }

    #[test]
    fn sandboxed_app_never_calls_register_and_is_not_resolved_by_a_skipped_call() {
        // The fake would reject the app id if Register were sent; the sandbox
        // path reports `Resolved` because the portal identifies the app from
        // the sandbox metadata, not because a skipped call returned `Ok`.
        let mut registry = FakeRegistry::new(true, vec![Err(test_errors::portal_not_allowed())]);
        assert_eq!(
            block_on(resolve_app_id(&mut registry, "es.egdev.quorb")),
            AppIdResolution::State(AppIdState::Resolved)
        );
        assert!(
            registry.registered.is_empty(),
            "Register does not apply inside a sandbox"
        );
    }

    #[test]
    fn resolving_again_calls_register_again() {
        let mut registry =
            FakeRegistry::new(false, vec![Err(test_errors::service_unknown()), Ok(())]);
        assert_eq!(
            block_on(resolve_app_id(&mut registry, "es.egdev.quorb")),
            AppIdResolution::PortalAbsent
        );
        assert_eq!(
            block_on(resolve_app_id(&mut registry, "es.egdev.quorb")),
            AppIdResolution::State(AppIdState::Resolved),
            "the resolution is not cached: after the portal comes back it re-registers"
        );
        assert_eq!(
            registry.registered.len(),
            2,
            "Register ran on every resolution"
        );
    }
}
