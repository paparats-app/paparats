//! Windows API calls (`windows` 0.62). This file is the crate's only `unsafe` code
//! (`#[allow(unsafe_code)]` on `mod sys` in `lib.rs`); every block states why it is sound.
//! Strings handed to Windows are NUL-terminated UTF-16 buffers that outlive the call, every
//! handle is owned by exactly one guard, and nothing borrowed from Windows outlives its owner.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::marker::PhantomData;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::Uri;
use windows::Management::Deployment::{DeploymentOptions, DeploymentResult, PackageManager};
use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{
    ERROR_CANCELLED, HANDLE, HWND, INVALID_HANDLE_VALUE, RPC_E_CHANGED_MODE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Security::Cryptography::Catalog::{
    CATALOG_INFO, CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
    CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
    CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext,
};
use windows::Win32::Security::Cryptography::{
    CERT_CONTEXT, CERT_NAME_ISSUER_FLAG, CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_NAME_STR_REVERSE_FLAG,
    CERT_STRING_TYPE, CERT_X500_NAME_STR, CertGetNameStringW, CertNameToStrW, X509_ASN_ENCODING,
};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO, WINTRUST_DATA,
    WINTRUST_DATA_UNION_CHOICE, WINTRUST_FILE_INFO, WTD_CHOICE_CATALOG, WTD_CHOICE_FILE,
    WTD_REVOCATION_CHECK_CHAIN, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain,
    WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::ApplicationInstallationAndServicing::{
    MSIDBOPEN_READONLY, MSIHANDLE, MsiDatabaseOpenViewW, MsiGetSummaryInformationW,
    MsiOpenDatabaseW, MsiRecordGetStringW, MsiSummaryInfoGetPropertyW, MsiViewExecute,
    MsiViewFetch,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RegGetValueW};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_System,
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    IShellItem, IShellLinkW, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SEE_MASK_NOCLOSEPROCESS, SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetKnownFolderPath,
    SIGDN_FILESYSPATH, ShellExecuteExW, ShellLink,
};
use windows::core::{GUID, HRESULT, HSTRING, Interface, Owned, PCWSTR, PWSTR, w};
use windows_collections::IIterable;

use super::{KnownFolder, MsiInfo};
use crate::InstallError;
use crate::authenticode::{AuthenticodeError, SignatureSource, SignerInfo, Verdict, classify};

// ---------------------------------------------------------------------------------------------
// Helpers

/// NUL-terminated UTF-16.
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// UTF-16 up to the first NUL.
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn describe(e: &windows::core::Error) -> String {
    format!("{:#010x} {}", e.code().0, e.message())
}

fn system(e: windows::core::Error) -> InstallError {
    InstallError::System(describe(&e))
}

fn auth_system(e: windows::core::Error) -> AuthenticodeError {
    AuthenticodeError::System(describe(&e))
}

// ---------------------------------------------------------------------------------------------
// Known folders

pub(crate) fn known_folder(folder: KnownFolder) -> Result<PathBuf, InstallError> {
    let id: GUID = match folder {
        KnownFolder::LocalAppData => FOLDERID_LocalAppData,
        KnownFolder::Programs => FOLDERID_Programs,
        KnownFolder::Desktop => FOLDERID_Desktop,
        KnownFolder::System => FOLDERID_System,
    };
    // SAFETY: `id` is a valid KNOWNFOLDERID and no token is passed (current user). On success the
    // result is a NUL-terminated CoTaskMemAlloc string: it is copied into an owned path, then
    // freed exactly once; it is not used after the free.
    unsafe {
        let raw: PWSTR = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).map_err(system)?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(path)
    }
}

// ---------------------------------------------------------------------------------------------
// Authenticode

pub(crate) fn verify_trust(file: &File, path: &Path) -> Result<SignerInfo, AuthenticodeError> {
    let path = wide(path.as_os_str());
    let handle = HANDLE(file.as_raw_handle());
    match verify_embedded(handle, &path) {
        Err(AuthenticodeError::Unsigned) => verify_catalog(handle, &path),
        other => other,
    }
}

