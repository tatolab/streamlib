// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The camera as a calling app opens it: made by COM's class factory, put in a DirectShow graph,
//! connected to a receiving filter and played, with and without a project sending.

#![cfg(windows)]

mod a_browser_shows_the_picture;
mod graph_that_will_not_reconnect;
mod receivers_own_allocators;
mod receiving_filter;
mod sending_project;

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use graph_that_will_not_reconnect::GraphThatWillNotReconnect;
use receivers_own_allocators::{AllocatorThatRefuses, AllocatorWithLongerRows};
use receiving_filter::{ReceivedPicture, ReceivingFilter};
use sending_project::SendingProject;
use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormat, CameraFormatAtARate, DEFAULT_PICTURE_INTERVAL, PixelLayout,
    VIDEO_INFO_HEADER_BYTES,
};
use streamlib_windows_virtual_camera_contract::camera_picture::{CameraPictureDrawer, still_card};
use streamlib_windows_virtual_camera_contract::registration::TATO_STUDIO_CAMERA_CLASS_ID;
use tato_studio_camera::dll_entry_points::{DllCanUnloadNow, DllGetClassObject};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_FAIL, E_UNEXPECTED, S_FALSE, S_OK};
use windows::Win32::Media::DirectShow::{
    IAMStreamConfig, IBaseFilter, IFilterGraph, IGraphBuilder, IMediaControl, IPin, PIN_INFO,
    State_Running, VFW_E_INVALIDMEDIATYPE, VFW_E_NOT_STOPPED, VIDEO_STREAM_CONFIG_CAPS,
};
use windows::Win32::Media::KernelStreaming::IKsPropertySet;
use windows::Win32::Media::MediaFoundation::{
    AM_MEDIA_TYPE, AMPROPSETID_Pin, CLSID_FilterGraph, PIN_CATEGORY_CAPTURE,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc,
    CoTaskMemFree, IClassFactory,
};
use windows::core::{GUID, Interface, w};

/// The memory's name is one for the session, so one test sends at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const SOON: Duration = Duration::from_secs(5);

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    let guard = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .unwrap();
    guard
}

fn open_the_camera() -> IBaseFilter {
    let class = GUID::from_u128(TATO_STUDIO_CAMERA_CLASS_ID);
    unsafe {
        let mut factory: *mut c_void = std::ptr::null_mut();
        DllGetClassObject(&class, &IClassFactory::IID, &mut factory)
            .ok()
            .unwrap();
        IClassFactory::from_raw(factory)
            .CreateInstance(None)
            .unwrap()
    }
}

fn the_one_pin_of(filter: &IBaseFilter) -> IPin {
    unsafe {
        let pins = filter.EnumPins().unwrap();
        let mut pin = [None, None];
        let mut count = 0;
        assert_eq!(pins.Next(&mut pin, Some(&mut count)), S_FALSE);
        assert_eq!(count, 1);
        pin[0].take().unwrap()
    }
}

/// Take a media type over: the format it names, its memory freed.
unsafe fn format_taken_from(media_type: *mut AM_MEDIA_TYPE) -> CameraFormatAtARate {
    unsafe {
        let header: [u8; VIDEO_INFO_HEADER_BYTES] = (*media_type)
            .pbFormat
            .cast::<[u8; VIDEO_INFO_HEADER_BYTES]>()
            .read();
        CoTaskMemFree(Some((*media_type).pbFormat.cast()));
        CoTaskMemFree(Some(media_type.cast()));
        let word = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let format = CameraFormat {
            pixel_layout: PixelLayout::of_four_character_code(word(64)).unwrap(),
            width: word(52),
            height: word(56),
        };
        CameraFormatAtARate::of_video_info_header(&header, &[format]).unwrap()
    }
}

