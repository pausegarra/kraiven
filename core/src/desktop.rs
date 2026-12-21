use crate::store::{message, Result};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

const BUNDLE_ID: &str = "dev.kraiven.desktop";

pub(crate) fn default_data_dir() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|dir| dir.join(BUNDLE_ID))
        .ok_or_else(|| "Could not locate the Kraiven application data folder.".into())
}

pub(crate) fn open(target: impl AsRef<OsStr>) -> Result<()> {
    #[cfg(target_os = "macos")]
    return launch(Command::new("/usr/bin/open").arg("--").arg(target));

    #[cfg(not(target_os = "macos"))]
    launch(Command::new("xdg-open").arg(target))
}

pub(crate) fn reveal(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    return launch(Command::new("/usr/bin/open").args(["-R", "--"]).arg(path));

    #[cfg(not(target_os = "macos"))]
    open(path.parent().unwrap_or(path))
}

fn launch(command: &mut Command) -> Result<()> {
    let output = command.output().map_err(message)?;
    if output.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    let error = error.trim();
    if error.is_empty() {
        return Err(format!("Could not open the item ({})", output.status));
    }
    Err(error.into())
}

#[cfg(target_os = "macos")]
mod notifications {
    use super::BUNDLE_ID;
    use block2::{DynBlock, RcBlock};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::{Bool, ProtocolObject};
    use objc2::{define_class, ClassType};
    use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNUserNotificationCenter,
        UNUserNotificationCenterDelegate,
    };
    use std::sync::OnceLock;

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "KraivenNotificationDelegate"]
        struct NotificationDelegate;

        unsafe impl NSObjectProtocol for NotificationDelegate {}

        unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                completion.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List,));
            }
        }
    );

    // The delegate has no mutable state and notification delivery may call it on any queue.
    unsafe impl Send for NotificationDelegate {}
    unsafe impl Sync for NotificationDelegate {}

    pub(super) fn show(title: &str, body: &str) {
        autoreleasepool(|_| {
            if NSBundle::mainBundle()
                .bundleIdentifier()
                .is_none_or(|id| id.to_string() != BUNDLE_ID)
            {
                return;
            }

            static DELEGATE: OnceLock<Retained<NotificationDelegate>> = OnceLock::new();
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let delegate = DELEGATE
                .get_or_init(|| unsafe { objc2::msg_send![NotificationDelegate::class(), new] });
            center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));

            let title = title.to_owned();
            let body = body.to_owned();
            let completion = RcBlock::new(move |granted: Bool, error: *mut NSError| {
                autoreleasepool(|_| {
                    log_error(error);
                    if !granted.as_bool() {
                        return;
                    }
                    let content = UNMutableNotificationContent::new();
                    content.setTitle(&NSString::from_str(&title));
                    content.setBody(&NSString::from_str(&body));
                    let identifier = NSString::from_str(&uuid::Uuid::new_v4().to_string());
                    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                        &identifier,
                        &content,
                        None,
                    );
                    let completion = RcBlock::new(log_error);
                    UNUserNotificationCenter::currentNotificationCenter()
                        .addNotificationRequest_withCompletionHandler(&request, Some(&completion));
                });
            });
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert,
                &completion,
            );
        });
    }

    fn log_error(error: *mut NSError) {
        if let Some(error) = unsafe { error.as_ref() } {
            eprintln!("Could not send chat notification: {error}");
        }
    }
}

pub(crate) fn notify(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    notifications::show(title, body);
    #[cfg(not(target_os = "macos"))]
    let _ = (title, body);
}