fn trust_data(choice: WINTRUST_DATA_UNION_CHOICE) -> WINTRUST_DATA {
    WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: choice,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN,
        ..Default::default()
    }
}

fn verify_embedded(handle: HANDLE, path: &[u16]) -> Result<SignerInfo, AuthenticodeError> {
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: handle,
        pgKnownSubject: ptr::null_mut(),
    };
    let mut data = trust_data(WTD_CHOICE_FILE);
    data.Anonymous.pFile = &mut file_info;
    run_trust(&mut data, SignatureSource::Embedded)
}

/// `CryptCATAdmin*` context, released on drop.
struct CatAdmin(isize);

impl Drop for CatAdmin {
    fn drop(&mut self) {
        // SAFETY: the context came from a successful CryptCATAdminAcquireContext2 and is released
        // once, after every catalog context taken from it (`CatInfo` is dropped first).
        unsafe {
            let _ = CryptCATAdminReleaseContext(self.0, 0);
        }
    }
}

/// A catalog context found for a hash, released on drop.
struct CatInfo<'a> {
    admin: &'a CatAdmin,
    info: isize,
}

impl Drop for CatInfo<'_> {
    fn drop(&mut self) {
        // SAFETY: `info` came from CryptCATAdminEnumCatalogFromHash on `admin`, which outlives it
        // (borrowed), and is released once.
        unsafe {
            let _ = CryptCATAdminReleaseCatalogContext(self.admin.0, self.info, 0);
        }
    }
}

fn hex_upper(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02X}");
        s
    })
}

