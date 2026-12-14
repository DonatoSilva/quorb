//! Portal session lifecycle and the real ashpd backend.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use ashpd::desktop::global_shortcuts::{
    BindShortcutsOptions, GlobalShortcuts, ListShortcutsOptions, NewShortcut,
    Shortcut as AshpdShortcut,
};
use ashpd::desktop::{CreateSessionOptions, Session};
use futures::{Stream, StreamExt};

use super::convert::extract_triggers;
use super::intent::{BoundShortcut, PortalShortcut};

/// Event delivered by the portal streams subscribed on the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PortalEvent {
    Activated(String),
    ShortcutsChanged(Vec<BoundShortcut>),
}

/// What the long-lived task reports to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PortalUpdate {
    Activated(String),
    Triggers(BTreeMap<String, String>),
}

pub(crate) type PortalEventStream = Pin<Box<dyn Stream<Item = PortalEvent> + Send + 'static>>;
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Testable boundary over the portal operations the client needs.
pub(crate) trait PortalBackend {
    type Session: Send + Sync;

    fn create_session<'a>(
        &'a mut self,
        app_id: &'a str,
    ) -> BoxFuture<'a, Result<Self::Session, String>>;

    fn subscribe<'a>(
        &'a mut self,
        session: &'a Self::Session,
    ) -> BoxFuture<'a, Result<PortalEventStream, String>>;

    fn bind_shortcuts<'a>(
        &'a mut self,
        session: &'a Self::Session,
        shortcuts: &'a [PortalShortcut],
    ) -> BoxFuture<'a, Result<Vec<BoundShortcut>, String>>;

    fn list_shortcuts<'a>(
        &'a mut self,
        session: &'a Self::Session,
    ) -> BoxFuture<'a, Result<Vec<BoundShortcut>, String>>;
}

/// Creates one session, subscribes to both signal streams, binds the whole
/// batch once, reads the real triggers with `ListShortcuts`, then forwards
/// stream updates. Invoked once per app startup on the long-lived task.
pub(crate) async fn run_session<B: PortalBackend>(
    backend: &mut B,
    app_id: &str,
    batch: &[PortalShortcut],
    on_update: &mut impl FnMut(PortalUpdate),
) -> Result<(), String> {
    let session = backend.create_session(app_id).await?;
    let mut events = backend.subscribe(&session).await?;
    let bound = backend.bind_shortcuts(&session, batch).await?;
    let listed = match backend.list_shortcuts(&session).await {
        Ok(list) => list,
        Err(_) => bound,
    };
    on_update(PortalUpdate::Triggers(extract_triggers(&listed)));
    while let Some(event) = events.next().await {
        match event {
            PortalEvent::Activated(id) => on_update(PortalUpdate::Activated(id)),
            PortalEvent::ShortcutsChanged(shortcuts) => {
                on_update(PortalUpdate::Triggers(extract_triggers(&shortcuts)));
            }
        }
    }
    Ok(())
}

pub(crate) struct AshpdSession {
    proxy: GlobalShortcuts,
    session: Session<GlobalShortcuts>,
}

/// Real `org.freedesktop.portal.GlobalShortcuts` client backed by `ashpd`.
pub(crate) struct AshpdBackend;

impl PortalBackend for AshpdBackend {
    type Session = AshpdSession;

