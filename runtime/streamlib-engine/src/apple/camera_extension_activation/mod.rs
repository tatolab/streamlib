// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Asking macOS to activate Tato Studio Camera, the Camera Extension in the
//! runtime helper's `Contents/Library/SystemExtensions/`.
//!
//! Only the bundle that carries an extension may ask, so `tatolabd` asks at its
//! start when it runs as the helper's main executable. The first time, macOS
//! tells the person to allow the camera in System Settings; once it is allowed
//! the request completes at once, and a newer extension replaces an older one.
//!
//! macOS's answer is kept, and [`tato_studio_camera_state`] checks it against
//! whether the camera's device is actually there. macOS can answer that the
//! extension is on while nothing runs it: when it replaces an extension it
//! submits the new copy's launchd job before the old job is gone, launchd
//! refuses it as already in progress, and macOS records the extension enabled
//! anyway, answering every later request for that version "already active".
//! So when the device has not appeared a while after macOS says the extension
//! is on, the runtime turns it off and on again, once a run, which makes macOS
//! submit its job afresh.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSFileManager, NSString};
use objc2_system_extensions::{
    OSSystemExtensionManager, OSSystemExtensionProperties, OSSystemExtensionReplacementAction,
    OSSystemExtensionRequest, OSSystemExtensionRequestDelegate, OSSystemExtensionRequestResult,
};

use streamlib_runtime_client_contract::local_api_wire_contract::TatoStudioCameraStateOnTheWire;

use crate::apple::coremediaio_virtual_camera::{
    TATO_STUDIO_CAMERA_NAME, WHERE_THE_CAMERA_IS_ALLOWED, tato_studio_camera_device_is_there,
};

/// The extension's bundle identifier, `CFBundleIdentifier` in
/// `runtime/tatolab-camera-extension/Info.plist`.
const CAMERA_EXTENSION_BUNDLE_IDENTIFIER: &str = "com.tatolab.runtime.camera";

/// Where the extension sits in the bundle that activates it.
const CAMERA_EXTENSION_RELATIVE_TO_THE_BUNDLE: &str =
    "Contents/Library/SystemExtensions/com.tatolab.runtime.camera.systemextension";

/// How long after macOS says the extension is on its device may still be on
/// its way.
const DEVICE_APPEARS_WITHIN: Duration = Duration::from_secs(10);

/// `OSSystemExtensionErrorUnsupportedParentBundleLocation`: the app is not in
/// `/Applications`.
const ERROR_APP_OUTSIDE_THE_APPLICATIONS_FOLDER: isize = 3;

/// `OSSystemExtensionErrorForbiddenBySystemPolicy`: a profile the Mac's
/// administrator installed forbids it.
const ERROR_FORBIDDEN_BY_SYSTEM_POLICY: isize = 10;

/// What macOS last answered the activation request.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ActivationAnswer {
    /// No request was made: this process's bundle carries no extension.
    NotAsked,
    /// The request is made and macOS has not answered yet.
    Asked,
    /// macOS waits for the person to allow the extension.
    WaitingForApproval,
    /// macOS said the extension is on, at this instant.
    On(Instant),
    /// macOS said the extension is on, its device never appeared, and turning
    /// it off and on again is under way.
    TurningOffAndOnAgain,
    /// macOS said the extension is on and its device never appeared, even
    /// after turning it off and on again was tried.
    OnWithoutItsDevice,
    /// macOS turns it on only after a restart.
    OnAfterTheNextRestart,
    /// macOS refused, for the reason given in the person's words.
    Refused(String),
}

static ACTIVATION_ANSWER: Mutex<ActivationAnswer> = Mutex::new(ActivationAnswer::NotAsked);

fn record_the_answer(answer: ActivationAnswer) {
    *ACTIVATION_ANSWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = answer;
}