/// Looks the file's hash up in the system catalogs (SHA-256 first, then SHA-1 for older
/// catalogs) and verifies the catalog that lists it.
fn verify_catalog(handle: HANDLE, path: &[u16]) -> Result<SignerInfo, AuthenticodeError> {
    for algorithm in [w!("SHA256"), w!("SHA1")] {
        let mut raw_admin: isize = 0;
        // SAFETY: out-pointer to a local; the algorithm is a static NUL-terminated string; no
        // subsystem GUID (the default system catalogs) and no strong-signature policy.
        if unsafe { CryptCATAdminAcquireContext2(&mut raw_admin, None, algorithm, None, None) }
            .is_err()
        {
            continue;
        }
        let admin = CatAdmin(raw_admin);

        let mut hash = [0u8; 64];
        let mut len = hash.len() as u32;
        // SAFETY: `handle` is an open, readable file handle (borrowed from a live `File`);
        // `hash` has room for `len` bytes and `len` is updated to the bytes written.
        let hashed = unsafe {
            CryptCATAdminCalcHashFromFileHandle2(
                admin.0,
                handle,
                &mut len,
                Some(hash.as_mut_ptr()),
                None,
            )
        };
        if hashed.is_err() {
            continue;
        }
        let mut digest = hash[..(len as usize).min(hash.len())].to_vec();

        // SAFETY: valid admin context; `digest` is initialised; no previous catalog to continue.
        let raw_info = unsafe { CryptCATAdminEnumCatalogFromHash(admin.0, &digest, None, None) };
        if raw_info == 0 {
            continue;
        }
        let info = CatInfo {
            admin: &admin,
            info: raw_info,
        };
        let mut catalog = CATALOG_INFO {
            cbStruct: size_of::<CATALOG_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY: valid catalog context; `catalog` is a correctly sized out-structure.
        unsafe { CryptCATCatalogInfoFromContext(info.info, &mut catalog, 0) }
            .map_err(auth_system)?;

        let tag: Vec<u16> = hex_upper(&digest)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut catalog_info = WINTRUST_CATALOG_INFO {
            cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
            dwCatalogVersion: 0,
            pcwszCatalogFilePath: PCWSTR(catalog.wszCatalogFile.as_ptr()),
            pcwszMemberTag: PCWSTR(tag.as_ptr()),
            pcwszMemberFilePath: PCWSTR(path.as_ptr()),
            hMemberFile: handle,
            pbCalculatedFileHash: digest.as_mut_ptr(),
            cbCalculatedFileHash: digest.len() as u32,
            pcCatalogContext: ptr::null_mut(),
            hCatAdmin: admin.0,
        };
        let mut data = trust_data(WTD_CHOICE_CATALOG);
        data.Anonymous.pCatalog = &mut catalog_info;
        let result = run_trust(&mut data, SignatureSource::Catalog);
        drop(info);
        return result;
    }
    Err(AuthenticodeError::Unsigned)
}

/// Runs WinVerifyTrust (VERIFY), reads the signer on success, and always closes the state.
fn run_trust(
    data: &mut WINTRUST_DATA,
    source: SignatureSource,
) -> Result<SignerInfo, AuthenticodeError> {
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // INVALID_HANDLE_VALUE as the window: no interactive user, never any UI.
    let no_ui = HWND(INVALID_HANDLE_VALUE.0);
    // SAFETY: `data` is fully initialised (cbStruct, no UI, union choice matching the union
    // member) and its member points at a FILE/CATALOG info whose strings, buffers and file
    // handle the caller keeps alive across this call and the CLOSE call below.
    let status = unsafe { WinVerifyTrust(no_ui, &mut action, (data as *mut WINTRUST_DATA).cast()) };
    let result = match classify(status) {
        Verdict::Trusted => signer_from_state(data.hWVTStateData, source),
        Verdict::Unsigned => Err(AuthenticodeError::Unsigned),
        Verdict::Untrusted(failure) => Err(AuthenticodeError::Untrusted(failure)),
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: the same `data`; CLOSE frees the state VERIFY allocated (a no-op without one).
    // `result` holds only owned strings, nothing that points into the freed state.
    unsafe {
        WinVerifyTrust(no_ui, &mut action, (data as *mut WINTRUST_DATA).cast());
    }
    result
}

fn signer_from_state(
    state: HANDLE,
    source: SignatureSource,
) -> Result<SignerInfo, AuthenticodeError> {
    let missing = || AuthenticodeError::System("the verified signature has no signer".into());
    // SAFETY: `state` is the live hWVTStateData of a successful VERIFY call; the caller closes it
    // only after this function returns. The helpers return pointers into that state or null;
    // every pointer is checked for null before it is dereferenced, and the certificate context
    // is only borrowed for the name lookups below.
    let cert: &CERT_CONTEXT = unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return Err(missing());
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return Err(missing());
        }
        let leaf = (*signer).pasCertChain;
        let cert = (*leaf).pCert;
        if cert.is_null() || (*cert).pCertInfo.is_null() {
            return Err(missing());
        }
        &*cert
    };
    Ok(SignerInfo {
        subject: subject_name(cert),
        common_name: display_name(cert, 0),
        issuer: display_name(cert, CERT_NAME_ISSUER_FLAG),
        source,
    })
}

/// The simple display name (CN) of the subject, or of the issuer with `CERT_NAME_ISSUER_FLAG`.
fn display_name(cert: &CERT_CONTEXT, flags: u32) -> String {
    // SAFETY: `cert` is a valid certificate context; without a buffer the call returns the
    // length in UTF-16 units including the NUL.
    let len = unsafe { CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, None) };
    if len <= 1 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: as above, with a buffer of exactly the requested length.
    let written = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            flags,
            None,
            Some(&mut buf),
        )
    };
    from_wide(&buf[..(written as usize).min(buf.len())])
}

/// The full subject, most specific RDN first (`CN=…, O=…, C=…`).
fn subject_name(cert: &CERT_CONTEXT) -> String {
    let kind = CERT_STRING_TYPE(CERT_X500_NAME_STR.0 | CERT_NAME_STR_REVERSE_FLAG);
    // SAFETY: `pCertInfo` of a valid context was checked non-null by the caller and holds the
    // encoded subject name blob.
    let blob = unsafe { &(*cert.pCertInfo).Subject };
    // SAFETY: valid encoded name; without a buffer the call returns the length incl. the NUL.
    let len = unsafe { CertNameToStrW(X509_ASN_ENCODING, blob, kind, None) };
    if len <= 1 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: as above, with a buffer of exactly the requested length.
    let written = unsafe { CertNameToStrW(X509_ASN_ENCODING, blob, kind, Some(&mut buf)) };
    from_wide(&buf[..(written as usize).min(buf.len())])
}

