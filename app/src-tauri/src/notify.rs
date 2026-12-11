//! System notifications. A click opens Sténo, on the notification's route when it has one
//! (answer ready, summary…).
//!
//! - macOS: `tauri-plugin-notification` does not report clicks. Sténo delivers its notifications
//!   itself (`NSUserNotificationCenter`) and installs one delegate at start-up, which AppKit calls
//!   on the main thread when a notification is clicked: nothing waits for a click, so an ignored
//!   notification costs nothing and any number of them stay clickable (#1000). Without a bundle
//!   identifier (`tauri dev`), the notification center is unavailable and the plugin is used,
//!   without clicks.
//! - Linux and Windows: the plugin reports the click (`tap`) to the handler registered by
//!   [`init`]; the route travels in `extra`.

use tauri::AppHandle;

/// Click handler for notifications: opens Sténo, on the notification's route if it has one.
/// Called once, on the main thread, at start-up.
pub(crate) fn init(app: &AppHandle) {
    #[cfg(not(target_os = "macos"))]
    {
        use tauri_plugin_notification::NotificationExt;
        let handle = app.clone();
        let _ = app.notification().on_action(move |performed| {
            if performed.action_id() != "tap" {
                return;
            }
            let route = performed.notification().and_then(|n| n.extra().get("route")).and_then(|v| v.as_str()).map(String::from);
            let h = handle.clone();
            let _ = handle.run_on_main_thread(move || crate::tray::show_main(&h, route.as_deref()));
        });
    }
    #[cfg(target_os = "macos")]
    mac::init(app);
}

pub(crate) fn show(app: &AppHandle, title: &str, body: &str, route: Option<&str>) {
    #[cfg(target_os = "macos")]
    if mac::ready() {
        let (title, body, route) = (title.to_string(), body.to_string(), route.map(String::from));
        // The notification center and the click delegate live on the main thread.
        if let Err(e) = app.run_on_main_thread(move || mac::deliver(&title, &body, route)) {
            tracing::warn!("notification: {e}");
        }
        return;
    }
    use tauri_plugin_notification::NotificationExt;
    let n = app.notification().builder().title(title).body(body);
    #[cfg(not(target_os = "macos"))]
    let n = match route {
        Some(route) => n.extra("route", route),
        None => n,
    };
    #[cfg(target_os = "macos")]
    let _ = route;
    if let Err(e) = n.show() {
        tracing::warn!("notification : {e}");
    }
}

/// Routes of the notifications delivered by this process, by notification identifier, so a click
/// can open the right page. Notification Center never says when a notification is removed without
/// a click, so only the most recent [`Routes::CAPACITY`] are kept: a click on an older one opens
/// Sténo on its home page.
#[cfg(any(target_os = "macos", test))]
struct Routes {
    next: u64,
    entries: std::collections::VecDeque<(String, Option<String>)>,
}

#[cfg(any(target_os = "macos", test))]
impl Routes {
    const CAPACITY: usize = 64;

    const fn new() -> Self {
        Self { next: 0, entries: std::collections::VecDeque::new() }
    }

    /// Records a new notification and returns its identifier, unique within this process and
    /// across launches (`launch` tells launches apart), since Notification Center replaces a
    /// delivered notification that has the same identifier.
    fn add(&mut self, launch: u128, route: Option<String>) -> String {
        self.next += 1;
        let id = format!("steno-{launch}-{}", self.next);
        if self.entries.len() == Self::CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back((id.clone(), route));
        id
    }

    /// The route of a clicked notification (`None`: none, or unknown), forgotten afterwards.
    fn take(&mut self, id: &str) -> Option<String> {
        let i = self.entries.iter().position(|(known, _)| known == id)?;
        self.entries.remove(i).and_then(|(_, route)| route)
    }
}

#[cfg(target_os = "macos")]
#[expect(deprecated, reason = "NSUserNotification still works; UserNotifications needs a signed app and a permission prompt")]
mod mac {
    use super::Routes;
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{NSBundle, NSString, NSUserNotification, NSUserNotificationCenter, NSUserNotificationCenterDelegate};
    use std::sync::{Mutex, OnceLock};
    use tauri::AppHandle;

    /// The app, for the click delegate; set once the delegate is installed.
    static APP: OnceLock<AppHandle> = OnceLock::new();
    static ROUTES: Mutex<Routes> = Mutex::new(Routes::new());

