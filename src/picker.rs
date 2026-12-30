use std::{cell::RefCell, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use tao::{platform::windows::WindowExtWindows, window::Window};
use windows::Win32::{
    Foundation::{ERROR_CANCELLED, HWND, S_OK},
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
    UI::Shell::{
        CDCS_ENABLEDVISIBLE, CDCS_VISIBLE, Common::COMDLG_FILTERSPEC, FDE_OVERWRITE_RESPONSE,
        FDE_SHAREVIOLATION_RESPONSE, FDEOR_DEFAULT, FDESVR_DEFAULT, FOS_ALLOWMULTISELECT,
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FileOpenDialog, IFileDialog,
        IFileDialogControlEvents, IFileDialogControlEvents_Impl, IFileDialogCustomize,
        IFileDialogEvents, IFileDialogEvents_Impl, IFileOpenDialog, IShellItem, IShellItemArray,
        SIGDN_FILESYSPATH,
    },
};
use windows_core::{BOOL, ComObject, HRESULT, Interface, Ref, Result, implement, w};

const ADD_SELECTED: u32 = 100;

pub fn pick(window: &Window) -> Result<Vec<PathBuf>> {
    // Tao and WebView2 initialize COM on this UI thread. The owner lives through Show.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(w!("添加图片或文件夹"))?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_ALLOWMULTISELECT
                | FOS_FORCEFILESYSTEM
                | FOS_FILEMUSTEXIST
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("图片文件"),
            pszSpec: w!("*.png;*.jpg;*.jpeg;*.jfif;*.webp;*.heic;*.heif;*.avif;*.svg"),
        }])?;

        // The shell's Open command navigates into folders. Its native extra button
        // accepts the highlighted items, including folders, without navigating.
        let controls: IFileDialogCustomize = dialog.cast()?;
        controls.AddPushButton(ADD_SELECTED, w!("添加所选(&A)"))?;
        controls.MakeProminent(ADD_SELECTED)?;
        controls.SetControlState(ADD_SELECTED, CDCS_VISIBLE)?;
        let events = ComObject::new(PickerEvents::default());
        let cookie = dialog.Advise(&events.to_interface::<IFileDialogEvents>())?;
        let shown = dialog.Show(Some(HWND(window.hwnd() as _)));
        dialog.Unadvise(cookie)?;
        if let Err(error) = shown {
            if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(Vec::new());
            }
            return Err(error);
        }
        let items = match events.selection.take() {
            Some(selected) => selected,
            None => dialog.GetResults()?,
        };
        (0..items.GetCount()?)
            .map(|i| {
                let name = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = OsString::from_wide(name.as_wide());
                CoTaskMemFree(Some(name.0.cast()));
                Ok(PathBuf::from(path))
            })
            .collect()
    }
}

#[derive(Default)]
#[implement(IFileDialogEvents, IFileDialogControlEvents)]
struct PickerEvents {
    selection: RefCell<Option<IShellItemArray>>,
}

impl IFileDialogControlEvents_Impl for PickerEvents_Impl {
    fn OnButtonClicked(&self, controls: Ref<IFileDialogCustomize>, id: u32) -> Result<()> {
        if id == ADD_SELECTED {
            let dialog: IFileOpenDialog = controls.ok()?.cast()?;
            // Capture the live selection before Close tears down the shell view.
            unsafe {
                let selected = dialog.GetSelectedItems()?;
                if selected.GetCount()? > 0 {
                    self.selection.replace(Some(selected));
                    dialog.Close(S_OK)?;
                }
            }
        }
        Ok(())
    }

    fn OnCheckButtonToggled(&self, _: Ref<IFileDialogCustomize>, _: u32, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn OnItemSelected(&self, _: Ref<IFileDialogCustomize>, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn OnControlActivating(&self, _: Ref<IFileDialogCustomize>, _: u32) -> Result<()> {
        Ok(())
    }
}

impl IFileDialogEvents_Impl for PickerEvents_Impl {
    fn OnSelectionChange(&self, dialog: Ref<IFileDialog>) -> Result<()> {
        let dialog: IFileOpenDialog = dialog.ok()?.cast()?;
        let controls: IFileDialogCustomize = dialog.cast()?;
        unsafe {
            let count = dialog
                .GetSelectedItems()
                .and_then(|items| items.GetCount())
                .unwrap_or(0);
            let state = if count > 0 {
                CDCS_ENABLEDVISIBLE
            } else {
                CDCS_VISIBLE
            };
            controls.SetControlState(ADD_SELECTED, state)
        }
    }

    fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}