// ---------------------------------------------------------------------------------------------
// MSI database

const PID_WORDCOUNT: u32 = 15;
const VT_I4: u32 = 3;
/// Word Count bit 3: "elevated privileges are not required to install this package".
const WORDCOUNT_NO_ELEVATION: i32 = 8;
const ERROR_SUCCESS: u32 = 0;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_NO_MORE_ITEMS: u32 = 259;

fn owned_msi(handle: MSIHANDLE) -> Owned<MSIHANDLE> {
    // SAFETY: called only with a handle an MSI API just returned to us; `Owned` closes it once.
    unsafe { Owned::new(handle) }
}

pub(crate) fn msi_info(path: &Path) -> Result<MsiInfo, InstallError> {
    let path = wide(path.as_os_str());
    let mut raw = MSIHANDLE::default();
    // SAFETY: NUL-terminated path; read-only persist mode; out-pointer to a local.
    let rc = unsafe { MsiOpenDatabaseW(PCWSTR(path.as_ptr()), MSIDBOPEN_READONLY, &mut raw) };
    if rc != ERROR_SUCCESS {
        return Err(InstallError::invalid(format!(
            "not a readable MSI package (error {rc})"
        )));
    }
    let db = owned_msi(raw);
    let per_user_capable = word_count(*db).is_some_and(|wc| wc & WORDCOUNT_NO_ELEVATION != 0);
    let product_code = product_code(*db)?;
    Ok(MsiInfo {
        product_code,
        per_user_capable,
    })
}

fn word_count(db: MSIHANDLE) -> Option<i32> {
    let mut raw = MSIHANDLE::default();
    // SAFETY: valid database handle; no path; out-pointer to a local.
    let rc = unsafe { MsiGetSummaryInformationW(db, PCWSTR::null(), 0, &mut raw) };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let summary = owned_msi(raw);
    let (mut kind, mut value) = (0u32, 0i32);
    // SAFETY: valid summary handle; integer out-pointers to locals; no FILETIME and no string
    // buffer requested.
    let rc = unsafe {
        MsiSummaryInfoGetPropertyW(
            *summary,
            PID_WORDCOUNT,
            &mut kind,
            &mut value,
            None,
            None,
            None,
        )
    };
    (rc == ERROR_SUCCESS && kind == VT_I4).then_some(value)
}

