//! Virtual file stream drag-and-drop (`IDataObject` + `CFSTR_FILEDESCRIPTORW` +
//! `CFSTR_FILECONTENTS` + `DoDragDrop`).
//!
//! Allows dragging files directly from a HyperZip archive into Windows Explorer
//! or Desktop with on-demand decompression via COM `IStream` without pre-extracting
//! the entire archive to a temporary folder.

use crate::WinResult;
#[cfg(not(windows))]
use crate::WinError;
use std::sync::Arc;

/// Descriptor of a virtual file offered during an OLE drag-and-drop operation.
#[derive(Debug, Clone)]
pub struct VirtualDragItem {
    /// Relative path inside the drop target (e.g. `docs/readme.txt` or `photo.png`).
    pub relative_path: String,
    /// Uncompressed file size in bytes.
    pub size: u64,
    /// True if this item represents a directory.
    pub is_dir: bool,
}

/// Callback invoked on-demand by Windows Explorer when it requests the bytes of
/// item at `index` during a drop.
pub type VirtualContentProvider = Arc<dyn Fn(usize) -> Result<Vec<u8>, String> + Send + Sync>;

/// Initiate a native Windows OLE `DoDragDrop` virtual file drag session.
///
/// Explorer queries `CFSTR_FILEDESCRIPTORW` for the file list and then invokes
/// `provider(index)` via `CFSTR_FILECONTENTS` (`TYMED_ISTREAM`) only when the
/// user actually drops onto a target folder.
pub fn start_virtual_file_drag(
    items: Vec<VirtualDragItem>,
    provider: VirtualContentProvider,
) -> WinResult<bool> {
    if items.is_empty() {
        return Ok(false);
    }

    #[cfg(windows)]
    {
        win_impl::do_virtual_drag(items, provider)
    }

    #[cfg(not(windows))]
    {
        let _ = (items, provider);
        Err(WinError::Unsupported)
    }
}

