//! Classification of the D-Bus errors a portal call returns (#312, T3b/T3c).
//!
//! The app-id `Register` and the interface version read need the same two
//! questions answered about an `ashpd::Error`: is the portal frontend missing
//! from the session bus, and does it export the interface that was asked for.
//! Keeping both here — and the error constructors the tests use to cover them
//! without a bus — leaves the error ⇒ state decisions in `app_id.rs` and
//! `probe.rs` free of D-Bus naming details.
//!
//! Absence never shows up when ashpd builds a proxy — the constructor
//! swallows the failure of its `version` read and falls back to version 1 —
//! so it only arrives as the error of a real call, wrapped either as
//! `Error::Zbus` or as `Error::Portal(PortalError::ZBus)`.

/// The zbus error inside an ashpd error, whichever way it arrived.
fn zbus_error(error: &ashpd::Error) -> Option<&zbus::Error> {
    match error {
        ashpd::Error::Zbus(error) => Some(error),
        ashpd::Error::Portal(ashpd::PortalError::ZBus(error)) => Some(error),
        _ => None,
    }
}

/// Is `error` "there is no portal frontend on the session bus"?
pub(crate) fn is_portal_absent(error: &ashpd::Error) -> bool {
    match zbus_error(error) {
        Some(zbus::Error::MethodError(name, ..)) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        ),
        Some(zbus::Error::FDO(error)) => matches!(
            **error,
            zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)
        ),
        _ => false,
    }
}