/// Every format `IAMStreamConfig` offers, as a browser reads them.
fn formats_offered_by(pin: &IPin) -> Vec<CameraFormatAtARate> {
    let stream_config: IAMStreamConfig = pin.cast().unwrap();
    unsafe {
        let (mut count, mut capability_bytes) = (0, 0);
        stream_config
            .GetNumberOfCapabilities(&mut count, &mut capability_bytes)
            .unwrap();
        assert_eq!(
            capability_bytes as usize,
            size_of::<VIDEO_STREAM_CONFIG_CAPS>()
        );
        (0..count)
            .map(|index| {
                let mut media_type = std::ptr::null_mut();
                let mut capability = VIDEO_STREAM_CONFIG_CAPS::default();
                stream_config
                    .GetStreamCaps(index, &mut media_type, (&raw mut capability).cast())
                    .unwrap();
                let format = format_taken_from(media_type);
                assert_eq!(capability.MaxOutputSize.cx as u32, format.format.width);
                assert!(capability.MinFrameInterval <= format.picture_interval);
                format
            })
            .collect()
    }
}

/// A graph playing the camera into a receiving filter.
struct PlayingCamera {
    graph: IGraphBuilder,
    camera_pin: IPin,
    receiver: ReceivingFilter,
    stops_when_dropped: bool,
}

impl PlayingCamera {
    fn start(asked_for: Option<CameraFormatAtARate>) -> Self {
        Self::start_into(ReceivingFilter::new(), asked_for)
    }

    fn start_into(receiver: ReceivingFilter, asked_for: Option<CameraFormatAtARate>) -> Self {
        let camera = open_the_camera();
        let camera_pin = the_one_pin_of(&camera);
        if let Some(asked_for) = asked_for {
            set_format(&camera_pin, asked_for).unwrap();
        }
        unsafe {
            let graph: IGraphBuilder =
                CoCreateInstance(&CLSID_FilterGraph, None, CLSCTX_INPROC_SERVER).unwrap();
            graph.AddFilter(&camera, w!("Camera")).unwrap();
            graph.AddFilter(&receiver.filter, w!("Receiver")).unwrap();
            graph
                .ConnectDirect(&camera_pin, &receiver.pin, None)
                .unwrap();
            graph.cast::<IMediaControl>().unwrap().Run().unwrap();
            Self {
                graph,
                camera_pin,
                receiver,
                stops_when_dropped: true,
            }
        }
    }

    fn let_go_of_it_while_it_runs(mut self) {
        self.stops_when_dropped = false;
    }

    fn stop(&self) {
        unsafe { self.graph.cast::<IMediaControl>().unwrap().Stop() }.unwrap();
    }

    fn wait_for_a_picture(
        &self,
        looks_right: impl Fn(&ReceivedPicture) -> bool,
    ) -> ReceivedPicture {
        self.receiver
            .wait_for_a_picture(SOON, looks_right)
            .expect("the picture never came")
    }
}

impl Drop for PlayingCamera {
    fn drop(&mut self) {
        if self.stops_when_dropped {
            self.stop();
        }
    }
}

fn set_format(pin: &IPin, format: CameraFormatAtARate) -> windows::core::Result<()> {
    let stream_config: IAMStreamConfig = pin.cast().unwrap();
    let mut header = format.video_info_header();
    // The subtype is taken from the format offered with the same layout and size.
    let offered = unsafe {
        let media_type = stream_config.GetFormat().unwrap();
        let mut offered = media_type.read();
        CoTaskMemFree(Some(offered.pbFormat.cast()));
        CoTaskMemFree(Some(media_type.cast()));
        offered.subtype.data1 = format.format.pixel_layout.four_character_code();
        offered.pbFormat = header.as_mut_ptr();
        offered
    };
    unsafe { stream_config.SetFormat(&offered) }
}

/// What a graph does as it goes: connected, each pin keeps the other.
fn disconnect_both(camera_pin: &IPin, receiving_pin: &IPin) {
    unsafe {
        camera_pin.Disconnect().unwrap();
        receiving_pin.Disconnect().unwrap();
    }
}

fn the_format_connected_with(pin: &IPin) -> Option<CameraFormatAtARate> {
    unsafe {
        let mut media_type = AM_MEDIA_TYPE::default();
        pin.ConnectionMediaType(&mut media_type).ok()?;
        let allocated = CoTaskMemAlloc(size_of::<AM_MEDIA_TYPE>()).cast::<AM_MEDIA_TYPE>();
        assert!(!allocated.is_null());
        allocated.write(media_type);
        Some(format_taken_from(allocated))
    }
}