    fn create_session<'a>(
        &'a mut self,
        app_id: &'a str,
    ) -> BoxFuture<'a, Result<Self::Session, String>> {
        Box::pin(async move {
            // #312 T3c registers the app id through HostRegistry on this D-Bus
            // connection before the session call. ashpd's CreateSession takes
            // no app id itself, so T3a only carries the parameter.
            let _ = app_id;
            let proxy = GlobalShortcuts::new().await.map_err(|e| e.to_string())?;
            let session = proxy
                .create_session(CreateSessionOptions::default())
                .await
                .map_err(|e| e.to_string())?;
            Ok(AshpdSession { proxy, session })
        })
    }

    fn subscribe<'a>(
        &'a mut self,
        session: &'a Self::Session,
    ) -> BoxFuture<'a, Result<PortalEventStream, String>> {
        Box::pin(async move {
            let connection = session.proxy.connection().clone();
            let (sender, receiver) = tauri::async_runtime::channel::<PortalEvent>(32);
            let (ready_sender, mut ready_receiver) =
                tauri::async_runtime::channel::<Result<(), String>>(1);
            tauri::async_runtime::spawn(async move {
                let proxy = match GlobalShortcuts::with_connection(connection).await {
                    Ok(proxy) => proxy,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error.to_string())).await;
                        return;
                    }
                };
                let activated = match proxy.receive_activated().await {
                    Ok(stream) => stream,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error.to_string())).await;
                        return;
                    }
                };
                let changed = match proxy.receive_shortcuts_changed().await {
                    Ok(stream) => stream,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error.to_string())).await;
                        return;
                    }
                };
                if ready_sender.send(Ok(())).await.is_err() {
                    return;
                }
                let mut events = futures::stream::select(
                    activated.map(|event| PortalEvent::Activated(event.shortcut_id().to_owned())),
                    changed.map(|event| {
                        PortalEvent::ShortcutsChanged(
                            event.shortcuts().iter().map(bound_from_ashpd).collect(),
                        )
                    }),
                );
                while let Some(event) = events.next().await {
                    if sender.send(event).await.is_err() {
                        break;
                    }
                }
                drop(proxy);
            });
            ready_receiver.recv().await.ok_or_else(String::new)??;
            let stream: PortalEventStream = Box::pin(futures::stream::unfold(
                receiver,
                |mut receiver| async move { receiver.recv().await.map(|event| (event, receiver)) },
            ));
            Ok(stream)
        })
    }

    fn bind_shortcuts<'a>(
        &'a mut self,
        session: &'a Self::Session,
        shortcuts: &'a [PortalShortcut],
    ) -> BoxFuture<'a, Result<Vec<BoundShortcut>, String>> {
        Box::pin(async move {
            let new_shortcuts: Vec<NewShortcut> = shortcuts
                .iter()
                .map(|shortcut| {
                    let new = NewShortcut::new(shortcut.id.clone(), shortcut.description.clone());
                    match shortcut.preferred_trigger.as_deref() {
                        Some(trigger) => new.preferred_trigger(trigger),
                        None => new,
                    }
                })
                .collect();
            let request = session
                .proxy
                .bind_shortcuts(
                    &session.session,
                    &new_shortcuts,
                    None,
                    BindShortcutsOptions::default(),
                )
                .await
                .map_err(|e| e.to_string())?;
            let response = request.response().map_err(|e| e.to_string())?;
            Ok(response.shortcuts().iter().map(bound_from_ashpd).collect())
        })
    }

    fn list_shortcuts<'a>(
        &'a mut self,
        session: &'a Self::Session,
    ) -> BoxFuture<'a, Result<Vec<BoundShortcut>, String>> {
        Box::pin(async move {
            let request = session
                .proxy
                .list_shortcuts(&session.session, ListShortcutsOptions::default())
                .await
                .map_err(|e| e.to_string())?;
            let response = request.response().map_err(|e| e.to_string())?;
            Ok(response.shortcuts().iter().map(bound_from_ashpd).collect())
        })
    }
}