/// Why macOS refused, in words that tell the person what to do.
fn refusal_words_of(error: &NSError) -> String {
    match error.code() {
        ERROR_APP_OUTSIDE_THE_APPLICATIONS_FOLDER => {
            "macOS turns it on only for an app in the Applications folder. Move Tato Studio \
             there and open it again"
                .to_owned()
        }
        ERROR_FORBIDDEN_BY_SYSTEM_POLICY => {
            "A profile your Mac's administrator installed does not allow it".to_owned()
        }
        _ => format!(
            "macOS refused to turn it on ({}). Reinstall Tato Studio and open it again",
            error.localizedDescription()
        ),
    }
}

/// The state of Tato Studio Camera: running whenever its device is there,
/// otherwise what macOS's answer says of why not.
pub(crate) fn tato_studio_camera_state() -> TatoStudioCameraStateOnTheWire {
    if matches!(tato_studio_camera_device_is_there(), Ok(true)) {
        return TatoStudioCameraStateOnTheWire::Running;
    }
    let answer = ACTIVATION_ANSWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    state_without_the_device(&answer, Instant::now())
}

/// The state macOS's `answer` gives while the camera's device is not there.
fn state_without_the_device(
    answer: &ActivationAnswer,
    now: Instant,
) -> TatoStudioCameraStateOnTheWire {
    match answer {
        ActivationAnswer::NotAsked => TatoStudioCameraStateOnTheWire::NotCarried,
        ActivationAnswer::Asked => TatoStudioCameraStateOnTheWire::TurningOn,
        ActivationAnswer::WaitingForApproval => TatoStudioCameraStateOnTheWire::WaitingForApproval,
        ActivationAnswer::On(since) if now.duration_since(*since) < DEVICE_APPEARS_WITHIN => {
            TatoStudioCameraStateOnTheWire::TurningOn
        }
        ActivationAnswer::On(_) | ActivationAnswer::OnWithoutItsDevice => {
            TatoStudioCameraStateOnTheWire::NotRunning
        }
        ActivationAnswer::TurningOffAndOnAgain => TatoStudioCameraStateOnTheWire::TurningOn,
        ActivationAnswer::OnAfterTheNextRestart => {
            TatoStudioCameraStateOnTheWire::WaitingForRestart
        }
        ActivationAnswer::Refused(because) => TatoStudioCameraStateOnTheWire::Refused {
            because: because.clone(),
        },
    }
}

/// What the person does about `state` before playing again.
fn what_the_person_does_in(state: &TatoStudioCameraStateOnTheWire) -> String {
    match state {
        TatoStudioCameraStateOnTheWire::NotCarried => {
            "Open Tato Studio, which carries it, then play again".to_owned()
        }
        TatoStudioCameraStateOnTheWire::TurningOn => {
            "macOS is still turning it on. Play again in a moment".to_owned()
        }
        TatoStudioCameraStateOnTheWire::WaitingForApproval => {
            format!("Allow it in {WHERE_THE_CAMERA_IS_ALLOWED}, then play again")
        }
        TatoStudioCameraStateOnTheWire::WaitingForRestart => {
            "Restart your Mac to finish turning it on, then play again".to_owned()
        }
        TatoStudioCameraStateOnTheWire::NotRunning => format!(
            "macOS did not start it. Turn it off and on again in {WHERE_THE_CAMERA_IS_ALLOWED}, \
             then play again"
        ),
        TatoStudioCameraStateOnTheWire::Refused { because } => {
            format!("{because}, then play again")
        }
        TatoStudioCameraStateOnTheWire::Running => "Play again".to_owned(),
    }
}

/// What the person does before a `VirtualCameraSink` can feed the camera, in
/// the camera's current state.
pub(crate) fn what_the_person_does_while_the_camera_is_not_running() -> String {
    what_the_person_does_in(&tato_studio_camera_state())
}

