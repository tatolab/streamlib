// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The job objects that end what this process starts: one holding this process and every
//! descendant, which Windows ends with it however it goes, and one for each child with what that
//! child starts, so they can be ended together.

use std::collections::HashMap;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::process::Child;
use std::sync::{LazyLock, Mutex, MutexGuard, Once};

use streamlib_runtime_client_contract::windows_process::open_the_process;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, PROCESS_QUERY_LIMITED_INFORMATION};

/// The job of each child this process holds, by the child's process id.
static JOB_OF_EACH_CHILD: LazyLock<Mutex<HashMap<u32, OwnedHandle>>> =
    LazyLock::new(Mutex::default);

fn the_job_of_each_child() -> MutexGuard<'static, HashMap<u32, OwnedHandle>> {
    JOB_OF_EACH_CHILD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Put this process in a job that Windows ends when this process ends, so every process it
/// starts from then on ends with it. Done once.
pub(super) fn bind_every_process_started_from_here_on_to_this_one() {
    static BOUND: Once = Once::new();
    BOUND.call_once(|| {
        // SAFETY: the pseudo-handle for this process needs no closing.
        let this_process = unsafe { GetCurrentProcess() };
        let bound = a_job_ending_its_processes_when_closed()
            .and_then(|job| put_in_the_job(&job, this_process).map(|()| job));
        match bound {
            // Left open: Windows closes it as this process ends, which ends the others.
            Ok(job) => std::mem::forget(job),
            Err(not_bound) => tracing::warn!(
                "the processes this one starts are not bound to its lifetime, so one can outlive \
                 it: {not_bound}"
            ),
        }
    });
}

/// Put `child`, just started, in a job of its own, which every process it starts from then on
/// joins, until [`end_the_job_of_the_child`] ends them. A process it managed to start before is
/// only in the job that ends with this process.
pub fn hold_the_child_and_what_it_starts_in_a_job_of_its_own(child: &Child) {
    let held = a_job_ending_its_processes_when_closed()
        .and_then(|job| put_in_the_job(&job, child.as_raw_handle()).map(|()| job));
    match held {
        Ok(job) => {
            let mut jobs = the_job_of_each_child();
            jobs.retain(|_, job| a_process_runs_in_the_job(job));
            jobs.insert(child.id(), job);
        }
        Err(not_held) => {
            if !super::a_child_process_has_exited_without_being_reaped(child.id()) {
                tracing::warn!(
                    "child process {} is in no job of its own, so a process it starts can outlive \
                     it: {not_held}",
                    child.id()
                );
            }
        }
    }
}

/// End every process in the job of child `process_id`, saying whether it had one.
pub(super) fn end_the_job_of_the_child(process_id: u32, exit_code: u32) -> bool {
    let Some(job) = the_job_of_each_child().remove(&process_id) else {
        return false;
    };
    // SAFETY: the handle is an open job.
    unsafe { TerminateJobObject(job.as_raw_handle(), exit_code) != 0 }
}

/// Whether process `process_id` runs in the job of child `child_id`.
pub(super) fn the_process_is_in_the_job_of_the_child(process_id: u32, child_id: u32) -> bool {
    let Ok(process) = open_the_process(process_id, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return false;
    };
    let jobs = the_job_of_each_child();
    let Some(job) = jobs.get(&child_id) else {
        return false;
    };
    let mut in_the_job = 0;
    // SAFETY: both handles are open for the duration and the out-parameter outlives the call.
    let read = unsafe {
        IsProcessInJob(
            process.as_raw_handle(),
            job.as_raw_handle(),
            &mut in_the_job,
        )
    };
    read != 0 && in_the_job != 0
}

/// How many processes of a job are told of besides the first.
const MOST_PROCESSES_OF_A_JOB_AFTER_THE_FIRST: usize = 63;

/// `JOBOBJECT_BASIC_PROCESS_ID_LIST`, whose list goes on past its end, with room for that.
#[repr(C)]
struct ProcessesOfAJob {
    told: JOBOBJECT_BASIC_PROCESS_ID_LIST,
    after_the_first: [usize; MOST_PROCESSES_OF_A_JOB_AFTER_THE_FIRST],
}

/// Every process in the job of child `child_id`, the child too, as far as there is room to tell.
pub(crate) fn the_processes_in_the_job_of_the_child(child_id: u32) -> Vec<u32> {
    let mut processes = ProcessesOfAJob {
        told: JOBOBJECT_BASIC_PROCESS_ID_LIST::default(),
        after_the_first: [0; MOST_PROCESSES_OF_A_JOB_AFTER_THE_FIRST],
    };
    let jobs = the_job_of_each_child();
    let Some(job) = jobs.get(&child_id) else {
        return Vec::new();
    };
    // Refused where the job holds more than there is room for, with those there is room for told.
    // SAFETY: the handle is an open job, and the length passed is the structure's own.
    unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicProcessIdList,
            (&raw mut processes).cast(),
            size_of_val(&processes) as u32,
            std::ptr::null_mut(),
        )
    };
    processes
        .told
        .ProcessIdList
        .into_iter()
        .chain(processes.after_the_first)
        .take(processes.told.NumberOfProcessIdsInList as usize)
        .filter_map(|process_id| process_id.try_into().ok())
        .collect()
}

/// A job that lets no process in it leave, not even one started by a launcher whose own job does.
fn a_job_ending_its_processes_when_closed() -> std::io::Result<OwnedHandle> {
    a_job_limited_by(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
}

pub(super) fn a_job_limited_by(limit_flags: u32) -> std::io::Result<OwnedHandle> {
    // SAFETY: both pointers may be null, for the default security and no name.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened, and nothing else owns it.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = limit_flags;
    // SAFETY: the handle is an open job, and the length passed is the structure's own.
    let limited = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    };
    if limited == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(job)
}

pub(super) fn put_in_the_job(job: &OwnedHandle, process: RawHandle) -> std::io::Result<()> {
    // SAFETY: both handles are open for the duration.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Whether the job holds a running process; one that cannot be asked is taken to.
fn a_process_runs_in_the_job(job: &OwnedHandle) -> bool {
    let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: the handle is an open job, and the length passed is the structure's own.
    let read = unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicAccountingInformation,
            (&raw mut accounting).cast(),
            size_of_val(&accounting) as u32,
            std::ptr::null_mut(),
        )
    };
    read == 0 || accounting.ActiveProcesses > 0
}
