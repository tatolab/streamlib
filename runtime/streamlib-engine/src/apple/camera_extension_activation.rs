// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Asking macOS to activate Tato Studio Camera, the Camera Extension in the
//! runtime helper's `Contents/Library/SystemExtensions/`.
//!
//! Only the bundle that carries an extension may ask, so `tatolabd` asks at its
//! start when it runs as the helper's main executable. The first time, macOS
//! tells the person to allow the camera in System Settings; once it is allowed
//! the request completes at once, and a newer extension replaces an older one.

use std::sync::OnceLock;

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSFileManager, NSString};
use objc2_system_extensions::{
    OSSystemExtensionManager, OSSystemExtensionProperties, OSSystemExtensionReplacementAction,
    OSSystemExtensionRequest, OSSystemExtensionRequestDelegate, OSSystemExtensionRequestResult,
};

use crate::apple::coremediaio_virtual_camera::TATO_STUDIO_CAMERA_NAME;

/// The extension's bundle identifier, `CFBundleIdentifier` in
/// `runtime/tatolab-camera-extension/Info.plist`.
const CAMERA_EXTENSION_BUNDLE_IDENTIFIER: &str = "com.tatolab.runtime.camera";

/// Where the extension sits in the bundle that activates it.
const CAMERA_EXTENSION_RELATIVE_TO_THE_BUNDLE: &str =
    "Contents/Library/SystemExtensions/com.tatolab.runtime.camera.systemextension";

define_class!(
    /// Logs what became of the activation request.
    #[unsafe(super(NSObject))]
    #[name = "StreamlibCameraExtensionActivationDelegate"]
    struct CameraExtensionActivationDelegate;

    unsafe impl NSObjectProtocol for CameraExtensionActivationDelegate {}

    unsafe impl OSSystemExtensionRequestDelegate for CameraExtensionActivationDelegate {
        #[unsafe(method(request:actionForReplacingExtension:withExtension:))]
        fn action_for_replacing(
            &self,
            _request: &OSSystemExtensionRequest,
            existing: &OSSystemExtensionProperties,
            replacement: &OSSystemExtensionProperties,
        ) -> OSSystemExtensionReplacementAction {
            // SAFETY: plain property reads.
            let (from, to) = unsafe { (existing.bundleVersion(), replacement.bundleVersion()) };
            tracing::info!(
                from = %from,
                to = %to,
                "{TATO_STUDIO_CAMERA_NAME}: the carried extension replaces the active one"
            );
            OSSystemExtensionReplacementAction::Replace
        }

        #[unsafe(method(requestNeedsUserApproval:))]
        fn request_needs_user_approval(&self, _request: &OSSystemExtensionRequest) {
            tracing::info!(
                "{TATO_STUDIO_CAMERA_NAME}: waiting for the person to allow it in System \
                 Settings › General › Login Items & Extensions › Camera Extensions"
            );
        }

        #[unsafe(method(request:didFinishWithResult:))]
        fn request_did_finish(
            &self,
            _request: &OSSystemExtensionRequest,
            result: OSSystemExtensionRequestResult,
        ) {
            if result == OSSystemExtensionRequestResult::WillCompleteAfterReboot {
                tracing::info!("{TATO_STUDIO_CAMERA_NAME}: active after the next restart");
            } else {
                tracing::info!("{TATO_STUDIO_CAMERA_NAME}: active");
            }
        }

        #[unsafe(method(request:didFailWithError:))]
        fn request_did_fail(&self, _request: &OSSystemExtensionRequest, error: &NSError) {
            tracing::warn!(
                code = error.code(),
                error = %error.localizedDescription(),
                "{TATO_STUDIO_CAMERA_NAME}: macOS refused to activate it"
            );
        }
    }
);

impl CameraExtensionActivationDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: `init` is `NSObject`'s designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// The request, its delegate and the queue it answers on, kept for the life
/// of the process: the request holds its delegate weakly.
struct ActivationInFlight {
    _request: Retained<OSSystemExtensionRequest>,
    _delegate: Retained<CameraExtensionActivationDelegate>,
    _queue: DispatchRetained<DispatchQueue>,
}

// SAFETY: written once, never read; the objects are only touched by the
// framework on the request's own queue.
unsafe impl Send for ActivationInFlight {}
unsafe impl Sync for ActivationInFlight {}

static ACTIVATION_IN_FLIGHT: OnceLock<ActivationInFlight> = OnceLock::new();

/// Ask macOS to activate the Camera Extension when this process's main bundle
/// carries it; a process outside such a bundle asks nothing. Returns at once:
/// the answer is logged as it comes.
pub fn activate_the_carried_camera_extension() {
    if ACTIVATION_IN_FLIGHT.get().is_some() {
        return;
    }
    let main_bundle = NSBundle::mainBundle();
    let carried_extension =
        main_bundle
            .bundlePath()
            .stringByAppendingPathComponent(&NSString::from_str(
                CAMERA_EXTENSION_RELATIVE_TO_THE_BUNDLE,
            ));
    if !NSFileManager::defaultManager().fileExistsAtPath(&carried_extension) {
        tracing::debug!(
            bundle = %main_bundle.bundlePath(),
            "{TATO_STUDIO_CAMERA_NAME}: this runtime carries no Camera Extension, so none is activated"
        );
        return;
    }
    let queue = DispatchQueue::new("com.tatolab.runtime.camera-extension-activation", None);
    // SAFETY: the queue is serial and lives as long as the request.
    let request = unsafe {
        OSSystemExtensionRequest::activationRequestForExtension_queue(
            &NSString::from_str(CAMERA_EXTENSION_BUNDLE_IDENTIFIER),
            &queue,
        )
    };
    let delegate = CameraExtensionActivationDelegate::new();
    // SAFETY: the delegate is kept alive below for the life of the process.
    unsafe {
        request.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        OSSystemExtensionManager::sharedManager().submitRequest(&request);
    }
    tracing::info!(
        extension = %carried_extension,
        "{TATO_STUDIO_CAMERA_NAME}: asked macOS to activate the carried Camera Extension"
    );
    let _ = ACTIVATION_IN_FLIGHT.set(ActivationInFlight {
        _request: request,
        _delegate: delegate,
        _queue: queue,
    });
}