#[cfg(windows)]
mod win_impl {
    use super::{VirtualContentProvider, VirtualDragItem};
    use crate::{WinError, WinResult};
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use windows::core::{implement, w, Error, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
        DV_E_LINDEX, E_NOTIMPL, FILETIME, S_FALSE, S_OK,
    };
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl,
        IEnumSTATDATA, IStream, DATADIR_GET, DVASPECT_CONTENT, FORMATETC, STGMEDIUM,
        STGMEDIUM_0, TYMED_HGLOBAL, TYMED_ISTREAM,
    };
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GHND, GLOBAL_ALLOC_FLAGS,
    };
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, DROPEFFECT, DROPEFFECT_COPY,
    };
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Shell::{
        SHCreateMemStream, FD_ATTRIBUTES, FD_FILESIZE, FILEDESCRIPTORW, FILEGROUPDESCRIPTORW,
    };
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};

    fn cf_file_descriptor() -> u16 {
        static CF: OnceLock<u16> = OnceLock::new();
        *CF.get_or_init(|| unsafe {
            RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16
        })
    }

    fn cf_file_contents() -> u16 {
        static CF: OnceLock<u16> = OnceLock::new();
        *CF.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("FileContents")) as u16 })
    }

    #[implement(IDropSource)]
    struct SimpleDropSource;

    impl IDropSource_Impl for SimpleDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: windows::Win32::Foundation::BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            if (grfkeystate & MK_LBUTTON) == MODIFIERKEYS_FLAGS(0) {
                return DRAGDROP_S_DROP;
            }
            S_OK
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    #[implement(IEnumFORMATETC)]
    struct FormatEnumerator {
        formats: Vec<FORMATETC>,
        index: std::sync::atomic::AtomicUsize,
    }

    impl IEnumFORMATETC_Impl for FormatEnumerator_Impl {
        fn Next(
            &self,
            celt: u32,
            rgelt: *mut FORMATETC,
            pceltfetched: *mut u32,
        ) -> HRESULT {
            let mut fetched = 0u32;
            for i in 0..celt {
                let idx = self.index.load(std::sync::atomic::Ordering::SeqCst);
                if idx >= self.formats.len() {
                    break;
                }
                unsafe {
                    *rgelt.add(i as usize) = self.formats[idx];
                }
                self.index
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                fetched += 1;
            }
            if !pceltfetched.is_null() {
                unsafe {
                    *pceltfetched = fetched;
                }
            }
            if fetched == celt {
                S_OK
            } else {
                S_FALSE
            }
        }

        fn Skip(&self, celt: u32) -> windows::core::Result<()> {
            let cur = self.index.load(std::sync::atomic::Ordering::SeqCst);
            let next = cur.saturating_add(celt as usize);
            self.index
                .store(next.min(self.formats.len()), std::sync::atomic::Ordering::SeqCst);
            if next <= self.formats.len() {
                Ok(())
            } else {
                Err(Error::from(S_FALSE))
            }
        }

        fn Reset(&self) -> windows::core::Result<()> {
            self.index.store(0, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }

        fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
            let cloned = FormatEnumerator {
                formats: self.formats.clone(),
                index: std::sync::atomic::AtomicUsize::new(
                    self.index.load(std::sync::atomic::Ordering::SeqCst),
                ),
            };
            Ok(cloned.into())
        }
    }

    #[implement(IDataObject)]
    struct VirtualFileDataObject {
        items: Vec<VirtualDragItem>,
        provider: VirtualContentProvider,
    }

    impl VirtualFileDataObject {
        fn build_descriptor_hglobal(&self) -> windows::core::Result<STGMEDIUM> {
            let count = self.items.len();
            let header_size = std::mem::size_of::<u32>();
            let item_size = std::mem::size_of::<FILEDESCRIPTORW>();
            let total_bytes = header_size + count * item_size;

            unsafe {
                let hmem = GlobalAlloc(GLOBAL_ALLOC_FLAGS(GHND.0), total_bytes)?;
                let ptr = GlobalLock(hmem);
                if ptr.is_null() {
                    return Err(Error::from_win32());
                }

                let fgd = ptr as *mut FILEGROUPDESCRIPTORW;
                (*fgd).cItems = count as u32;

                let base_fgd = ptr as *mut u8;
                let items_ptr = base_fgd.add(header_size) as *mut FILEDESCRIPTORW;

                for (idx, item) in self.items.iter().enumerate() {
                    let mut fd = FILEDESCRIPTORW::default();
                    fd.dwFlags = (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32;
                    fd.dwFileAttributes = if item.is_dir {
                        FILE_ATTRIBUTE_DIRECTORY.0
                    } else {
                        FILE_ATTRIBUTE_NORMAL.0
                    };
                    fd.nFileSizeHigh = (item.size >> 32) as u32;
                    fd.nFileSizeLow = (item.size & 0xFFFF_FFFF) as u32;
                    fd.ftLastWriteTime = FILETIME::default();

                    let win_path = item.relative_path.replace('/', "\\");
                    let utf16: Vec<u16> = win_path.encode_utf16().take(259).collect();
                    for (i, ch) in utf16.iter().enumerate() {
                        fd.cFileName[i] = *ch;
                    }
                    fd.cFileName[utf16.len()] = 0;

                    *items_ptr.add(idx) = fd;
                }

                let _ = GlobalUnlock(hmem);
                Ok(STGMEDIUM {
                    tymed: TYMED_HGLOBAL.0 as u32,
                    u: STGMEDIUM_0 { hGlobal: hmem },
                    pUnkForRelease: std::mem::ManuallyDrop::new(None),
                })
            }
        }

        fn build_contents_stream(&self, lindex: i32) -> windows::core::Result<STGMEDIUM> {
            if lindex < 0 || (lindex as usize) >= self.items.len() {
                return Err(Error::from(DV_E_LINDEX));
            }
            let idx = lindex as usize;
            let data = if self.items[idx].is_dir {
                Vec::new()
            } else {
                (self.provider)(idx).map_err(|_| Error::from(DV_E_LINDEX))?
            };

            unsafe {
                let stream: Option<IStream> = if data.is_empty() {
                    SHCreateMemStream(None)
                } else {
                    SHCreateMemStream(Some(&data))
                };
                let stream = stream.ok_or_else(Error::from_win32)?;
                Ok(STGMEDIUM {
                    tymed: TYMED_ISTREAM.0 as u32,
                    u: STGMEDIUM_0 {
                        pstm: std::mem::ManuallyDrop::new(Some(stream)),
                    },
                    pUnkForRelease: std::mem::ManuallyDrop::new(None),
                })
            }
        }
    }

    impl IDataObject_Impl for VirtualFileDataObject_Impl {
        fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            let fmt = unsafe { &*pformatetcin };
            if fmt.cfFormat == cf_file_descriptor()
                && (fmt.tymed & TYMED_HGLOBAL.0 as u32) != 0
            {
                return self.build_descriptor_hglobal();
            }
            if fmt.cfFormat == cf_file_contents()
                && (fmt.tymed & TYMED_ISTREAM.0 as u32) != 0
            {
                return self.build_contents_stream(fmt.lindex);
            }
            Err(Error::from(DV_E_FORMATETC))
        }

        fn GetDataHere(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *mut STGMEDIUM,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
            let fmt = unsafe { &*pformatetc };
            if fmt.cfFormat == cf_file_descriptor()
                && (fmt.tymed & TYMED_HGLOBAL.0 as u32) != 0
            {
                return S_OK;
            }
            if fmt.cfFormat == cf_file_contents()
                && (fmt.tymed & TYMED_ISTREAM.0 as u32) != 0
            {
                return S_OK;
            }
            DV_E_FORMATETC
        }

        fn GetCanonicalFormatEtc(
            &self,
            _pformatectin: *const FORMATETC,
            pformatetcout: *mut FORMATETC,
        ) -> HRESULT {
            unsafe {
                if !pformatetcout.is_null() {
                    (*pformatetcout).ptd = std::ptr::null_mut();
                }
            }
            windows::Win32::Foundation::DATA_S_SAMEFORMATETC
        }

        fn SetData(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *const STGMEDIUM,
            _frelease: windows::Win32::Foundation::BOOL,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
            if dwdirection != DATADIR_GET.0 as u32 {
                return Err(Error::from(E_NOTIMPL));
            }
            let formats = vec![
                FORMATETC {
                    cfFormat: cf_file_descriptor(),
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                },
                FORMATETC {
                    cfFormat: cf_file_contents(),
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_ISTREAM.0 as u32,
                },
            ];
            let enumerator = FormatEnumerator {
                formats,
                index: std::sync::atomic::AtomicUsize::new(0),
            };
            Ok(enumerator.into())
        }

        fn DAdvise(
            &self,
            _pformatetc: *const FORMATETC,
            _advf: u32,
            _padvsink: Option<&IAdviseSink>,
        ) -> windows::core::Result<u32> {
            Err(Error::from(E_NOTIMPL))
        }

        fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(Error::from(E_NOTIMPL))
        }
    }

    pub fn do_virtual_drag(
        items: Vec<VirtualDragItem>,
        provider: VirtualContentProvider,
    ) -> WinResult<bool> {
        let _ = PCWSTR::null();
        let _ = std::ptr::null::<c_void>();
        unsafe {
            let _ = OleInitialize(None);
            let data_obj: IDataObject = VirtualFileDataObject { items, provider }.into();
            let drop_src: IDropSource = SimpleDropSource.into();
            let mut effect = DROPEFFECT(0);
            let hr = DoDragDrop(&data_obj, &drop_src, DROPEFFECT_COPY, &mut effect);
            if hr == DRAGDROP_S_DROP {
                Ok((effect.0 & DROPEFFECT_COPY.0) != 0)
            } else if hr == DRAGDROP_S_CANCEL {
                Ok(false)
            } else {
                Err(WinError::Api(format!("DoDragDrop returned HRESULT {:?}", hr)))
            }
        }
    }
}