    /// Tells this launch's notification identifiers apart from the previous launches'.
    fn launch() -> u128 {
        static LAUNCH: OnceLock<u128> = OnceLock::new();
        *LAUNCH.get_or_init(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default())
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this class does not implement
        // `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "StenoNotificationClickDelegate"]
        struct ClickDelegate;

        // SAFETY: NSObjectProtocol has no extra requirements.
        unsafe impl NSObjectProtocol for ClickDelegate {}

        // SAFETY: the method below has the signature the protocol declares.
        unsafe impl NSUserNotificationCenterDelegate for ClickDelegate {
            #[unsafe(method(userNotificationCenter:didActivateNotification:))]
            fn did_activate(&self, center: &NSUserNotificationCenter, notification: &NSUserNotification) {
                clicked(center, notification);
            }
        }
    );

    impl ClickDelegate {
        #[expect(unsafe_code, reason = "a class defined with `define_class!` is initialised with `msg_send!`")]
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            // SAFETY: `init` is NSObject's designated initialiser, which this class inherits
            // unchanged; it returns the initialised object.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Installs the click delegate (main thread, once). Leaves the plugin in charge when the
    /// process has no bundle identifier: `defaultUserNotificationCenter` has no center for it.
    #[expect(unsafe_code, reason = "`setDelegate` does not retain the delegate")]
    pub(super) fn init(app: &AppHandle) {
        let Some(mtm) = MainThreadMarker::new() else {
            tracing::warn!("notifications: not on the main thread, clicks are not handled");
            return;
        };
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            tracing::info!("notifications: no bundle identifier (development build), clicks are not handled");
            return;
        }
        if APP.set(app.clone()).is_err() {
            return;
        }
        let delegate = ClickDelegate::new(mtm);
        let center = NSUserNotificationCenter::defaultUserNotificationCenter();
        // SAFETY: the center keeps an unretained reference to its delegate; this one is leaked
        // just below, so it stays alive until the process exits.
        unsafe { center.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        std::mem::forget(delegate);
        let _ = launch();
    }

    /// Whether [`init`] installed the click delegate.
    pub(super) fn ready() -> bool {
        APP.get().is_some()
    }

    /// Shows a notification (main thread); its route waits in [`ROUTES`] for a click.
    pub(super) fn deliver(title: &str, body: &str, route: Option<String>) {
        let id = ROUTES.lock().map(|mut r| r.add(launch(), route)).unwrap_or_default();
        let n = NSUserNotification::new();
        n.setTitle(Some(&NSString::from_str(title)));
        n.setInformativeText(Some(&NSString::from_str(body)));
        n.setIdentifier(Some(&NSString::from_str(&id)));
        NSUserNotificationCenter::defaultUserNotificationCenter().deliverNotification(&n);
    }

    /// A notification was clicked (main thread): removes it from Notification Center and opens
    /// Sténo on its route.
    fn clicked(center: &NSUserNotificationCenter, notification: &NSUserNotification) {
        let route = notification.identifier().and_then(|id| ROUTES.lock().ok().and_then(|mut r| r.take(&id.to_string())));
        center.removeDeliveredNotification(notification);
        if let Some(app) = APP.get() {
            crate::tray::show_main(app, route.as_deref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Routes;

    /// Each notification gets its own identifier, which a click turns back into its route, once.
    #[test]
    fn a_click_finds_the_route_of_its_notification() {
        let mut routes = Routes::new();
        let live = routes.add(7, Some("/live".into()));
        let plain = routes.add(7, None);
        let settings = routes.add(7, Some("/settings?section=audio".into()));
        assert_ne!(live, settings);
        assert_ne!(live, plain);
        assert_eq!(routes.take(&settings).as_deref(), Some("/settings?section=audio"));
        assert_eq!(routes.take(&live).as_deref(), Some("/live"));
        assert_eq!(routes.take(&plain), None);
        assert_eq!(routes.take(&live), None, "a route is used once");
        assert_eq!(routes.take("steno-1-1"), None, "a notification from another launch");
    }

    /// Identifiers differ between launches, so a new notification never replaces an old one.
    #[test]
    fn identifiers_differ_between_launches() {
        assert_ne!(Routes::new().add(1, None), Routes::new().add(2, None));
    }

    /// Only the most recent notifications are remembered: the oldest route is dropped first, and
    /// any number of notifications can be shown.
    #[test]
    fn only_the_most_recent_routes_are_kept() {
        let mut routes = Routes::new();
        let ids: Vec<String> = (0..Routes::CAPACITY + 1).map(|i| routes.add(1, Some(format!("/r{i}")))).collect();
        assert_eq!(routes.entries.len(), Routes::CAPACITY);
        assert_eq!(routes.take(&ids[0]), None);
        assert_eq!(routes.take(&ids[1]).as_deref(), Some("/r1"));
        assert_eq!(routes.take(&ids[Routes::CAPACITY]).as_deref(), Some(&*format!("/r{}", Routes::CAPACITY)));
    }
}