fn format_of(pixel_layout: PixelLayout, width: u32, height: u32) -> CameraFormatAtARate {
    CameraFormatAtARate {
        format: CameraFormat {
            pixel_layout,
            width,
            height,
        },
        picture_interval: DEFAULT_PICTURE_INTERVAL,
    }
}

fn the_still_card_in(format: CameraFormat) -> Vec<u8> {
    let mut drawn = vec![0; format.picture_bytes()];
    let card = still_card(format.width, format.height).unwrap();
    assert!(CameraPictureDrawer::default().draw(&card, format, &mut drawn));
    drawn
}

#[test]
fn the_still_card_plays_while_no_project_sends() {
    let _one = one_at_a_time();
    let playing = PlayingCamera::start(None);
    let picture = playing.wait_for_a_picture(|_| true);
    assert_eq!(picture.format, format_of(PixelLayout::Yuy2, 1280, 720));
    assert!(picture.bytes == the_still_card_in(picture.format.format));

    let first_timed = playing.wait_for_a_picture(|picture| picture.starts_at.is_some());
    let later = playing.wait_for_a_picture(|picture| picture.starts_at > first_timed.starts_at);
    assert!(later.starts_at.unwrap() - first_timed.starts_at.unwrap() < 10_000_000);
}

#[test]
fn a_projects_picture_plays_and_the_card_comes_back_when_it_stops_or_its_runtime_dies() {
    let _one = one_at_a_time();
    let playing = PlayingCamera::start(Some(format_of(PixelLayout::Nv12, 640, 360)));
    let card = the_still_card_in(playing.wait_for_a_picture(|_| true).format.format);
    let is_the_card = |picture: &ReceivedPicture| picture.bytes == card;
    let is_plain = |luma: u8| {
        move |picture: &ReceivedPicture| picture.bytes[..640 * 360].iter().all(|byte| *byte == luma)
    };

    for luma in [60, 90] {
        let project = SendingProject::start();
        project.send_a_plain_picture(1280, 720, luma);
        playing.wait_for_a_picture(is_plain(luma));
        // One picture stays up for as long as its sender runs, past the reader asking after it.
        std::thread::sleep(Duration::from_millis(1500));
        playing.receiver.forget_what_came();
        playing.wait_for_a_picture(is_plain(luma));
        project.stop();
        playing.receiver.forget_what_came();
        playing.wait_for_a_picture(is_the_card);
    }

    let killed = SendingProject::start();
    killed.send_a_plain_picture(1280, 720, 120);
    playing.wait_for_a_picture(is_plain(120));
    killed.die_without_a_word();
    playing.receiver.forget_what_came();
    playing.wait_for_a_picture(is_the_card);
}

#[test]
fn a_program_is_offered_the_size_a_project_sends_first() {
    let _one = one_at_a_time();
    let project = SendingProject::start();
    project.send_a_plain_picture(2560, 1440, 50);
    let camera = open_the_camera();
    let offered = formats_offered_by(&the_one_pin_of(&camera));
    assert_eq!(offered[0], format_of(PixelLayout::Yuy2, 2560, 1440));
    assert!(offered.contains(&format_of(PixelLayout::Nv12, 640, 480)));
    project.stop();
}

#[test]
fn a_format_the_camera_does_not_offer_or_a_change_while_it_plays_is_refused() {
    let _one = one_at_a_time();
    let playing = PlayingCamera::start(None);
    let refusal = set_format(
        &the_one_pin_of(&open_the_camera()),
        format_of(PixelLayout::Yuy2, 1284, 720),
    );
    assert_eq!(refusal.unwrap_err().code(), VFW_E_INVALIDMEDIATYPE);
    let smaller = format_of(PixelLayout::Yuy2, 640, 480);
    assert_eq!(
        set_format(&playing.camera_pin, smaller).unwrap_err().code(),
        VFW_E_NOT_STOPPED
    );
    playing.stop();
    set_format(&playing.camera_pin, smaller).unwrap();
    // The graph connects the two again on a thread of its own.
    let given_up_at = Instant::now() + SOON;
    while the_format_connected_with(&playing.camera_pin) != Some(smaller) {
        assert!(Instant::now() < given_up_at, "the change never came");
        std::thread::sleep(Duration::from_millis(5));
    }
    playing.receiver.forget_what_came();
    unsafe {
        playing
            .graph
            .cast::<IMediaControl>()
            .unwrap()
            .Run()
            .unwrap()
    };
    assert_eq!(playing.wait_for_a_picture(|_| true).format, smaller);
}