fn product_code(db: MSIHANDLE) -> Result<String, InstallError> {
    let fail =
        |step: &str, rc: u32| InstallError::invalid(format!("MSI {step} failed (error {rc})"));
    let query = w!("SELECT `Value` FROM `Property` WHERE `Property` = 'ProductCode'");
    let mut raw_view = MSIHANDLE::default();
    // SAFETY: valid database handle; static NUL-terminated query; out-pointer to a local.
    let rc = unsafe { MsiDatabaseOpenViewW(db, query, &mut raw_view) };
    if rc != ERROR_SUCCESS {
        return Err(fail("query", rc));
    }
    let view = owned_msi(raw_view);
    // SAFETY: valid view handle; the query has no parameters (null record).
    let rc = unsafe { MsiViewExecute(*view, MSIHANDLE::default()) };
    if rc != ERROR_SUCCESS {
        return Err(fail("query", rc));
    }
    let mut raw_record = MSIHANDLE::default();
    // SAFETY: executed view; out-pointer to a local.
    let rc = unsafe { MsiViewFetch(*view, &mut raw_record) };
    if rc == ERROR_NO_MORE_ITEMS {
        return Err(InstallError::invalid("the MSI package has no ProductCode"));
    }
    if rc != ERROR_SUCCESS {
        return Err(fail("fetch", rc));
    }
    let record = owned_msi(raw_record);
    let mut len = 0u32;
    // SAFETY: valid record; field 1 exists (one selected column); without a buffer the call
    // stores the length (without the NUL) in `len`.
    let rc = unsafe { MsiRecordGetStringW(*record, 1, None, Some(&mut len)) };
    if rc != ERROR_SUCCESS && rc != ERROR_MORE_DATA {
        return Err(fail("read", rc));
    }
    let mut buf = vec![0u16; len as usize + 1];
    let mut capacity = buf.len() as u32;
    // SAFETY: `buf` holds `capacity` units; the call writes at most that many (incl. the NUL).
    let rc = unsafe {
        MsiRecordGetStringW(
            *record,
            1,
            Some(PWSTR(buf.as_mut_ptr())),
            Some(&mut capacity),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(fail("read", rc));
    }
    Ok(from_wide(&buf))
}

// ---------------------------------------------------------------------------------------------
// Elevation

/// `SW_HIDE`.
const SHOW_HIDDEN: i32 = 0;

/// Runs `program` elevated through `ShellExecuteExW` with the `runas` verb (the UAC prompt) and
/// waits for it, polling `cancel` so a user cancellation terminates the process promptly.
/// `params` is an already quoted argument string (see `args::join_windows_args`).
pub(crate) fn run_elevated(
    program: &Path,
    params: &[u16],
    dir: Option<&Path>,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<i32, InstallError> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(InstallError::Cancelled);
    }
    let file = wide(program.as_os_str());
    let parameters: Vec<u16> = params.iter().copied().chain(std::iter::once(0)).collect();
    let directory = dir.map(|d| wide(d.as_os_str()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SHOW_HIDDEN,
        ..Default::default()
    };
    // SAFETY: `info` is initialised with its size, and every string it points to is a
    // NUL-terminated buffer that outlives the call.
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        return Err(if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
            InstallError::ElevationDeclined
        } else {
            system(e)
        });
    }
    if info.hProcess.is_invalid() {
        return Err(InstallError::System(
            "the elevated installer did not start".into(),
        ));
    }
    // SAFETY: with SEE_MASK_NOCLOSEPROCESS the process handle is ours; `Owned` closes it once.
    let process = unsafe { Owned::new(info.hProcess) };
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            // SAFETY: valid process handle. Terminating may be denied for an elevated process;
            // cancellation is still reported promptly so the queue is never wedged.
            let _ = unsafe { TerminateProcess(*process, 1) };
            return Err(InstallError::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            // SAFETY: valid process handle. Terminating may be denied for an elevated process;
            // the timeout is reported either way.
            let _ = unsafe { TerminateProcess(*process, 1) };
            return Err(InstallError::TimedOut);
        }
        let slice_ms = u32::try_from(remaining.as_millis().min(250)).unwrap_or(250);
        // SAFETY: valid process handle.
        let wait = unsafe { WaitForSingleObject(*process, slice_ms) };
        if wait == WAIT_OBJECT_0 {
            break;
        }
        if wait != WAIT_TIMEOUT {
            return Err(InstallError::System(format!(
                "waiting for the elevated installer failed ({:#x})",
                wait.0
            )));
        }
    }
    let mut code = 0u32;
    // SAFETY: valid process handle; out-pointer to a local.
    unsafe { GetExitCodeProcess(*process, &mut code) }.map_err(system)?;
    // Exit codes are DWORDs; NTSTATUS-style codes read as negative, like `ExitStatus::code`.
    Ok(code as i32)
}

// ---------------------------------------------------------------------------------------------
// Shortcuts

/// COM on the current thread for the lifetime of the guard (not `Send`: it must be released on
/// the thread that initialised it).
struct ComApartment {
    initialised: bool,
    _not_send: PhantomData<*const ()>,
}

impl ComApartment {
    fn enter() -> Result<Self, InstallError> {
        // SAFETY: per-thread COM initialisation; balanced in `Drop` on this thread when it
        // succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == RPC_E_CHANGED_MODE {
            // The thread is already in the multithreaded apartment: COM is usable as is.
            return Ok(Self {
                initialised: false,
                _not_send: PhantomData,
            });
        }
        hr.ok().map_err(system)?;
        Ok(Self {
            initialised: true,
            _not_send: PhantomData,
        })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.initialised {
            // SAFETY: balances the successful CoInitializeEx above, on the same thread; every
            // interface created under the guard was released before it (declared after it).
            unsafe { CoUninitialize() };
        }
    }
}