fn bound_from_ashpd(shortcut: &AshpdShortcut) -> BoundShortcut {
    BoundShortcut {
        id: shortcut.id().to_owned(),
        description: shortcut.description().to_owned(),
        trigger_description: shortcut.trigger_description().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::DEFAULT_APP_ID;
    use futures::executor::block_on;

    fn sample_batch() -> Vec<PortalShortcut> {
        vec![
            PortalShortcut {
                id: "toggle".into(),
                description: "Show / hide".into(),
                preferred_trigger: Some("CTRL+ALT+u".into()),
            },
            PortalShortcut {
                id: "open_peak".into(),
                description: "Open peak".into(),
                preferred_trigger: Some("CTRL+ALT+i".into()),
            },
            PortalShortcut {
                id: "refresh".into(),
                description: "Refresh".into(),
                preferred_trigger: Some("CTRL+ALT+r".into()),
            },
        ]
    }

    fn bound(id: &str, trigger: &str) -> BoundShortcut {
        BoundShortcut {
            id: id.into(),
            description: "desc".into(),
            trigger_description: trigger.into(),
        }
    }

    #[derive(Default)]
    struct FakeBackend {
        calls: Vec<&'static str>,
        created: Vec<String>,
        subscribed: usize,
        binds: Vec<Vec<PortalShortcut>>,
        lists: usize,
        bound: Vec<BoundShortcut>,
        listed: Vec<BoundShortcut>,
        events: Vec<PortalEvent>,
    }

    impl PortalBackend for FakeBackend {
        type Session = String;

        fn create_session<'a>(
            &'a mut self,
            app_id: &'a str,
        ) -> BoxFuture<'a, Result<Self::Session, String>> {
            self.calls.push("create");
            self.created.push(app_id.to_owned());
            Box::pin(futures::future::ready(Ok("session".to_owned())))
        }

        fn subscribe<'a>(
            &'a mut self,
            _session: &'a Self::Session,
        ) -> BoxFuture<'a, Result<PortalEventStream, String>> {
            self.calls.push("subscribe");
            self.subscribed += 1;
            let events = std::mem::take(&mut self.events);
            let stream: PortalEventStream = Box::pin(futures::stream::iter(events));
            Box::pin(futures::future::ready(Ok(stream)))
        }

        fn bind_shortcuts<'a>(
            &'a mut self,
            _session: &'a Self::Session,
            shortcuts: &'a [PortalShortcut],
        ) -> BoxFuture<'a, Result<Vec<BoundShortcut>, String>> {
            self.calls.push("bind");
            self.binds.push(shortcuts.to_vec());
            let bound = self.bound.clone();
            Box::pin(futures::future::ready(Ok(bound)))
        }

        fn list_shortcuts<'a>(
            &'a mut self,
            _session: &'a Self::Session,
        ) -> BoxFuture<'a, Result<Vec<BoundShortcut>, String>> {
            self.calls.push("list");
            self.lists += 1;
            let listed = self.listed.clone();
            Box::pin(futures::future::ready(Ok(listed)))
        }
    }

    #[test]
    fn startup_binds_all_three_shortcuts_in_one_batch_then_lists_and_listens() {
        let batch = sample_batch();
        let mut backend = FakeBackend {
            bound: vec![bound("toggle", "CTRL+ALT+x")],
            listed: vec![
                bound("toggle", "CTRL+ALT+u"),
                bound("refresh", "CTRL+SHIFT+r"),
            ],
            events: vec![
                PortalEvent::Activated("toggle".into()),
                PortalEvent::ShortcutsChanged(vec![bound("refresh", "CTRL+ALT+SPACE")]),
            ],
            ..Default::default()
        };
        let mut updates = vec![];
        block_on(run_session(
            &mut backend,
            DEFAULT_APP_ID,
            &batch,
            &mut |update| updates.push(update),
        ))
        .unwrap();
        assert_eq!(backend.created, vec![DEFAULT_APP_ID.to_owned()]);
        assert_eq!(backend.calls, vec!["create", "subscribe", "bind", "list"]);
        assert_eq!(backend.binds.len(), 1, "one single BindShortcuts call");
        assert_eq!(backend.binds[0], batch);
        assert_eq!(backend.lists, 1);
        assert_eq!(backend.subscribed, 1);
        assert_eq!(
            updates,
            vec![
                PortalUpdate::Triggers(BTreeMap::from([
                    ("toggle".into(), "Ctrl+Alt+U".into()),
                    ("refresh".into(), "Ctrl+Shift+R".into()),
                ])),
                PortalUpdate::Activated("toggle".into()),
                PortalUpdate::Triggers(BTreeMap::from([(
                    "refresh".into(),
                    "Ctrl+Alt+Space".into(),
                )])),
            ],
            "ListShortcuts feeds the initial triggers; both streams feed updates"
        );
    }

    #[test]
    fn every_startup_creates_a_session_and_rebinds_once() {
        let batch = sample_batch();
        let mut backend = FakeBackend::default();
        for _ in 0..2 {
            block_on(run_session(
                &mut backend,
                DEFAULT_APP_ID,
                &batch,
                &mut |_| {},
            ))
            .unwrap();
        }
        assert_eq!(
            backend.created.len(),
            2,
            "portal sessions do not persist across startups"
        );
        assert_eq!(backend.binds.len(), 2, "rebind once per startup");
        assert!(backend.binds.iter().all(|call| call == &batch));
    }
}