#[test]
fn a_format_asked_for_while_connected_in_it_is_still_the_one_after_a_disconnect() {
    let _one = one_at_a_time();
    let camera = open_the_camera();
    let camera_pin = the_one_pin_of(&camera);
    let receiver = ReceivingFilter::new();
    let [connected_in, asked_for_earlier] = [
        format_of(PixelLayout::Nv12, 640, 480),
        format_of(PixelLayout::Yuy2, 320, 240),
    ];
    set_format(&camera_pin, connected_in).unwrap();
    unsafe { camera_pin.Connect(&receiver.pin, None).unwrap() };
    disconnect_both(&camera_pin, &receiver.pin);
    let stream_config: IAMStreamConfig = camera_pin.cast().unwrap();
    let media_type = unsafe { stream_config.GetFormat().unwrap() };
    set_format(&camera_pin, asked_for_earlier).unwrap();
    unsafe {
        camera_pin.Connect(&receiver.pin, Some(media_type)).unwrap();
        assert_eq!(format_taken_from(media_type), connected_in);
    }
    set_format(&camera_pin, connected_in).unwrap();
    disconnect_both(&camera_pin, &receiver.pin);
    let format_now = unsafe { format_taken_from(stream_config.GetFormat().unwrap()) };
    assert_eq!(format_now, connected_in);
}

#[test]
fn a_change_the_graph_refuses_leaves_the_format_asked_for_before() {
    let _one = one_at_a_time();
    let camera = open_the_camera();
    let camera_pin = the_one_pin_of(&camera);
    let before = format_of(PixelLayout::Nv12, 640, 480);
    set_format(&camera_pin, before).unwrap();
    let receiver = ReceivingFilter::new();
    let graph: IFilterGraph = GraphThatWillNotReconnect.into();
    let stream_config: IAMStreamConfig = camera_pin.cast().unwrap();
    unsafe {
        camera.JoinFilterGraph(&graph, w!("Camera")).unwrap();
        camera_pin.Connect(&receiver.pin, None).unwrap();
        let refusal = set_format(&camera_pin, format_of(PixelLayout::Yuy2, 320, 240));
        assert_eq!(refusal.unwrap_err().code(), E_FAIL);
        disconnect_both(&camera_pin, &receiver.pin);
        assert_eq!(
            format_taken_from(stream_config.GetFormat().unwrap()),
            before
        );
        camera.JoinFilterGraph(None, None).unwrap();
    }
}

#[test]
fn a_receiver_whose_own_allocator_refuses_the_pictures_gets_them_in_directshows() {
    let _one = one_at_a_time();
    let receiver = ReceivingFilter::whose_allocator_is(Some(AllocatorThatRefuses.into()));
    let playing = PlayingCamera::start_into(receiver, None);
    let picture = playing.wait_for_a_picture(|_| true);
    assert!(picture.bytes == the_still_card_in(picture.format.format));
}

#[test]
fn rows_are_as_long_as_the_receivers_buffers_ask_and_a_layout_unknown_ends_the_pictures() {
    let _one = one_at_a_time();
    for (pixel_layout, row_bytes, longer_row_bytes) in [
        (PixelLayout::Yuy2, 1280, 1536),
        (PixelLayout::Nv12, 640, 768),
    ] {
        let format = format_of(pixel_layout, 640, 360);
        let (allocator, asks_for_no_known_layout) = AllocatorWithLongerRows::of(format, 768);
        let receiver = ReceivingFilter::whose_allocator_is(Some(allocator));
        let playing = PlayingCamera::start_into(receiver, Some(format));
        let picture = playing.wait_for_a_picture(|_| true);
        let card = the_still_card_in(format.format);
        assert_eq!(
            picture.bytes.len() / longer_row_bytes,
            card.len() / row_bytes
        );
        for (row, card_row) in picture
            .bytes
            .chunks_exact(longer_row_bytes)
            .zip(card.chunks_exact(row_bytes))
        {
            assert!(row[..row_bytes] == *card_row);
        }
        // The buffers after the one that asked name nothing, and are laid out as it asked.
        let later = playing.wait_for_a_picture(|_| true);
        assert_eq!(later.bytes.len(), picture.bytes.len());

        asks_for_no_known_layout.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(500));
        playing.receiver.forget_what_came();
        assert!(
            playing
                .receiver
                .wait_for_a_picture(Duration::from_millis(500), |_| true)
                .is_none()
        );
    }
}

