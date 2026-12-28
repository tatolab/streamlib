// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A folder moved to the Recycle Bin, as File Explorer does it.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::Shell::{
    FOF_NO_UI, FOFX_ADDUNDORECORD, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
    IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
    SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, Result as WindowsResult, implement};

use crate::windows::com::SingleThreadedApartmentOfThisThread;

/// Move `folder` to the Recycle Bin of its drive. A folder Windows would delete for good, as on a
/// drive with no Recycle Bin, is left where it is and refused.
pub(crate) fn move_the_folder_to_the_recycle_bin(folder: &Path) -> Result<(), String> {
    let folder = folder.to_path_buf();
    let folder_named = folder.display().to_string();
    // The shell's file operation runs only in a single-threaded apartment, and this thread may
    // already be in the other kind.
    std::thread::Builder::new()
        .name("recycle-bin".to_owned())
        .spawn(move || recycle_in_an_apartment_of_this_thread(&folder))
        .map_err(|not_started| not_started.to_string())
        .and_then(|recycling| {
            recycling
                .join()
                .unwrap_or_else(|_| Err("the move ended without an answer".to_owned()))
        })
        .map_err(|why| format!("{folder_named} was not moved to the Recycle Bin: {why}"))
}

fn recycle_in_an_apartment_of_this_thread(folder: &Path) -> Result<(), String> {
    let _apartment =
        SingleThreadedApartmentOfThisThread::enter().map_err(|refused| refused.to_string())?;
    recycle(folder)
}

fn recycle(folder: &Path) -> Result<(), String> {
    let the_drive_has_no_recycle_bin = Rc::new(Cell::new(false));
    let performed = perform_the_move(folder, Rc::clone(&the_drive_has_no_recycle_bin));
    if the_drive_has_no_recycle_bin.get() {
        return Err("its drive has no Recycle Bin, or the folder is too large for it".to_owned());
    }
    match performed {
        Ok(true) => Ok(()),
        Ok(false) => Err(
            "Windows stopped the move, as it does while a program has a file in the folder open"
                .to_owned(),
        ),
        Err(refused) => Err(refused.to_string()),
    }
}

/// Whether the whole folder went.
fn perform_the_move(
    folder: &Path,
    the_drive_has_no_recycle_bin: Rc<Cell<bool>>,
) -> WindowsResult<bool> {
    let refuses_to_delete_for_good: IFileOperationProgressSink = RefusesToDeleteForGood {
        the_drive_has_no_recycle_bin,
    }
    .into();
    // SAFETY: every interface is used on the thread that made it, and `folder` outlives the call.
    unsafe {
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        operation.SetOperationFlags(
            FOF_NO_UI | FOFX_ADDUNDORECORD | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE,
        )?;
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None)?;
        operation.DeleteItem(&item, &refuses_to_delete_for_good)?;
        operation.PerformOperations()?;
        Ok(!operation.GetAnyOperationsAborted()?.as_bool())
    }
}

/// Stops the shell where it would delete an item for good.
#[implement(IFileOperationProgressSink)]
struct RefusesToDeleteForGood {
    the_drive_has_no_recycle_bin: Rc<Cell<bool>>,
}

impl IFileOperationProgressSink_Impl for RefusesToDeleteForGood_Impl {
    fn PreDeleteItem(&self, flags: u32, _item: Ref<IShellItem>) -> WindowsResult<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0.cast_unsigned() == 0 {
            self.the_drive_has_no_recycle_bin.set(true);
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn StartOperations(&self) -> WindowsResult<()> {
        Ok(())
    }

    fn FinishOperations(&self, _result: HRESULT) -> WindowsResult<()> {
        Ok(())
    }

    fn PreRenameItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _new_name: &PCWSTR,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PostRenameItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _new_name: &PCWSTR,
        _result: HRESULT,
        _newly_created: Ref<IShellItem>,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PreMoveItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _destination: Ref<IShellItem>,
        _new_name: &PCWSTR,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PostMoveItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _destination: Ref<IShellItem>,
        _new_name: &PCWSTR,
        _result: HRESULT,
        _newly_created: Ref<IShellItem>,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PreCopyItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _destination: Ref<IShellItem>,
        _new_name: &PCWSTR,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PostCopyItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _destination: Ref<IShellItem>,
        _new_name: &PCWSTR,
        _result: HRESULT,
        _newly_created: Ref<IShellItem>,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _result: HRESULT,
        _newly_created: Ref<IShellItem>,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PreNewItem(
        &self,
        _flags: u32,
        _destination: Ref<IShellItem>,
        _new_name: &PCWSTR,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn PostNewItem(
        &self,
        _flags: u32,
        _destination: Ref<IShellItem>,
        _new_name: &PCWSTR,
        _template_name: &PCWSTR,
        _attributes: u32,
        _result: HRESULT,
        _new_item: Ref<IShellItem>,
    ) -> WindowsResult<()> {
        Ok(())
    }

    fn UpdateProgress(&self, _work_total: u32, _work_so_far: u32) -> WindowsResult<()> {
        Ok(())
    }

    fn ResetTimer(&self) -> WindowsResult<()> {
        Ok(())
    }

    fn PauseTimer(&self) -> WindowsResult<()> {
        Ok(())
    }

    fn ResumeTimer(&self) -> WindowsResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
