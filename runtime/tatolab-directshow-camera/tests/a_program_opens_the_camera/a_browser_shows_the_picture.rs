// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The camera as a web page in Edge or Chrome sees it, once it is listed for this user.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use streamlib_windows_virtual_camera_contract::TATO_STUDIO_CAMERA_NAME;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    CreateWellKnownSid, PSID, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, SetTokenInformation,
    TOKEN_ADJUST_DEFAULT, TOKEN_MANDATORY_LABEL, TokenIntegrityLevel, WinMediumLabelSid,
};
use windows::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::Owned;

use super::one_at_a_time;
use super::sending_project::SendingProject;

const PAGE: &str = include_str!("a_browser_shows_the_picture.html");
const BROWSER_SHOWS_BOTH_PICTURES_WITHIN: Duration = Duration::from_secs(90);
const EACH_PICTURE_IS_SENT_FOR: Duration = Duration::from_secs(1);

struct PlainPicture {
    luma_sent: u8,
    gray_shown: u8,
}

const DARK: PlainPicture = PlainPicture {
    luma_sent: 60,
    gray_shown: 51,
};
const LIGHT: PlainPicture = PlainPicture {
    luma_sent: 200,
    gray_shown: 214,
};
const GRAY_TOLERANCE: u8 = 8;

#[test]
#[ignore = "needs the camera listed for this user: run `tatolab enable-virtual-camera` first"]
fn every_installed_browser_shows_each_picture_a_project_sends() {
    let _guard = one_at_a_time();
    lower_this_process_to_what_an_app_a_person_opens_runs_at();
    let project = SendingProject::start();
    let browsers = installed_browsers();
    assert!(!browsers.is_empty(), "neither Edge nor Chrome is installed");
    for browser in browsers {
        assert_the_browser_shows_each_picture(&browser, &project);
    }
    project.stop();
}

fn assert_the_browser_shows_each_picture(browser: &Path, project: &SendingProject) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let page_address = format!(
        "http://{}/#{}",
        listener.local_addr().unwrap(),
        TATO_STUDIO_CAMERA_NAME.replace(' ', "%20")
    );
    let (report_sender, reports) = channel();
    std::thread::spawn(move || serve_the_page_and_hand_on_its_reports(&listener, &report_sender));

    let profile = tempfile::tempdir().unwrap();
    let _running = RunningBrowser::open(browser, profile.path(), &page_address);
    let mut reported = Vec::new();
    let mut pictures = [(DARK, false), (LIGHT, false)];
    let deadline = Instant::now() + BROWSER_SHOWS_BOTH_PICTURES_WITHIN;
    while pictures.iter().any(|(_, seen)| !seen) {
        assert!(
            Instant::now() < deadline,
            "{} did not show both pictures: {reported:?}",
            browser.display()
        );
        for (picture, seen) in &mut pictures {
            for report in reports_while_sending(project, picture.luma_sent, &reports) {
                assert!(
                    !report.starts_with("failed"),
                    "{}: {report}",
                    browser.display()
                );
                *seen |= is_a_pixel_of(&report, picture.gray_shown);
                reported.push(report);
            }
        }
    }
    println!("{} shows each picture: {reported:?}", browser.display());
}

fn reports_while_sending(
    project: &SendingProject,
    luma: u8,
    reports: &Receiver<String>,
) -> Vec<String> {
    let until = Instant::now() + EACH_PICTURE_IS_SENT_FOR;
    let mut received = Vec::new();
    while Instant::now() < until {
        project.send_a_plain_picture(1280, 720, luma);
        match reports.recv_timeout(Duration::from_millis(33)) {
            Ok(report) => received.push(report),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("the page's server ended"),
        }
    }
    received
}

fn is_a_pixel_of(report: &str, gray: u8) -> bool {
    let Some(pixel) = report.strip_prefix("pixel ") else {
        return false;
    };
    pixel
        .split(' ')
        .all(|channel| channel.parse::<u8>().unwrap().abs_diff(gray) <= GRAY_TOLERANCE)
}

fn installed_browsers() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|programs| {
            [
                r"Microsoft\Edge\Application\msedge.exe",
                r"Google\Chrome\Application\chrome.exe",
            ]
            .map(|browser| Path::new(&programs).join(browser))
        })
        .filter(|browser| browser.is_file())
        .collect()
}

struct RunningBrowser(Child);

impl RunningBrowser {
    fn open(browser: &Path, profile: &Path, page_address: &str) -> Self {
        let child = Command::new(browser)
            .args([
                "--headless=new",
                "--no-first-run",
                "--disable-gpu",
                // Allows the page the camera without asking, and names every camera without opening one.
                "--use-fake-ui-for-media-stream",
                // Edge and Chrome otherwise start themselves again when an administrator starts them.
                "--do-not-de-elevate",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(page_address)
            .spawn()
            .unwrap();
        Self(child)
    }
}

impl Drop for RunningBrowser {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve_the_page_and_hand_on_its_reports(listener: &TcpListener, reports: &Sender<String>) {
    for connection in listener.incoming() {
        let reports = reports.clone();
        std::thread::spawn(move || {
            // A browser opens connections it never uses, and drops ones it is done with.
            let _ = connection.and_then(|connection| answer(connection, &reports));
        });
    }
}

fn answer(connection: TcpStream, reports: &Sender<String>) -> std::io::Result<()> {
    let mut request = BufReader::new(connection);
    let mut request_line = String::new();
    request.read_line(&mut request_line)?;
    let mut body_bytes = 0;
    loop {
        let mut header = String::new();
        request.read_line(&mut header)?;
        if header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            body_bytes = value.trim().parse().unwrap();
        }
    }
    let page = if request_line.starts_with("POST ") {
        let mut body = vec![0; body_bytes];
        request.read_exact(&mut body)?;
        let _ = reports.send(String::from_utf8(body).unwrap());
        ""
    } else {
        PAGE
    };
    write!(
        request.get_mut(),
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{page}",
        page.len()
    )
}

/// COM passes over what is registered for one user in a program running at a higher level, as each
/// one a build machine's administrator starts does.
fn lower_this_process_to_what_an_app_a_person_opens_runs_at() {
    let mut medium_level = [0_u32; SECURITY_MAX_SID_SIZE as usize / size_of::<u32>()];
    let medium_level_sid = PSID(medium_level.as_mut_ptr().cast());
    let mut sid_bytes = SECURITY_MAX_SID_SIZE;
    unsafe {
        CreateWellKnownSid(
            WinMediumLabelSid,
            None,
            Some(medium_level_sid),
            &raw mut sid_bytes,
        )
        .unwrap();
        let mut token = Owned::new(HANDLE::default());
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT, &raw mut *token).unwrap();
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: medium_level_sid,
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        SetTokenInformation(
            *token,
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of_val(&label) as u32 + sid_bytes,
        )
        .unwrap();
    }
}