#[test]
fn changes_of_state_asked_for_at_once_neither_hang_nor_lose_the_pictures() {
    struct AskedFromAnyThread(IBaseFilter);
    // SAFETY: DirectShow's filters are called from any thread.
    unsafe impl Sync for AskedFromAnyThread {}

    let _one = one_at_a_time();
    let camera = AskedFromAnyThread(open_the_camera());
    let camera_pin = the_one_pin_of(&camera.0);
    let receiver = ReceivingFilter::new();
    unsafe { camera_pin.Connect(&receiver.pin, None) }.unwrap();
    for _ in 0..50 {
        std::thread::scope(|threads| {
            let camera = &camera;
            threads.spawn(move || unsafe { camera.0.Pause() }.unwrap());
            threads.spawn(move || unsafe { camera.0.Run(0) }.unwrap());
        });
        receiver.forget_what_came();
        assert!(receiver.wait_for_a_picture(SOON, |_| true).is_some());
        unsafe { camera.0.Stop() }.unwrap();
    }
    disconnect_both(&camera_pin, &receiver.pin);
}

#[test]
fn a_program_finds_the_capture_pin_and_the_filter_from_it() {
    let _one = one_at_a_time();
    let camera = open_the_camera();
    let pin = the_one_pin_of(&camera);
    let properties: IKsPropertySet = pin.cast().unwrap();
    unsafe {
        let mut category = GUID::zeroed();
        let mut bytes = 0;
        properties
            .Get(
                &AMPROPSETID_Pin,
                0,
                std::ptr::null(),
                0,
                (&raw mut category).cast(),
                size_of::<GUID>() as u32,
                &mut bytes,
            )
            .unwrap();
        assert_eq!((category, bytes), (PIN_CATEGORY_CAPTURE, 16));

        assert_eq!(camera.FindPin(w!("Capture")).unwrap(), pin);
        let id = pin.QueryId().unwrap();
        assert_eq!(id.to_string().unwrap(), "Capture");
        CoTaskMemFree(Some(id.0.cast_const().cast()));
        assert!(camera.FindPin(w!("Preview")).is_err());

        let mut info = PIN_INFO::default();
        pin.QueryPinInfo(&mut info).unwrap();
        assert_eq!(
            std::mem::ManuallyDrop::into_inner(info.pFilter),
            Some(camera.clone())
        );

        // A pin outliving its filter has none to hand on.
        drop(camera);
        let refusal = pin.QueryPinInfo(&mut PIN_INFO::default());
        assert_eq!(refusal.unwrap_err().code(), E_UNEXPECTED);
    }
}

#[test]
fn nothing_keeps_the_dll_loaded_once_the_camera_is_closed() {
    let _one = one_at_a_time();
    for _ in 0..20 {
        let playing = PlayingCamera::start(None);
        playing.wait_for_a_picture(|_| true);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        assert_eq!(
            unsafe {
                playing
                    .graph
                    .cast::<IMediaControl>()
                    .unwrap()
                    .GetState(1000)
                    .unwrap()
            },
            State_Running.0
        );
        playing.let_go_of_it_while_it_runs();
        assert_eq!(DllCanUnloadNow(), S_OK);
    }
}

#[test]
fn another_class_is_refused() {
    let mut factory: *mut c_void = std::ptr::null_mut();
    let answer =
        unsafe { DllGetClassObject(&GUID::from_u128(7), &IClassFactory::IID, &mut factory) };
    assert_eq!(answer, CLASS_E_CLASSNOTAVAILABLE);
    assert!(factory.is_null());
}