/// Writes a `.lnk` at `link` that starts `target` in `dir` (IShellLinkW + IPersistFile).
pub(crate) fn create_shortcut(link: &Path, target: &Path, dir: &Path) -> Result<(), InstallError> {
    let _com = ComApartment::enter()?;
    let target = wide(target.as_os_str());
    let dir = wide(dir.as_os_str());
    let link = wide(link.as_os_str());
    // SAFETY: COM is initialised on this thread (`_com`); CLSID_ShellLink is the in-process
    // shell link object, which implements IShellLinkW.
    let shell_link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.map_err(system)?;
    // SAFETY: valid interface; NUL-terminated strings alive for the calls.
    unsafe {
        shell_link
            .SetPath(PCWSTR(target.as_ptr()))
            .map_err(system)?;
        shell_link
            .SetWorkingDirectory(PCWSTR(dir.as_ptr()))
            .map_err(system)?;
    }
    let file: IPersistFile = shell_link.cast().map_err(system)?;
    // SAFETY: valid interface; NUL-terminated path; `true` makes it the object's current file.
    unsafe { file.Save(PCWSTR(link.as_ptr()), true) }.map_err(system)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// MSIX (WinRT; no unsafe needed)

fn deployment_result(result: &DeploymentResult) -> Result<(), InstallError> {
    let code = result.ExtendedErrorCode().map_err(system)?;
    if code.is_err() {
        return Err(InstallError::System(format!(
            "MSIX deployment failed ({:#010x})",
            code.0
        )));
    }
    Ok(())
}

/// `PackageManager.AddPackageAsync(uri, none, ForceTargetApplicationShutdown)` (blocking).
pub(crate) fn msix_add(uri: &str) -> Result<(), InstallError> {
    let uri = Uri::CreateUri(&HSTRING::from(uri)).map_err(system)?;
    let manager = PackageManager::new().map_err(system)?;
    let operation = manager
        .AddPackageAsync(
            &uri,
            None::<&IIterable<Uri>>,
            DeploymentOptions::ForceTargetApplicationShutdown,
        )
        .map_err(system)?;
    let result = operation.join().map_err(system)?;
    deployment_result(&result)
}

/// Removes every package of the current user with this identity name and publisher (blocking).
pub(crate) fn msix_remove(name: &str, publisher: &str) -> Result<(), InstallError> {
    let manager = PackageManager::new().map_err(system)?;
    let packages = manager
        .FindPackagesByUserSecurityIdNamePublisher(
            &HSTRING::new(),
            &HSTRING::from(name),
            &HSTRING::from(publisher),
        )
        .map_err(system)?;
    let mut full_names = Vec::new();
    for package in &packages {
        full_names.push(package.Id().and_then(|id| id.FullName()).map_err(system)?);
    }
    for full_name in full_names {
        let result = manager
            .RemovePackageAsync(&full_name)
            .and_then(|op| op.join())
            .map_err(system)?;
        deployment_result(&result)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Disk space & process-tree Job Objects (0.2 reliability)

/// Free bytes available to the current user on the volume holding `path` (or its closest existing
/// ancestor).
pub(crate) fn available_space(path: &Path) -> Result<u64, InstallError> {
    let mut probe = path;
    while !probe.exists() {
        let Some(parent) = probe.parent() else {
            break;
        };
        probe = parent;
    }
    let dir = wide(probe.as_os_str());
    let mut free_to_caller = 0u64;
    // SAFETY: `dir` is a NUL-terminated UTF-16 path that outlives the call; `free_to_caller` is a
    // valid out-pointer to a local u64.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(dir.as_ptr()), Some(&mut free_to_caller), None, None) }
        .map_err(system)?;
    Ok(free_to_caller)
}

/// A Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Assigning an
/// installer process ensures every child process it spawns is terminated if the installer times
/// out or is cancelled.
pub(crate) struct ProcessJob(Owned<HANDLE>);

// SAFETY: a Windows kernel job handle is thread-safe to transfer across threads and close on any
// thread.
unsafe impl Send for ProcessJob {}
// SAFETY: methods on `ProcessJob` call thread-safe kernel APIs on the owned job handle.
unsafe impl Sync for ProcessJob {}

impl ProcessJob {
    pub(crate) fn create() -> Option<Self> {
        // SAFETY: creating an anonymous job object with default security attributes.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.ok()?;
        // SAFETY: `handle` was just returned by CreateJobObjectW; `Owned` closes it once.
        let job = unsafe { Owned::new(handle) };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `*job` is a valid job handle and `info` has the exact struct size matching
        // `JobObjectExtendedLimitInformation`.
        if unsafe {
            SetInformationJobObject(
                *job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .is_err()
        {
            return None;
        }
        Some(Self(job))
    }

    /// Assigns `pid` to the job (best effort: a process already in an incompatible job or gone is
    /// skipped without failing the install).
    pub(crate) fn assign(&self, pid: u32) {
        // SAFETY: opening a process by PID with only quota + terminate rights.
        let Ok(raw) = (unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) })
        else {
            return;
        };
        // SAFETY: `raw` was returned by `OpenProcess` and is owned solely by `proc_handle`.
        let proc_handle = unsafe { Owned::new(raw) };
        // SAFETY: both handles are valid and owned for the duration of the call.
        let _ = unsafe { AssignProcessToJobObject(*self.0, *proc_handle) };
    }

    /// Disarm kill-on-close only after the direct installer has exited normally. Its
    /// children may still be finishing a handoff (e.g. deleting the original uninstaller).
    pub(crate) fn allow_children_to_finish(&self) -> Result<(), InstallError> {
        // This private job was created with only KILL_ON_JOB_CLOSE, so zero limits clear it.
        let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: the live job handle and the exact extended-limit structure are valid.
        unsafe {
            SetInformationJobObject(
                *self.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(system)
    }

    /// Terminates every process in the job tree.
    pub(crate) fn terminate(&self) {
        // SAFETY: `*self.0` is a live job handle owned by `self`.
        let _ = unsafe { TerminateJobObject(*self.0, 1) };
    }
}

// Hold the child's process handle from before cancellation so PID reuse cannot mask a leak.
#[cfg(test)]
pub(crate) fn test_process_exit_probe(pid: u32) -> Result<impl FnOnce() -> bool, InstallError> {
    use windows::Win32::System::Threading::PROCESS_SYNCHRONIZE;
    // SAFETY: this opens only a synchronization handle to the fixture's known process id.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.map_err(system)?;
    // SAFETY: OpenProcess returned an owned handle; close it exactly once.
    let process = unsafe { Owned::new(handle) };
    // SAFETY: the owned process handle remains valid throughout the wait.
    Ok(move || unsafe { WaitForSingleObject(*process, 5000) } == WAIT_OBJECT_0)
}

// ---------------------------------------------------------------------------------------------
// Metered network, Windows Toast Notifications, Native Folder Picker (0.3)

/// Returns `true` when Windows reports the active internet connection as metered (Fixed/Variable
/// cost, approaching/over data limit, or roaming). Falls back to `false` when undetermined.
pub(crate) fn is_metered_network() -> bool {
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return false;
    };
    let Ok(cost) = profile.GetConnectionCost() else {
        return false;
    };
    let metered_type = cost
        .NetworkCostType()
        .is_ok_and(|t| matches!(t, NetworkCostType::Fixed | NetworkCostType::Variable));
    let constrained = cost.ApproachingDataLimit().unwrap_or(false)
        || cost.OverDataLimit().unwrap_or(false)
        || cost.Roaming().unwrap_or(false);
    metered_type || constrained
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Shows a native Windows toast notification under `app_id` (AUMID). Uses safe WinRT APIs and
/// disables toast audio when `sound` is `false`.
pub(crate) fn send_notification(
    app_id: &str,
    title: &str,
    body: &str,
    sound: bool,
) -> Result<(), InstallError> {
    let audio = if sound {
        ""
    } else {
        r#"<audio silent="true"/>"#
    };
    let xml = format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{audio}</toast>"#,
        escape_xml(title),
        escape_xml(body)
    );
    let doc = XmlDocument::new().map_err(system)?;
    doc.LoadXml(&HSTRING::from(xml)).map_err(system)?;
    let toast = ToastNotification::CreateToastNotification(&doc).map_err(system)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
        .map_err(system)?;
    notifier.Show(&toast).map_err(system)?;
    Ok(())
}

/// Byte size of `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\PendingFileRenameOperations`
/// (`0` when absent). Comparing before and after an installer catches silent installers (e.g. Inno
/// Setup `/NORESTART`) that exited 0 after scheduling locked-file replacements for the next reboot.
pub(crate) fn pending_file_rename_bytes() -> u32 {
    let mut size = 0u32;
    // SAFETY: static NUL-terminated registry paths and a valid local `u32` out-pointer; `pvdata`
    // is `None`, so Windows only queries the value's byte length without writing a buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager"),
            w!("PendingFileRenameOperations"),
            RRF_RT_REG_MULTI_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.is_ok() { size } else { 0 }
}

/// Opens the native Windows folder picker (`IFileOpenDialog` with `FOS_PICKFOLDERS`). Returns
/// `Ok(None)` when the user cancels the dialog.
pub(crate) fn pick_folder(initial: Option<&Path>) -> Result<Option<PathBuf>, InstallError> {
    let _com = ComApartment::enter()?;
    // SAFETY: COM is initialised on this thread (`_com`); FileOpenDialog implements IFileOpenDialog.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.map_err(system)?;
    // SAFETY: valid dialog interface.
    let options = unsafe { dialog.GetOptions() }.map_err(system)?;
    // SAFETY: setting standard pick-folder options on valid dialog interface.
    unsafe {
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(system)?;
    }
    if let Some(dir) = initial.filter(|p| p.is_dir()) {
        let dir_w = wide(dir.as_os_str());
        // SAFETY: `dir_w` is NUL-terminated UTF-16 alive for the call.
        if let Ok(item) =
            unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(dir_w.as_ptr()), None) }
        {
            // SAFETY: valid dialog and shell item.
            let _ = unsafe { dialog.SetFolder(&item) };
        }
    }
    // SAFETY: modal dialog on this STA thread; HWND(0) shows it unowned.
    if let Err(err) = unsafe { dialog.Show(Some(HWND::default())) } {
        if err.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(None);
        }
        return Err(system(err));
    }
    // SAFETY: `Show` succeeded, so `GetResult` returns the chosen IShellItem.
    let item = unsafe { dialog.GetResult() }.map_err(system)?;
    // SAFETY: `GetDisplayName` returns a CoTaskMem-allocated UTF-16 string freed once below.
    unsafe {
        let raw: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(system)?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_folders_resolve() {
        let system = known_folder(KnownFolder::System).unwrap();
        assert!(system.join("msiexec.exe").is_file(), "{system:?}");
        assert!(known_folder(KnownFolder::LocalAppData).unwrap().is_dir());
        assert!(known_folder(KnownFolder::Programs).is_ok());
    }

    /// Reads a package from the Windows Installer cache (read-only), while holding it locked the
    /// way the installer does. Skipped when the cache has no MSI.
    #[test]
    fn reads_a_cached_msi() {
        let cache = Path::new(r"C:\Windows\Installer");
        let Some(msi) = std::fs::read_dir(cache).ok().and_then(|dir| {
            dir.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("msi")))
                .filter_map(|p| std::fs::metadata(&p).ok().map(|m| (m.len(), p)))
                .min()
                .map(|(_, p)| p)
        }) else {
            eprintln!("no cached MSI: skipped");
            return;
        };
        let _held = crate::verify::open_locked(&msi).unwrap();
        let info = msi_info(&msi).unwrap();
        assert!(
            crate::args::is_product_code(&info.product_code),
            "{:?}",
            info.product_code
        );
        let not_msi = tempfile::tempdir().unwrap();
        let fake = not_msi.path().join("fake.msi");
        std::fs::write(&fake, b"nope").unwrap();
        assert!(matches!(
            msi_info(&fake),
            Err(InstallError::InvalidPackage(_))
        ));
    }

    #[test]
    fn hex_is_upper_case() {
        assert_eq!(hex_upper(&[0x0a, 0xff, 0x10]), "0AFF10");
    }
}
