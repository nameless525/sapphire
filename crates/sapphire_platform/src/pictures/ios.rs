//! Add a completed PNG to Photos. Both consent and the library transaction are asynchronous.
//! Keep the app's copy even on refusal. A later launch must never ask again on its own.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSError, NSString, NSURL};

#[link(name = "Photos", kind = "framework")]
unsafe extern "C" {}

// PHPhotoLibrary.h declares both enums as NSInteger. Add-only is available since iOS 14.
const ADD_ONLY: isize = 1;
const AUTHORIZED: isize = 3;

pub(super) fn publish(path: &Path, result: Sender<Result<(), String>>) {
    let Some(path) = path.to_str().filter(|_| path.is_absolute()) else {
        let _ = result.send(Err("Photos needs an absolute PNG path".into()));
        return;
    };
    let path = path.to_owned();
    let authorized = RcBlock::new(move |status: isize| {
        if status == AUTHORIZED {
            add(&path, result.clone());
        } else {
            let _ = result.send(Err(format!("Photos did not grant add-only access ({status})")));
        }
    });
    // SAFETY: +requestAuthorizationForAccessLevel:handler: takes PHAccessLevel and a copied
    // void (^)(PHAuthorizationStatus) block. It owns its thread-safe captures until the callback.
    unsafe {
        let _: () = msg_send![class!(PHPhotoLibrary), requestAuthorizationForAccessLevel: ADD_ONLY, handler: &*authorized];
    }
}

fn add(path: &str, result: Sender<Result<(), String>>) {
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), false);
    let requested = Arc::new(AtomicBool::new(false));
    let created = requested.clone();
    let changes = RcBlock::new(move || {
        // SAFETY: this runs inside performChanges. The URL names the complete PNG. The nullable
        // creation request is autoreleased, and its presence distinguishes a change from a no-op.
        let request: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(PHAssetChangeRequest), creationRequestForAssetFromImageAtFileURL: &*url]
        };
        created.store(request.is_some(), Ordering::Release);
    });
    let completed = RcBlock::new(move |success: Bool, _error: *mut NSError| {
        let outcome = if success.as_bool() && requested.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err("Photos could not add the picture".into())
        };
        let _ = result.send(outcome);
    });
    // SAFETY: the shared library is thread-safe. Photos copies the void (^)(void) and
    // void (^)(BOOL, NSError *) blocks. Their captures live independently of the calling thread.
    unsafe {
        let library: Retained<AnyObject> = msg_send![class!(PHPhotoLibrary), sharedPhotoLibrary];
        let _: () = msg_send![&*library, performChanges: &*changes, completionHandler: &*completed];
    }
}