define_class!(
    /// Records and logs what became of the activation request.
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
            record_the_answer(ActivationAnswer::WaitingForApproval);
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
                record_the_answer(ActivationAnswer::OnAfterTheNextRestart);
                tracing::info!("{TATO_STUDIO_CAMERA_NAME}: active after the next restart");
            } else {
                record_the_answer(ActivationAnswer::On(Instant::now()));
                tracing::info!("{TATO_STUDIO_CAMERA_NAME}: active");
                check_that_the_device_appears();
            }
        }

        #[unsafe(method(request:didFailWithError:))]
        fn request_did_fail(&self, _request: &OSSystemExtensionRequest, error: &NSError) {
            record_the_answer(ActivationAnswer::Refused(refusal_words_of(error)));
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

define_class!(
    /// Turns the extension back on once macOS has turned it off, so its job is
    /// submitted afresh; records and logs what macOS answered otherwise.
    #[unsafe(super(NSObject))]
    #[name = "StreamlibCameraExtensionDeactivationDelegate"]
    struct CameraExtensionDeactivationDelegate;

    unsafe impl NSObjectProtocol for CameraExtensionDeactivationDelegate {}

    unsafe impl OSSystemExtensionRequestDelegate for CameraExtensionDeactivationDelegate {
        #[unsafe(method(request:actionForReplacingExtension:withExtension:))]
        fn action_for_replacing(
            &self,
            _request: &OSSystemExtensionRequest,
            _existing: &OSSystemExtensionProperties,
            _replacement: &OSSystemExtensionProperties,
        ) -> OSSystemExtensionReplacementAction {
            OSSystemExtensionReplacementAction::Replace
        }

        #[unsafe(method(requestNeedsUserApproval:))]
        fn request_needs_user_approval(&self, _request: &OSSystemExtensionRequest) {
            record_the_answer(ActivationAnswer::WaitingForApproval);
            tracing::info!(
                "{TATO_STUDIO_CAMERA_NAME}: turning it off waits for the person's approval"
            );
        }

        #[unsafe(method(request:didFinishWithResult:))]
        fn request_did_finish(
            &self,
            _request: &OSSystemExtensionRequest,
            result: OSSystemExtensionRequestResult,
        ) {
            if result == OSSystemExtensionRequestResult::WillCompleteAfterReboot {
                record_the_answer(ActivationAnswer::OnAfterTheNextRestart);
                tracing::warn!(
                    "{TATO_STUDIO_CAMERA_NAME}: macOS turns it off only after a restart"
                );
            } else {
                tracing::info!("{TATO_STUDIO_CAMERA_NAME}: off, so it is turned on again");
                submit(Submission::Activation);
            }
        }

        #[unsafe(method(request:didFailWithError:))]
        fn request_did_fail(&self, _request: &OSSystemExtensionRequest, error: &NSError) {
            record_the_answer(ActivationAnswer::OnWithoutItsDevice);
            tracing::warn!(
                code = error.code(),
                error = %error.localizedDescription(),
                "{TATO_STUDIO_CAMERA_NAME}: macOS refused to turn it off, so it stays without its device"
            );
        }
    }
);

impl CameraExtensionDeactivationDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: `init` is `NSObject`'s designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// A request, its delegate and the queue it answers on, kept for the life of
/// the process: the request holds its delegate weakly.
struct RequestInFlight {
    _request: Retained<OSSystemExtensionRequest>,
    _delegate: Retained<NSObject>,
    _queue: DispatchRetained<DispatchQueue>,
}

// SAFETY: written once, never read; the objects are only touched by the
// framework on the request's own queue.
unsafe impl Send for RequestInFlight {}

static REQUESTS_IN_FLIGHT: Mutex<Vec<RequestInFlight>> = Mutex::new(Vec::new());

/// Whether this run has asked macOS for the extension at all.
static ACTIVATION_ASKED: AtomicBool = AtomicBool::new(false);

/// Whether this run has turned the extension off and on again, which it does
/// once: a second try would find what the first did.
static TURNED_OFF_AND_ON_AGAIN: AtomicBool = AtomicBool::new(false);

/// What a request asks of macOS.
#[derive(Debug, Clone, Copy)]
enum Submission {
    Activation,
    Deactivation,
}

/// Submit a request for the extension, kept alive for the life of the process.
fn submit(submission: Submission) {
    let queue = DispatchQueue::new("com.tatolab.runtime.camera-extension-activation", None);
    let identifier = NSString::from_str(CAMERA_EXTENSION_BUNDLE_IDENTIFIER);
    // SAFETY: the queue is serial and lives as long as the request; each
    // delegate is kept alive below for the life of the process.
    let (request, delegate) = unsafe {
        match submission {
            Submission::Activation => {
                record_the_answer(ActivationAnswer::Asked);
                let request = OSSystemExtensionRequest::activationRequestForExtension_queue(
                    &identifier,
                    &queue,
                );
                let delegate = CameraExtensionActivationDelegate::new();
                request.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                (request, Retained::into_super(delegate))
            }
            Submission::Deactivation => {
                record_the_answer(ActivationAnswer::TurningOffAndOnAgain);
                let request = OSSystemExtensionRequest::deactivationRequestForExtension_queue(
                    &identifier,
                    &queue,
                );
                let delegate = CameraExtensionDeactivationDelegate::new();
                request.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                (request, Retained::into_super(delegate))
            }
        }
    };
    // SAFETY: the request is fully set up above.
    unsafe { OSSystemExtensionManager::sharedManager().submitRequest(&request) };
    REQUESTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(RequestInFlight {
            _request: request,
            _delegate: delegate,
            _queue: queue,
        });
}

/// Once macOS says the extension is on, look for its device a while later,
/// and turn the extension off and on again when it has not appeared.
fn check_that_the_device_appears() {
    let checked = std::thread::Builder::new()
        .name("tato-studio-camera-device-check".to_owned())
        .spawn(|| {
            std::thread::sleep(DEVICE_APPEARS_WITHIN);
            match tato_studio_camera_device_is_there() {
                Ok(true) => {
                    tracing::info!("{TATO_STUDIO_CAMERA_NAME}: its device is there");
                    return;
                }
                Ok(false) => {}
                Err(unread) => {
                    tracing::warn!(
                        error = %unread,
                        "{TATO_STUDIO_CAMERA_NAME}: its device cannot be looked for, so it is \
                         left as macOS turned it on"
                    );
                    return;
                }
            }
            if TURNED_OFF_AND_ON_AGAIN.swap(true, Ordering::SeqCst) {
                record_the_answer(ActivationAnswer::OnWithoutItsDevice);
                tracing::warn!(
                    "{TATO_STUDIO_CAMERA_NAME}: macOS says it is on, yet its device has not \
                     appeared even after turning it off and on again"
                );
                return;
            }
            tracing::warn!(
                "{TATO_STUDIO_CAMERA_NAME}: macOS says it is on, yet its device has not appeared, \
                 so it is turned off and on again"
            );
            submit(Submission::Deactivation);
        });
    if let Err(no_thread) = checked {
        tracing::warn!(
            error = %no_thread,
            "{TATO_STUDIO_CAMERA_NAME}: its device cannot be checked for"
        );
    }
}

/// Ask macOS to activate the Camera Extension when this process's main bundle
/// carries it; a process outside such a bundle asks nothing. Returns at once:
/// the answer is recorded and logged as it comes.
pub fn activate_the_carried_camera_extension() {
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
    if ACTIVATION_ASKED.swap(true, Ordering::SeqCst) {
        return;
    }
    submit(Submission::Activation);
    tracing::info!(
        extension = %carried_extension,
        "{TATO_STUDIO_CAMERA_NAME}: asked macOS to activate the carried Camera Extension"
    );
}

#[cfg(test)]
mod tests;
