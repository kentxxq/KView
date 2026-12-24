//! Windows 外部预览命名管道与 QuickLook 兼容监听。

use std::{
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
};
#[cfg(target_os = "windows")]
use std::path::Path;

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::command_error::CommandResult;
#[cfg(target_os = "windows")]
use crate::file_access::display_path;

#[cfg(target_os = "windows")]
const MAX_MESSAGE_BYTES: usize = 128 * 1024;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalPreviewRequest {
    pub(crate) source: &'static str,
    pub(crate) action: &'static str,
    pub(crate) path: String,
    pub(crate) window_visible: bool,
    pub(crate) window_revealed: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalPipeStatus {
    pub(crate) pipe_name: String,
    pub(crate) state: String,
    pub(crate) message: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalPreviewStatus {
    pub(crate) arke: ExternalPipeStatus,
    pub(crate) quicklook: ExternalPipeStatus,
}

#[derive(Default)]
struct RuntimeState {
    sid: Option<String>,
    arke_name: Option<String>,
    quicklook_name: Option<String>,
    arke: Option<PipeSlot>,
    quicklook: Option<PipeSlot>,
    quicklook_enabled: bool,
    init_error: Option<String>,
}

#[derive(Default)]
pub(crate) struct ExternalPreviewState {
    runtime: Mutex<RuntimeState>,
}

struct PipeSlot {
    status: Arc<Mutex<ExternalPipeStatus>>,
    server: Option<PipeServer>,
}

impl PipeSlot {
    fn status(&self) -> Result<ExternalPipeStatus, String> {
        self.status
            .lock()
            .map(|status| status.clone())
            .map_err(|_| "命名管道状态不可用".to_string())
    }
}

struct PipeServer {
    stop: Arc<AtomicBool>,
    handle: Arc<AtomicIsize>,
    thread_id: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::{
                    IO::CancelSynchronousIo,
                    Threading::{OpenThread, THREAD_TERMINATE},
                },
            };

            let thread_id = self.thread_id.swap(0, Ordering::SeqCst);
            if thread_id != 0 {
                unsafe {
                    let thread = OpenThread(THREAD_TERMINATE, 0, thread_id);
                    if !thread.is_null() {
                        CancelSynchronousIo(thread);
                        CloseHandle(thread);
                    }
                }
            }
            let raw = self.handle.swap(0, Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    CloseHandle(raw as windows_sys::Win32::Foundation::HANDLE);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (&self.handle, &self.thread_id);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    fn shutdown(mut self) {
        self.stop_and_join();
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn stop_slot(slot: Option<PipeSlot>) {
    if let Some(mut slot) = slot {
        if let Some(server) = slot.server.take() {
            server.shutdown();
        }
    }
}

pub(crate) fn initialize(app: &AppHandle, quick_look_compat: bool) -> Result<(), String> {
    let state = app.state::<ExternalPreviewState>();
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "外部预览状态不可用".to_string())?;
    stop_slot(runtime.arke.take());
    stop_slot(runtime.quicklook.take());
    runtime.sid = None;
    runtime.arke_name = None;
    runtime.quicklook_name = None;
    runtime.init_error = None;
    runtime.quicklook_enabled = quick_look_compat;

    #[cfg(target_os = "windows")]
    {
        match current_user_sid() {
            Ok(sid) => {
                let arke_name = format!(r"\\.\pipe\KView.{sid}");
                let quicklook_name = format!(r"\\.\pipe\QuickLook.App.Pipe.{sid}");
                runtime.arke_name = Some(arke_name.clone());
                runtime.quicklook_name = Some(quicklook_name.clone());
                runtime.arke = Some(start_pipe(app, "arke", &arke_name, &sid));
                if quick_look_compat {
                    runtime.quicklook = Some(start_pipe(app, "quicklook", &quicklook_name, &sid));
                }
                runtime.sid = Some(sid);
            }
            Err(error) => {
                runtime.init_error = Some(error.clone());
                return Err(error);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app;

    Ok(())
}

pub(crate) fn configure(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let state = app.state::<ExternalPreviewState>();
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "外部预览状态不可用".to_string())?;
    runtime.quicklook_enabled = enabled;

    #[cfg(target_os = "windows")]
    {
        stop_slot(runtime.quicklook.take());
        if !enabled {
            return Ok(());
        }
        if runtime.init_error.is_some() {
            return Ok(());
        }
        let Some(sid) = runtime.sid.clone() else {
            return Ok(());
        };
        let pipe_name = runtime
            .quicklook_name
            .clone()
            .unwrap_or_else(|| format!(r"\\.\pipe\QuickLook.App.Pipe.{sid}"));
        runtime.quicklook = Some(start_pipe(app, "quicklook", &pipe_name, &sid));
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app;

    Ok(())
}

pub(crate) fn shutdown(app: &AppHandle) {
    if let Ok(mut runtime) = app.state::<ExternalPreviewState>().runtime.lock() {
        stop_slot(runtime.arke.take());
        stop_slot(runtime.quicklook.take());
    }
}

pub(crate) fn snapshot(state: &ExternalPreviewState) -> Result<ExternalPreviewStatus, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "外部预览状态不可用".to_string())?;

    #[cfg(target_os = "windows")]
    {
        let arke = match &runtime.arke {
            Some(slot) => slot.status()?,
            None => ExternalPipeStatus {
                pipe_name: runtime.arke_name.clone().unwrap_or_default(),
                state: "failed".into(),
                message: Some(
                    runtime
                        .init_error
                        .clone()
                        .unwrap_or_else(|| "外部预览管道未初始化".into()),
                ),
            },
        };
        let quicklook = if !runtime.quicklook_enabled {
            ExternalPipeStatus {
                pipe_name: runtime.quicklook_name.clone().unwrap_or_default(),
                state: "disabled".into(),
                message: None,
            }
        } else {
            match &runtime.quicklook {
                Some(slot) => slot.status()?,
                None => ExternalPipeStatus {
                    pipe_name: runtime.quicklook_name.clone().unwrap_or_default(),
                    state: "failed".into(),
                    message: Some(
                        runtime
                            .init_error
                            .clone()
                            .unwrap_or_else(|| "QuickLook 兼容管道未启动".into()),
                    ),
                },
            }
        };
        Ok(ExternalPreviewStatus { arke, quicklook })
    }
    #[cfg(not(target_os = "windows"))]
    {
        drop(runtime);
        Ok(ExternalPreviewStatus {
            arke: ExternalPipeStatus {
                pipe_name: String::new(),
                state: "failed".into(),
                message: Some("外部预览命名管道仅支持 Windows".into()),
            },
            quicklook: ExternalPipeStatus {
                pipe_name: String::new(),
                state: "disabled".into(),
                message: None,
            },
        })
    }
}

#[tauri::command]
pub(crate) fn get_external_preview_status(
    state: tauri::State<'_, ExternalPreviewState>,
) -> CommandResult<ExternalPreviewStatus> {
    Ok(snapshot(&*state)?)
}

#[cfg(target_os = "windows")]
fn show_hwnd_without_focus(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
    };

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
        ) == 0
        {
            return Err(format!(
                "无法在不抢占焦点的情况下显示预览窗口：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn hide_visible_hwnd(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_HIDE};

    // 原生无焦点显示不会更新 Tao 的可见标志，hide() 可能跳过实际隐藏。
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
            if IsWindowVisible(hwnd) != 0 {
                return Err("预览窗口仍然可见".into());
            }
        }
    }
    Ok(())
}

pub(crate) fn hide_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|error| error.to_string())?;
    #[cfg(target_os = "windows")]
    hide_visible_hwnd(window.hwnd().map_err(|error| error.to_string())?.0)?;
    Ok(())
}

pub(crate) fn show_window_without_focus(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;

        let hwnd = window.hwnd().map_err(|error| error.to_string())?;
        show_hwnd_without_focus(hwnd.0 as HWND)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn canonical_preview_path(raw: &str, base: Option<&Path>) -> Result<String, String> {
    if raw.is_empty() || raw.contains(['\0', '\r', '\n']) {
        return Err("外部预览文件路径无效".into());
    }
    let path = Path::new(raw);
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base {
        base.join(path)
    } else {
        return Err("外部预览文件路径必须是绝对路径".into());
    };
    let canonical = candidate
        .canonicalize()
        .map_err(|error| format!("无法访问外部预览文件：{error}"))?;
    let metadata = canonical
        .metadata()
        .map_err(|error| format!("无法读取外部预览文件信息：{error}"))?;
    if !metadata.is_file() {
        return Err("外部预览仅支持文件".into());
    }
    Ok(display_path(&canonical))
}

#[cfg(target_os = "windows")]
fn preview_action(command: &str) -> Result<&'static str, String> {
    match command {
        "Toggle" => Ok("toggle"),
        "Switch" => Ok("switch"),
        _ => Err("不支持的外部预览消息".into()),
    }
}

#[cfg(target_os = "windows")]
fn parse_and_validate(source: &'static str, raw: &[u8]) -> Result<ExternalPreviewRequest, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "外部预览消息不是有效的 UTF-8".to_string())?;
    let line = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if line.is_empty() || line.contains(['\r', '\n']) {
        return Err("外部预览消息格式无效".into());
    }
    let (action, path) = match source {
        "arke" => {
            let (command, path) = line
                .split_once('|')
                .ok_or_else(|| "外部预览消息缺少分隔符".to_string())?;
            (preview_action(command)?, path)
        }
        "quicklook" => {
            let rest = line
                .strip_prefix("QuickLook.App.PipeMessages.")
                .ok_or_else(|| "QuickLook 消息格式无效".to_string())?;
            let (command, remainder) = rest
                .split_once('|')
                .ok_or_else(|| "QuickLook 消息缺少分隔符".to_string())?;
            let path = remainder
                .strip_suffix('|')
                .ok_or_else(|| "QuickLook 消息缺少结束分隔符".to_string())?;
            (preview_action(command)?, path)
        }
        _ => return Err("未知的外部预览来源".into()),
    };
    let path = canonical_preview_path(path, None)?;
    Ok(ExternalPreviewRequest {
        source,
        action,
        path,
        window_visible: false,
        window_revealed: false,
    })
}

#[cfg(target_os = "windows")]
mod windows_pipes {
    use std::{
        ffi::c_void,
        io,
        mem::size_of,
        ptr,
        sync::{
            atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
            Arc, Mutex,
        },
    };

    use tauri::AppHandle;
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE,
            ERROR_FILE_EXISTS, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
            HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
        },
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SID,
            TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{
            ReadFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
                PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    use super::{
        parse_and_validate, ExternalPipeStatus, ExternalPreviewRequest, PipeServer, PipeSlot,
        MAX_MESSAGE_BYTES,
    };
    use crate::diagnostics;

    type RequestHandler = Arc<dyn Fn(ExternalPreviewRequest) + Send + Sync + 'static>;
    type ErrorHandler = Arc<dyn Fn(&'static str) + Send + Sync + 'static>;

    const PIPE_BUFFER_BYTES: u32 = 4096;

    #[derive(Debug)]
    enum PipeOpenError {
        Occupied,
        Failed(String),
    }

    pub(super) fn current_user_sid() -> Result<String, String> {
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(format!(
                    "无法读取当前用户令牌：{}",
                    win32_error_message(GetLastError())
                ));
            }
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
            if needed == 0 {
                let error = GetLastError();
                CloseHandle(token);
                return Err(format!(
                    "无法读取当前用户信息：{}",
                    win32_error_message(error)
                ));
            }
            let word_size = size_of::<usize>();
            let mut buffer = vec![0usize; (needed as usize).div_ceil(word_size)];
            let result = GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast::<c_void>(),
                needed,
                &mut needed,
            );
            let error = if result == 0 { Some(GetLastError()) } else { None };
            CloseHandle(token);
            if let Some(error) = error {
                return Err(format!(
                    "无法读取当前用户 SID：{}",
                    win32_error_message(error)
                ));
            }
            let token_user = &*(buffer.as_ptr() as *const TOKEN_USER);
            sid_to_string(token_user.User.Sid)
        }
    }

    unsafe fn sid_to_string(sid: *mut c_void) -> Result<String, String> {
        if sid.is_null() {
            return Err("当前用户 SID 为空".into());
        }
        let sid = unsafe { &*(sid as *const SID) };
        let sub_authority_count = sid.SubAuthorityCount as usize;
        if sub_authority_count > 15 {
            return Err("当前用户 SID 格式无效".into());
        }
        let authority = sid
            .IdentifierAuthority
            .Value
            .iter()
            .fold(0u64, |value, byte| (value << 8) | u64::from(*byte));
        let mut text = format!("S-{}-{}", sid.Revision, authority);
        let base = sid as *const SID as *const u8;
        for index in 0..sub_authority_count {
            let sub_authority = unsafe { ptr::read_unaligned(base.add(8 + index * 4).cast::<u32>()) };
            text.push('-');
            text.push_str(&sub_authority.to_string());
        }
        Ok(text)
    }

    fn win32_error_message(code: u32) -> String {
        let detail = io::Error::from_raw_os_error(code as i32).to_string();
        format!("{detail}（Win32 错误码 {code}）")
    }

    fn create_security_descriptor(sid: &str) -> Result<PSECURITY_DESCRIPTOR, String> {
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})\0").encode_utf16().collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!(
                "无法创建命名管道访问控制：{}",
                win32_error_message(unsafe { GetLastError() })
            ));
        }
        Ok(descriptor)
    }

    fn create_pipe_handle(
        pipe_name: &str,
        sid: &str,
    ) -> Result<HANDLE, PipeOpenError> {
        let descriptor = create_security_descriptor(sid).map_err(PipeOpenError::Failed)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let wide_name: Vec<u16> = pipe_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateNamedPipeW(
                wide_name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_BUFFER_BYTES,
                PIPE_BUFFER_BYTES,
                0,
                &attributes,
            )
        };
        unsafe {
            LocalFree(descriptor as HLOCAL);
        }
        if handle == INVALID_HANDLE_VALUE {
            let error = unsafe { GetLastError() };
            if matches!(
                error,
                ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY | ERROR_FILE_EXISTS
            ) {
                return Err(PipeOpenError::Occupied);
            }
            return Err(PipeOpenError::Failed(format!(
                "无法创建命名管道：{}",
                win32_error_message(error)
            )));
        }
        Ok(handle)
    }

    fn status_slot(pipe_name: &str, state: &str, message: Option<String>) -> Arc<Mutex<ExternalPipeStatus>> {
        Arc::new(Mutex::new(ExternalPipeStatus {
            pipe_name: pipe_name.to_string(),
            state: state.to_string(),
            message,
        }))
    }

    pub(super) fn start_pipe(
        app: &AppHandle,
        source: &'static str,
        pipe_name: &str,
        sid: &str,
    ) -> PipeSlot {
        let request_app = app.clone();
        let error_app = app.clone();
        start_pipe_listener(
            source,
            pipe_name,
            sid,
            Arc::new(move |request| crate::dispatch_external_preview(&request_app, request)),
            Arc::new(move |code| diagnostics::append(&error_app, "external-preview", code, None)),
        )
    }

    fn start_pipe_listener(
        source: &'static str,
        pipe_name: &str,
        sid: &str,
        on_request: RequestHandler,
        on_error: ErrorHandler,
    ) -> PipeSlot {
        let handle = match create_pipe_handle(pipe_name, sid) {
            Ok(handle) => handle,
            Err(PipeOpenError::Occupied) => {
                return PipeSlot {
                    status: status_slot(
                        pipe_name,
                        "occupied",
                        Some("同名命名管道已被占用，未抢占或终止其他进程".into()),
                    ),
                    server: None,
                };
            }
            Err(PipeOpenError::Failed(message)) => {
                return PipeSlot {
                    status: status_slot(pipe_name, "failed", Some(message)),
                    server: None,
                };
            }
        };

        let status = status_slot(pipe_name, "listening", None);
        let handle_slot = Arc::new(AtomicIsize::new(handle as isize));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));
        let thread_handle = Arc::clone(&handle_slot);
        let thread_stop = Arc::clone(&stop);
        let thread_status = Arc::clone(&status);
        let thread_id_slot = Arc::clone(&thread_id);
        let thread = std::thread::Builder::new()
            .name(format!("kview-pipe-{source}"))
            .spawn(move || {
                thread_id_slot.store(
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    Ordering::SeqCst,
                );
                pipe_listener_loop(
                    source,
                    thread_handle,
                    thread_stop,
                    thread_status,
                    on_request,
                    on_error,
                );
            });

        match thread {
            Ok(thread) => PipeSlot {
                status,
                server: Some(PipeServer {
                    stop,
                    handle: handle_slot,
                    thread_id,
                    thread: Some(thread),
                }),
            },
            Err(error) => {
                let raw = handle_slot.swap(0, Ordering::SeqCst);
                if raw != 0 {
                    unsafe {
                        CloseHandle(raw as HANDLE);
                    }
                }
                PipeSlot {
                    status: status_slot(
                        pipe_name,
                        "failed",
                        Some(format!("无法启动命名管道监听线程：{error}")),
                    ),
                    server: None,
                }
            }
        }
    }

    fn set_listener_failed(status: &Arc<Mutex<ExternalPipeStatus>>, message: String) {
        if let Ok(mut value) = status.lock() {
            value.state = "failed".into();
            value.message = Some(message);
        }
    }

    fn read_message(pipe: HANDLE, stop: &AtomicBool) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 1024];
        loop {
            if stop.load(Ordering::SeqCst) {
                return None;
            }
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    pipe,
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    &mut read,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let error = unsafe { GetLastError() };
                if error == ERROR_BROKEN_PIPE && !bytes.is_empty() {
                    return Some(bytes);
                }
                return None;
            }
            if read == 0 {
                return if bytes.is_empty() { None } else { Some(bytes) };
            }
            bytes.extend_from_slice(&buffer[..read as usize]);
            if let Some(index) = bytes.iter().position(|byte| *byte == b'\n') {
                bytes.truncate(index + 1);
                return Some(bytes);
            }
            if bytes.len() > MAX_MESSAGE_BYTES {
                return None;
            }
        }
    }

    fn pipe_listener_loop(
        source: &'static str,
        handle: Arc<AtomicIsize>,
        stop: Arc<AtomicBool>,
        status: Arc<Mutex<ExternalPipeStatus>>,
        on_request: RequestHandler,
        on_error: ErrorHandler,
    ) {
        let raw = handle.load(Ordering::SeqCst);
        if raw == 0 {
            return;
        }
        let pipe = raw as HANDLE;
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let connected = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
            if connected == 0 {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let error = unsafe { GetLastError() };
                if error == ERROR_PIPE_CONNECTED {
                } else if error == ERROR_NO_DATA || error == ERROR_BROKEN_PIPE {
                    unsafe {
                        DisconnectNamedPipe(pipe);
                    }
                    continue;
                } else {
                    set_listener_failed(
                        &status,
                        format!("命名管道连接失败：{}", win32_error_message(error)),
                    );
                    break;
                }
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            match read_message(pipe, &stop) {
                Some(line) => match parse_and_validate(source, &line) {
                    Ok(request) => on_request(request),
                    Err(_) => on_error("invalid-request"),
                },
                None => {
                    if !stop.load(Ordering::SeqCst) {
                        on_error("invalid-message");
                    }
                }
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            unsafe {
                DisconnectNamedPipe(pipe);
            }
        }
        let raw = handle.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                CloseHandle(raw as HANDLE);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::{
            sync::{
                atomic::{AtomicU32 as TestSequence, Ordering as TestOrdering},
                mpsc, Arc, Mutex,
            },
            time::Duration,
        };

        use windows_sys::Win32::{
            Foundation::{CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{CreateFileW, WriteFile, OPEN_EXISTING},
        };

        use super::{
            create_pipe_handle, current_user_sid, start_pipe_listener, win32_error_message,
            PipeOpenError, PipeSlot,
        };
        use crate::external_preview::{canonical_preview_path, ExternalPreviewRequest};

        static TEST_PIPE_SEQUENCE: TestSequence = TestSequence::new(1);

        fn test_pipe_name(tag: &str) -> String {
            format!(
                r"\\.\pipe\KView.Test.{}.{}.{}",
                std::process::id(),
                tag,
                TEST_PIPE_SEQUENCE.fetch_add(1, TestOrdering::SeqCst)
            )
        }

        fn temp_preview_file() -> (tempfile::TempDir, String) {
            let directory = tempfile::tempdir().expect("create temp directory");
            let path = directory.path().join("sample preview.txt");
            std::fs::write(&path, "sample").expect("write temp file");
            let canonical = canonical_preview_path(path.to_str().expect("utf8 temp path"), None)
                .expect("canonical preview path");
            (directory, canonical)
        }

        fn start_test_listener(
            source: &'static str,
            pipe_name: &str,
            sid: &str,
        ) -> (
            PipeSlot,
            mpsc::Receiver<ExternalPreviewRequest>,
            mpsc::Receiver<&'static str>,
        ) {
            let (request_tx, request_rx) = mpsc::channel();
            let (error_tx, error_rx) = mpsc::channel();
            let request_tx = Arc::new(Mutex::new(request_tx));
            let error_tx = Arc::new(Mutex::new(error_tx));
            let slot = start_pipe_listener(
                source,
                pipe_name,
                sid,
                Arc::new(move |request| {
                    if let Ok(tx) = request_tx.lock() {
                        let _ = tx.send(request);
                    }
                }),
                Arc::new(move |code| {
                    if let Ok(tx) = error_tx.lock() {
                        let _ = tx.send(code);
                    }
                }),
            );
            (slot, request_rx, error_rx)
        }

        struct TestPipeClient(HANDLE);

        impl TestPipeClient {
            fn connect(pipe_name: &str) -> Self {
                let wide_name: Vec<u16> =
                    pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
                let handle = unsafe {
                    CreateFileW(
                        wide_name.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                assert_ne!(
                    handle,
                    INVALID_HANDLE_VALUE,
                    "connect failed: {}",
                    win32_error_message(unsafe { GetLastError() })
                );
                Self(handle)
            }

            fn write(&self, bytes: &[u8]) {
                let mut written = 0u32;
                let ok = unsafe {
                    WriteFile(
                        self.0,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    )
                };
                assert_ne!(
                    ok,
                    0,
                    "write failed: {}",
                    win32_error_message(unsafe { GetLastError() })
                );
                assert_eq!(written as usize, bytes.len());
            }
        }

        impl Drop for TestPipeClient {
            fn drop(&mut self) {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }

        #[test]
        fn occupied_pipe_is_left_untouched_and_can_retry_after_release() {
            let sid = current_user_sid().expect("current user sid");
            let pipe_name = test_pipe_name("occupied");
            let existing = create_pipe_handle(&pipe_name, &sid).expect("create existing pipe");
            let (occupied, _, _) = start_test_listener("arke", &pipe_name, &sid);
            let occupied_status = occupied.status().expect("occupied status");
            assert_eq!(occupied_status.state, "occupied");
            assert!(occupied.server.is_none());
            assert!(
                matches!(create_pipe_handle(&pipe_name, &sid), Err(PipeOpenError::Occupied)),
                "existing pipe must remain owned by its original handle"
            );
            unsafe {
                CloseHandle(existing);
            }
            drop(occupied);

            let (retry, _, _) = start_test_listener("arke", &pipe_name, &sid);
            assert_eq!(retry.status().expect("retry status").state, "listening");
            drop(retry);
        }

        #[test]
        fn listener_receives_line_and_shutdown_releases_pipe() {
            let sid = current_user_sid().expect("current user sid");
            let (_directory, canonical) = temp_preview_file();
            let pipe_name = test_pipe_name("message");
            let (mut slot, requests, _) = start_test_listener("arke", &pipe_name, &sid);
            assert_eq!(slot.status().expect("listening status").state, "listening");

            let client = TestPipeClient::connect(&pipe_name);
            client.write(format!("Toggle|{canonical}\r\n").as_bytes());
            let request = requests
                .recv_timeout(Duration::from_secs(3))
                .expect("receive parsed request");
            assert_eq!(request.source, "arke");
            assert_eq!(request.action, "toggle");
            assert_eq!(request.path, canonical);
            assert!(!request.window_visible);
            assert!(!request.window_revealed);

            let server = slot.server.take().expect("running pipe server");
            let (done_tx, done_rx) = mpsc::channel();
            let shutdown_thread = std::thread::spawn(move || {
                server.shutdown();
                let _ = done_tx.send(());
            });
            done_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("shutdown must unblock and join listener");
            shutdown_thread.join().expect("join shutdown thread");
            drop(client);
            drop(slot);

            let restarted = create_pipe_handle(&pipe_name, &sid)
                .expect("pipe name must be released after shutdown");
            unsafe {
                CloseHandle(restarted);
            }
        }

        #[test]
        fn shutdown_without_client_releases_pipe_promptly() {
            let sid = current_user_sid().expect("current user sid");
            let pipe_name = test_pipe_name("idle-stop");
            let (mut slot, _, _) = start_test_listener("arke", &pipe_name, &sid);
            let server = slot.server.take().expect("running pipe server");
            let (done_tx, done_rx) = mpsc::channel();
            let shutdown_thread = std::thread::spawn(move || {
                server.shutdown();
                let _ = done_tx.send(());
            });
            done_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("idle shutdown must unblock listener");
            shutdown_thread.join().expect("join shutdown thread");
            drop(slot);

            let restarted = create_pipe_handle(&pipe_name, &sid)
                .expect("idle pipe must be released immediately");
            unsafe {
                CloseHandle(restarted);
            }
        }

        #[test]
        fn sources_keep_independent_pipes_and_release_only_own_listener() {
            let sid = current_user_sid().expect("current user sid");
            let (_directory, canonical) = temp_preview_file();
            let arke_name = test_pipe_name("arke");
            let quicklook_name = test_pipe_name("quicklook");
            let (arke, arke_requests, _) = start_test_listener("arke", &arke_name, &sid);
            let (quicklook, quicklook_requests, _) =
                start_test_listener("quicklook", &quicklook_name, &sid);

            let arke_client = TestPipeClient::connect(&arke_name);
            arke_client.write(format!("Toggle|{canonical}\r\n").as_bytes());
            let arke_request = arke_requests
                .recv_timeout(Duration::from_secs(3))
                .expect("receive arke request");
            assert_eq!(arke_request.source, "arke");
            assert_eq!(arke_request.action, "toggle");

            let quicklook_client = TestPipeClient::connect(&quicklook_name);
            quicklook_client.write(
                format!("QuickLook.App.PipeMessages.Toggle|{canonical}|\r\n").as_bytes(),
            );
            let quicklook_request = quicklook_requests
                .recv_timeout(Duration::from_secs(3))
                .expect("receive quicklook request");
            assert_eq!(quicklook_request.source, "quicklook");
            assert_eq!(quicklook_request.action, "toggle");
            assert_eq!(quicklook_request.path, canonical);

            drop(quicklook_client);
            drop(arke_client);
            drop(arke);
            let released_arke = create_pipe_handle(&arke_name, &sid)
                .expect("dropping arke listener must release its pipe");
            unsafe {
                CloseHandle(released_arke);
            }
            assert_eq!(
                quicklook.status().expect("quicklook status").state,
                "listening"
            );
            assert!(
                matches!(
                    create_pipe_handle(&quicklook_name, &sid),
                    Err(PipeOpenError::Occupied)
                ),
                "quicklook pipe must remain held independently"
            );
            drop(quicklook);
        }
    }
}

#[cfg(target_os = "windows")]
use windows_pipes::{current_user_sid, start_pipe};

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    fn temp_preview_file() -> (tempfile::TempDir, String) {
        let directory = tempfile::tempdir().expect("create temp directory");
        let path = directory.path().join("示例 预览.txt");
        std::fs::write(&path, "sample").expect("write temp file");
        let canonical = canonical_preview_path(path.to_str().expect("utf8 temp path"), None)
            .expect("canonical preview path");
        (directory, canonical)
    }

    #[test]
    fn parses_arke_toggle_and_switch_after_path_validation() {
        let (_directory, canonical) = temp_preview_file();
        let mut request = parse_and_validate("arke", format!("Toggle|{canonical}\r\n").as_bytes())
            .expect("parse arke toggle");
        assert_eq!(request.source, "arke");
        assert_eq!(request.action, "toggle");
        assert_eq!(request.path, canonical);
        assert!(!request.window_visible);
        assert!(!request.window_revealed);
        request.window_visible = true;
        request.window_revealed = true;
        let serialized = serde_json::to_value(&request).expect("serialize request");
        assert_eq!(serialized["windowVisible"], true);
        assert_eq!(serialized["windowRevealed"], true);
        assert_eq!(serialized["source"], "arke");

        let switch = parse_and_validate("arke", format!("Switch|{canonical}\r\n").as_bytes())
            .expect("parse arke switch");
        assert_eq!(switch.action, "switch");

        let eof_terminated = parse_and_validate("arke", format!("Toggle|{canonical}").as_bytes())
            .expect("parse line closed at eof");
        assert_eq!(eof_terminated.action, "toggle");
    }

    #[test]
    fn parses_quicklook_messages_with_prefix_and_trailing_pipe() {
        let (_directory, canonical) = temp_preview_file();
        let toggle = parse_and_validate(
            "quicklook",
            format!("QuickLook.App.PipeMessages.Toggle|{canonical}|\r\n").as_bytes(),
        )
        .expect("parse quicklook toggle");
        assert_eq!(toggle.source, "quicklook");
        assert_eq!(toggle.action, "toggle");
        assert_eq!(toggle.path, canonical);

        let switch = parse_and_validate(
            "quicklook",
            format!("QuickLook.App.PipeMessages.Switch|{canonical}|").as_bytes(),
        )
        .expect("parse quicklook switch");
        assert_eq!(switch.action, "switch");
    }

    #[test]
    fn rejects_invalid_messages_and_non_file_paths() {
        let directory = tempfile::tempdir().expect("create temp directory");
        let file_path = directory.path().join("sample.txt");
        std::fs::write(&file_path, "sample").expect("write temp file");
        let canonical = canonical_preview_path(file_path.to_str().expect("utf8"), None)
            .expect("canonical file path");

        assert!(canonical_preview_path(directory.path().to_str().expect("utf8"), None).is_err());
        assert!(parse_and_validate("arke", b"Toggle|relative.txt\r\n").is_err());
        assert!(parse_and_validate("arke", b"Invoke|C:\\missing.txt\r\n").is_err());
        assert!(parse_and_validate("arke", &[0xff, 0xfe]).is_err());
        assert!(
            parse_and_validate("arke", format!("Toggle|{canonical}\r\nExtra").as_bytes()).is_err()
        );
        assert!(parse_and_validate(
            "quicklook",
            format!("QuickLook.App.PipeMessages.Toggle|{canonical}").as_bytes()
        )
        .is_err());
        assert!(parse_and_validate(
            "quicklook",
            format!("QuickLook.App.PipeMessages.Invoke|{canonical}|").as_bytes()
        )
        .is_err());
        assert!(parse_and_validate(
            "quicklook",
            format!("Other.Toggle|{canonical}|").as_bytes()
        )
        .is_err());
        assert!(parse_and_validate(
            "other",
            format!("Toggle|{canonical}\r\n").as_bytes()
        )
        .is_err());
    }
}

#[cfg(all(test, target_os = "windows"))]
mod window_tests {
    use std::sync::Mutex;

    use windows_sys::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetForegroundWindow, GetWindow, GetWindowLongW,
            IsIconic, IsWindowVisible, SetWindowPos, ShowWindow, GWL_EXSTYLE, GW_HWNDPREV,
            HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SWP_SHOWWINDOW, SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    };

    use super::{hide_visible_hwnd, show_hwnd_without_focus};

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    struct TestWindow(HWND);

    impl Drop for TestWindow {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn class_name() -> Vec<u16> {
        "STATIC\0".encode_utf16().collect()
    }

    fn title() -> Vec<u16> {
        "KView window show test\0".encode_utf16().collect()
    }

    fn create_window(class: &[u16], title: &[u16], visible: bool) -> TestWindow {
        let style = WS_OVERLAPPEDWINDOW | if visible { WS_VISIBLE } else { 0 };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                style,
                -200,
                -200,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(
            !hwnd.is_null(),
            "create test window: {}",
            std::io::Error::last_os_error()
        );
        TestWindow(hwnd)
    }

    fn above(upper: HWND, lower: HWND) -> bool {
        let mut current = unsafe { GetWindow(lower, GW_HWNDPREV) };
        while !current.is_null() {
            if current == upper {
                return true;
            }
            current = unsafe { GetWindow(current, GW_HWNDPREV) };
        }
        false
    }

    fn lock_tests() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn topmost(hwnd: HWND) -> bool {
        let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        style & WS_EX_TOPMOST != 0
    }

    #[test]
    fn repeated_native_preview_closes_leave_window_hidden() {
        let _guard = lock_tests();
        let target = create_window(&class_name(), &title(), false);
        for _ in 0..3 {
            show_hwnd_without_focus(target.0).expect("显示预览");
            assert_ne!(unsafe { IsWindowVisible(target.0) }, 0);
            hide_visible_hwnd(target.0).expect("隐藏预览");
            assert_eq!(unsafe { IsWindowVisible(target.0) }, 0);
        }
    }

    #[test]
    fn shows_hidden_window_above_peer_without_stealing_focus_or_topmost() {
        let _guard = lock_tests();
        let class = class_name();
        let title = title();
        let anchor = create_window(&class, &title, false);
        let target = create_window(&class, &title, false);
        unsafe {
            let _ = SetWindowPos(
                anchor.0,
                HWND_TOP,
                -200,
                -200,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(target.0, SW_HIDE);
        }
        assert_eq!(unsafe { IsWindowVisible(target.0) }, 0);
        let foreground = unsafe { GetForegroundWindow() };
        show_hwnd_without_focus(target.0).expect("show hidden window");
        assert_eq!(unsafe { IsWindowVisible(target.0) }, 1);
        assert!(above(target.0, anchor.0), "target must be above the anchor window");
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        assert!(!topmost(target.0), "showing the window must not make it topmost");
    }

    #[test]
    fn restores_minimized_window_without_stealing_focus_or_topmost() {
        let _guard = lock_tests();
        let class = class_name();
        let title = title();
        let target = create_window(&class, &title, false);
        unsafe {
            let _ = ShowWindow(target.0, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(target.0, SW_SHOWMINNOACTIVE);
        }
        assert_eq!(unsafe { IsIconic(target.0) }, 1);
        let foreground = unsafe { GetForegroundWindow() };
        show_hwnd_without_focus(target.0).expect("restore minimized window");
        assert_eq!(unsafe { IsWindowVisible(target.0) }, 1);
        assert_eq!(unsafe { IsIconic(target.0) }, 0);
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        assert!(!topmost(target.0));
    }

    #[test]
    fn shows_hidden_pinned_window_and_keeps_it_topmost() {
        let _guard = lock_tests();
        let class = class_name();
        let title = title();
        let target = create_window(&class, &title, true);
        unsafe {
            let set = SetWindowPos(
                target.0,
                HWND_TOPMOST,
                -200,
                -200,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
            assert_ne!(set, 0, "set pinned: {}", std::io::Error::last_os_error());
            assert!(topmost(target.0), "test window must be pinned before hiding");
            let _ = ShowWindow(target.0, SW_HIDE);
        }
        assert_eq!(unsafe { IsWindowVisible(target.0) }, 0);
        assert!(topmost(target.0), "test window must stay pinned after hiding");
        let foreground = unsafe { GetForegroundWindow() };
        show_hwnd_without_focus(target.0).expect("show pinned window");
        assert_eq!(unsafe { IsWindowVisible(target.0) }, 1);
        assert!(topmost(target.0), "showing must preserve the existing pin state");
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        unsafe {
            let _ = SetWindowPos(
                target.0,
                HWND_NOTOPMOST,
                -200,
                -200,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }
}