/// Is `error` "the frontend does not export `interface` (or its method)"?
///
/// `InvalidArgs` only counts when the detail names the interface: that is how
/// the frontend reports an interface it does not implement (the same rule
/// ashpd applies when it builds its proxy).
pub(crate) fn is_interface_missing(error: &ashpd::Error, interface: &str) -> bool {
    if matches!(error, ashpd::Error::PortalNotFound(_)) {
        return true;
    }
    match zbus_error(error) {
        Some(zbus::Error::MethodError(name, message, ..)) => match name.as_str() {
            "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownInterface" => true,
            "org.freedesktop.DBus.Error.InvalidArgs" => message
                .as_deref()
                .is_some_and(|text| text.contains(interface)),
            _ => false,
        },
        Some(zbus::Error::FDO(error)) => match **error {
            zbus::fdo::Error::UnknownMethod(_) | zbus::fdo::Error::UnknownInterface(_) => true,
            zbus::fdo::Error::InvalidArgs(ref text) => text.contains(interface),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod test_errors {
    use zbus::names::{OwnedErrorName, OwnedInterfaceName};

    /// A D-Bus method error with `name`, the shape a failed portal call takes.
    pub(crate) fn method_error(name: &str, message: &str) -> zbus::Error {
        let reply = zbus::Message::method_call("/org/freedesktop/portal/desktop", "Register")
            .expect("valid method call")
            .build(&())
            .expect("valid message");
        let name = OwnedErrorName::try_from(name.to_owned()).expect("valid error name");
        zbus::Error::MethodError(name, Some(message.to_owned()), reply)
    }

    pub(crate) fn service_unknown() -> ashpd::Error {
        ashpd::Error::Zbus(method_error(
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "The name org.freedesktop.portal.Desktop was not provided by any .service files",
        ))
    }

    pub(crate) fn name_has_no_owner() -> ashpd::Error {
        ashpd::Error::Zbus(method_error(
            "org.freedesktop.DBus.Error.NameHasNoOwner",
            "Name org.freedesktop.portal.Desktop was not provided",
        ))
    }

    pub(crate) fn unknown_method() -> ashpd::Error {
        ashpd::Error::Zbus(method_error(
            "org.freedesktop.DBus.Error.UnknownMethod",
            "No such method Register",
        ))
    }

    pub(crate) fn unknown_interface() -> ashpd::Error {
        ashpd::Error::Zbus(method_error(
            "org.freedesktop.DBus.Error.UnknownInterface",
            "No such interface",
        ))
    }

    pub(crate) fn invalid_args_for(interface: &str) -> ashpd::Error {
        ashpd::Error::Zbus(method_error(
            "org.freedesktop.DBus.Error.InvalidArgs",
            &format!("No such interface '{interface}' on object /org/freedesktop/portal/desktop"),
        ))
    }

    pub(crate) fn portal_not_found_for(interface: &str) -> ashpd::Error {
        ashpd::Error::PortalNotFound(
            OwnedInterfaceName::try_from(interface.to_owned()).expect("valid interface name"),
        )
    }

    pub(crate) fn portal_not_allowed() -> ashpd::Error {
        ashpd::Error::Portal(ashpd::PortalError::NotAllowed(
            "App info not found for 'es.egdev.quorb'".into(),
        ))
    }

    pub(crate) fn portal_failed() -> ashpd::Error {
        ashpd::Error::Portal(ashpd::PortalError::Failed("failed".into()))
    }

    pub(crate) fn portal_not_found_error() -> ashpd::Error {
        ashpd::Error::Portal(ashpd::PortalError::NotFound("not found".into()))
    }

    pub(crate) fn portal_invalid_argument() -> ashpd::Error {
        ashpd::Error::Portal(ashpd::PortalError::InvalidArgument("invalid".into()))
    }

    pub(crate) fn portal_exist() -> ashpd::Error {
        ashpd::Error::Portal(ashpd::PortalError::Exist("exists".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::names::OwnedInterfaceName;

    const GLOBAL_SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
    const REGISTRY: &str = "org.freedesktop.host.portal.Registry";

    #[test]
    fn method_error_service_unknown_is_an_absent_portal() {
        for error in [
            test_errors::service_unknown(),
            test_errors::name_has_no_owner(),
        ] {
            assert!(is_portal_absent(&error));
            assert!(!is_interface_missing(&error, GLOBAL_SHORTCUTS));
        }
    }

    #[test]
    fn absent_portal_is_also_recognised_when_wrapped_in_a_portal_error() {
        let wrapped = ashpd::Error::Portal(ashpd::PortalError::ZBus(test_errors::method_error(
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "The name org.freedesktop.portal.Desktop was not provided",
        )));
        assert!(is_portal_absent(&wrapped));
    }

    #[test]
    fn fdo_service_errors_are_an_absent_portal() {
        let service_unknown = ashpd::Error::Zbus(zbus::Error::FDO(Box::new(
            zbus::fdo::Error::ServiceUnknown("absent".into()),
        )));
        let no_owner = ashpd::Error::Zbus(zbus::Error::FDO(Box::new(
            zbus::fdo::Error::NameHasNoOwner("absent".into()),
        )));
        assert!(is_portal_absent(&service_unknown));
        assert!(is_portal_absent(&no_owner));
    }

    #[test]
    fn portal_not_found_is_a_missing_interface() {
        let not_found = ashpd::Error::PortalNotFound(
            OwnedInterfaceName::try_from(GLOBAL_SHORTCUTS.to_owned()).expect("valid interface"),
        );
        assert!(is_interface_missing(&not_found, GLOBAL_SHORTCUTS));
        assert!(!is_portal_absent(&not_found));
    }

    #[test]
    fn unknown_method_and_unknown_interface_are_a_missing_interface() {
        for error in [
            test_errors::unknown_method(),
            test_errors::unknown_interface(),
        ] {
            assert!(is_interface_missing(&error, REGISTRY));
            assert!(!is_portal_absent(&error));
        }
    }

    #[test]
    fn invalid_args_mentioning_the_interface_is_a_missing_interface() {
        let error = test_errors::invalid_args_for(REGISTRY);
        assert!(
            is_interface_missing(&error, REGISTRY),
            "ashpd reads the missing interface from the InvalidArgs detail"
        );
        assert!(
            !is_interface_missing(&error, GLOBAL_SHORTCUTS),
            "the detail names one interface only"
        );
    }

    #[test]
    fn other_failures_are_neither_absent_nor_a_missing_interface() {
        let other = [
            ashpd::Error::Zbus(zbus::Error::Failure("connection dropped".into())),
            ashpd::Error::Zbus(zbus::Error::InputOutput(std::io::Error::other("io").into())),
            ashpd::Error::InvalidAppID,
            test_errors::portal_not_allowed(),
            test_errors::invalid_args_for("org.freedesktop.DBus.Properties"),
        ];
        for error in other {
            assert!(!is_portal_absent(&error), "{error:?}");
            assert!(!is_interface_missing(&error, GLOBAL_SHORTCUTS), "{error:?}");
        }
    }
}
