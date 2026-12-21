//! Raw Windows FFI declarations and small shared helpers.
//!
//! Nova links directly against the standard Windows system DLLs so the native
//! API layer does not require any additional crates.

#![allow(dead_code)]

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProcessEntry32W {
    pub size: u32,
    pub usage: u32,
    pub process_id: u32,
    pub default_heap_id: usize,
    pub module_id: u32,
    pub threads: u32,
    pub parent_process_id: u32,
    pub base_priority: i32,
    pub flags: u32,
    pub executable: [u16; 260],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ThreadEntry32 {
    pub size: u32,
    pub usage: u32,
    pub thread_id: u32,
    pub owner_process_id: u32,
    pub base_priority: i32,
    pub delta_priority: i32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SystemInfo {
    pub processor_architecture: u16,
    pub reserved: u16,
    pub page_size: u32,
    pub minimum_application_address: *mut c_void,
    pub maximum_application_address: *mut c_void,
    pub active_processor_mask: usize,
    pub number_of_processors: u32,
    pub processor_type: u32,
    pub allocation_granularity: u32,
    pub processor_level: u16,
    pub processor_revision: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MemoryBasicInformation {
    pub base_address: *mut c_void,
    pub allocation_base: *mut c_void,
    pub allocation_protect: u32,
    pub partition_id: u16,
    pub region_size: usize,
    pub state: u32,
    pub protect: u32,
    pub kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ModuleInfo {
    pub base: *mut c_void,
    pub size: u32,
    pub entry: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OsVersionInfoW {
    pub size: u32,
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub platform: u32,
    pub csd: [u16; 128],
}

impl Default for OsVersionInfoW {
    fn default() -> Self {
        Self {
            size: 0,
            major: 0,
            minor: 0,
            build: 0,
            platform: 0,
            csd: [0; 128],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MemoryStatusEx {
    pub length: u32,
    pub memory_load: u32,
    pub total_phys: u64,
    pub avail_phys: u64,
    pub total_page_file: u64,
    pub avail_page_file: u64,
    pub total_virtual: u64,
    pub avail_virtual: u64,
    pub avail_extended_virtual: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Luid {
    pub low: u32,
    pub high: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TokenPrivileges {
    pub count: u32,
    pub luid: Luid,
    pub attributes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FileTime {
    pub low: u32,
    pub high: u32,
}

#[repr(C)]
pub struct StartupInfoW {
    pub cb: u32,
    pub reserved: *mut u16,
    pub desktop: *mut u16,
    pub title: *mut u16,
    pub x: u32,
    pub y: u32,
    pub x_size: u32,
    pub y_size: u32,
    pub x_count_chars: u32,
    pub y_count_chars: u32,
    pub fill_attribute: u32,
    pub flags: u32,
    pub show_window: u16,
    pub reserved2_size: u16,
    pub reserved2: *mut u8,
    pub std_input: *mut c_void,
    pub std_output: *mut c_void,
    pub std_error: *mut c_void,
}

impl Default for StartupInfoW {
    fn default() -> Self {
        Self {
            cb: std::mem::size_of::<StartupInfoW>() as u32,
            reserved: std::ptr::null_mut(),
            desktop: std::ptr::null_mut(),
            title: std::ptr::null_mut(),
            x: 0,
            y: 0,
            x_size: 0,
            y_size: 0,
            x_count_chars: 0,
            y_count_chars: 0,
            fill_attribute: 0,
            flags: 0,
            show_window: 0,
            reserved2_size: 0,
            reserved2: std::ptr::null_mut(),
            std_input: std::ptr::null_mut(),
            std_output: std::ptr::null_mut(),
            std_error: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProcessInformation {
    pub process: *mut c_void,
    pub thread: *mut c_void,
    pub process_id: u32,
    pub thread_id: u32,
}

pub type EnumWindowsProc = unsafe extern "system" fn(*mut c_void, isize) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetCurrentProcess() -> *mut c_void;
    pub fn GetCurrentThread() -> *mut c_void;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentThreadId() -> u32;
    pub fn GetThreadId(thread: *mut c_void) -> u32;
    pub fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
    pub fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    pub fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    pub fn Thread32First(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> i32;
    pub fn Thread32Next(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> i32;
    pub fn CloseHandle(handle: *mut c_void) -> i32;
    pub fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut c_void;
    pub fn OpenThread(access: u32, inherit: i32, thread_id: u32) -> *mut c_void;
    pub fn IsWow64Process(process: *mut c_void, wow64: *mut i32) -> i32;
    pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    pub fn GetModuleFileNameW(module: *mut c_void, filename: *mut u16, size: u32) -> u32;
    pub fn QueryFullProcessImageNameW(
        process: *mut c_void,
        flags: u32,
        filename: *mut u16,
        size: *mut u32,
    ) -> i32;
    pub fn GetNativeSystemInfo(info: *mut SystemInfo);
    pub fn GetVersion() -> u32;
    pub fn GetLastError() -> u32;
    pub fn SetLastError(code: u32);
    pub fn VirtualAlloc(
        address: *mut c_void,
        size: usize,
        allocation_type: u32,
        protect: u32,
    ) -> *mut c_void;
    pub fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> i32;
    pub fn VirtualProtect(
        address: *mut c_void,
        size: usize,
        new_protect: u32,
        old_protect: *mut u32,
    ) -> i32;
    pub fn VirtualQuery(
        address: *const c_void,
        information: *mut MemoryBasicInformation,
        size: usize,
    ) -> usize;
    pub fn VirtualAllocEx(
        process: *mut c_void,
        address: *mut c_void,
        size: usize,
        allocation_type: u32,
        protect: u32,
    ) -> *mut c_void;
    pub fn VirtualFreeEx(
        process: *mut c_void,
        address: *mut c_void,
        size: usize,
        free_type: u32,
    ) -> i32;
    pub fn VirtualProtectEx(
        process: *mut c_void,
        address: *mut c_void,
        size: usize,
        new_protect: u32,
        old_protect: *mut u32,
    ) -> i32;
    pub fn VirtualQueryEx(
        process: *mut c_void,
        address: *const c_void,
        information: *mut MemoryBasicInformation,
        size: usize,
    ) -> usize;
    pub fn ReadProcessMemory(
        process: *mut c_void,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
        bytes_read: *mut usize,
    ) -> i32;
    pub fn WriteProcessMemory(
        process: *mut c_void,
        address: *const c_void,
        buffer: *const c_void,
        size: usize,
        bytes_written: *mut usize,
    ) -> i32;
    pub fn FlushInstructionCache(process: *mut c_void, address: *const c_void, size: usize) -> i32;
    pub fn LoadLibraryW(name: *const u16) -> *mut c_void;
    pub fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    pub fn FreeLibrary(module: *mut c_void) -> i32;
    pub fn CreateRemoteThread(
        process: *mut c_void,
        attributes: *mut c_void,
        stack_size: usize,
        start: *mut c_void,
        parameter: *mut c_void,
        flags: u32,
        thread_id: *mut u32,
    ) -> *mut c_void;
    pub fn CreateThread(
        attributes: *mut c_void,
        stack_size: usize,
        start: *mut c_void,
        parameter: *mut c_void,
        flags: u32,
        thread_id: *mut u32,
    ) -> *mut c_void;
    pub fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    pub fn GetExitCodeThread(handle: *mut c_void, code: *mut u32) -> i32;
    pub fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
    pub fn TerminateProcess(handle: *mut c_void, code: u32) -> i32;
    pub fn SuspendThread(handle: *mut c_void) -> u32;
    pub fn ResumeThread(handle: *mut c_void) -> u32;
    pub fn GetThreadContext(handle: *mut c_void, context: *mut c_void) -> i32;
    pub fn SetThreadContext(handle: *mut c_void, context: *const c_void) -> i32;
    pub fn GetThreadPriority(handle: *mut c_void) -> i32;
    pub fn SetThreadPriority(handle: *mut c_void, priority: i32) -> i32;
    #[allow(clippy::too_many_arguments)]
    pub fn CreateProcessW(
        application: *const u16,
        command_line: *mut u16,
        process_attributes: *mut c_void,
        thread_attributes: *mut c_void,
        inherit_handles: i32,
        flags: u32,
        environment: *mut c_void,
        current_directory: *const u16,
        startup_info: *mut StartupInfoW,
        process_info: *mut ProcessInformation,
    ) -> i32;
    pub fn GetComputerNameW(buffer: *mut u16, size: *mut u32) -> i32;
    pub fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
    pub fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> i32;
    pub fn GetTickCount64() -> u64;
    pub fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    #[allow(clippy::too_many_arguments)]
    pub fn FormatMessageW(
        flags: u32,
        source: *const c_void,
        message_id: u32,
        language_id: u32,
        buffer: *mut u16,
        size: u32,
        arguments: *mut *mut c_void,
    ) -> u32;
    pub fn Beep(frequency: u32, duration: u32) -> i32;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    pub fn GlobalLock(handle: *mut c_void) -> *mut c_void;
    pub fn GlobalUnlock(handle: *mut c_void) -> i32;
    pub fn GlobalFree(handle: *mut c_void) -> *mut c_void;
    pub fn IsDebuggerPresent() -> i32;
    pub fn CheckRemoteDebuggerPresent(process: *mut c_void, present: *mut i32) -> i32;
    pub fn LocalFree(handle: *mut c_void) -> *mut c_void;
    pub fn GetEnvironmentStringsW() -> *mut u16;
    pub fn FreeEnvironmentStringsW(block: *mut u16) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    pub fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    pub fn NtSuspendProcess(process: *mut c_void) -> i32;
    pub fn NtResumeProcess(process: *mut c_void) -> i32;
}

#[link(name = "psapi")]
unsafe extern "system" {
    pub fn EnumProcessModulesEx(
        process: *mut c_void,
        modules: *mut *mut c_void,
        bytes: u32,
        needed: *mut u32,
        filter: u32,
    ) -> i32;
    pub fn GetModuleFileNameExW(
        process: *mut c_void,
        module: *mut c_void,
        filename: *mut u16,
        size: u32,
    ) -> u32;
    pub fn GetModuleInformation(
        process: *mut c_void,
        module: *mut c_void,
        information: *mut ModuleInfo,
        size: u32,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn EnumWindows(callback: EnumWindowsProc, lparam: isize) -> i32;
    pub fn EnumChildWindows(window: *mut c_void, callback: EnumWindowsProc, lparam: isize) -> i32;
    pub fn GetWindowTextW(window: *mut c_void, buffer: *mut u16, max: i32) -> i32;
    pub fn GetWindowTextLengthW(window: *mut c_void) -> i32;
    pub fn GetClassNameW(window: *mut c_void, buffer: *mut u16, max: i32) -> i32;
    pub fn IsWindow(window: *mut c_void) -> i32;
    pub fn IsWindowVisible(window: *mut c_void) -> i32;
    pub fn IsWindowEnabled(window: *mut c_void) -> i32;
    pub fn IsIconic(window: *mut c_void) -> i32;
    pub fn IsZoomed(window: *mut c_void) -> i32;
    pub fn GetWindowRect(window: *mut c_void, rect: *mut Rect) -> i32;
    pub fn GetClientRect(window: *mut c_void, rect: *mut Rect) -> i32;
    pub fn GetWindowThreadProcessId(window: *mut c_void, process_id: *mut u32) -> u32;
    pub fn ShowWindow(window: *mut c_void, command: i32) -> i32;
    pub fn ShowWindowAsync(window: *mut c_void, command: i32) -> i32;
    pub fn SetWindowPos(
        window: *mut c_void,
        after: *mut c_void,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    pub fn SetWindowTextW(window: *mut c_void, text: *const u16) -> i32;
    pub fn SendMessageW(window: *mut c_void, message: u32, wparam: usize, lparam: isize) -> isize;
    pub fn SendMessageTimeoutW(
        window: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    pub fn PostMessageW(window: *mut c_void, message: u32, wparam: usize, lparam: isize) -> i32;
    pub fn SetForegroundWindow(window: *mut c_void) -> i32;
    pub fn BringWindowToTop(window: *mut c_void) -> i32;
    pub fn GetForegroundWindow() -> *mut c_void;
    pub fn MessageBoxW(
        window: *mut c_void,
        text: *const u16,
        caption: *const u16,
        kind: u32,
    ) -> i32;
    pub fn GetCursorPos(point: *mut Point) -> i32;
    pub fn SetCursorPos(x: i32, y: i32) -> i32;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn OpenClipboard(window: *mut c_void) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn GetClipboardData(format: u32) -> *mut c_void;
    pub fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    pub fn IsClipboardFormatAvailable(format: u32) -> i32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    pub fn GetTokenInformation(
        token: *mut c_void,
        class: u32,
        information: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    pub fn AdjustTokenPrivileges(
        token: *mut c_void,
        disable_all: i32,
        new_state: *const TokenPrivileges,
        buffer_length: u32,
        previous: *mut c_void,
        returned: *mut u32,
    ) -> i32;
    pub fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut Luid) -> i32;
    pub fn LookupPrivilegeNameW(
        system: *const u16,
        luid: *const Luid,
        name: *mut u16,
        length: *mut u32,
    ) -> i32;
    pub fn LookupAccountSidW(
        system: *const u16,
        sid: *mut c_void,
        name: *mut u16,
        name_length: *mut u32,
        domain: *mut u16,
        domain_length: *mut u32,
        sid_type: *mut u32,
    ) -> i32;
    pub fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> i32;
    pub fn ConvertStringSidToSidW(text: *const u16, sid: *mut *mut c_void) -> i32;
    pub fn CheckTokenMembership(token: *mut c_void, sid: *mut c_void, member: *mut i32) -> i32;
    pub fn GetSidSubAuthorityCount(sid: *mut c_void) -> *mut u8;
    pub fn GetSidSubAuthority(sid: *mut c_void, index: u32) -> *mut u32;
    pub fn GetUserNameW(buffer: *mut u16, length: *mut u32) -> i32;
    pub fn RegOpenKeyExW(
        key: *mut c_void,
        subkey: *const u16,
        options: u32,
        access: u32,
        result: *mut *mut c_void,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    pub fn RegCreateKeyExW(
        key: *mut c_void,
        subkey: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        access: u32,
        attributes: *mut c_void,
        result: *mut *mut c_void,
        disposition: *mut u32,
    ) -> i32;
    pub fn RegQueryValueExW(
        key: *mut c_void,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        length: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(
        key: *mut c_void,
        name: *const u16,
        reserved: u32,
        kind: u32,
        data: *const u8,
        length: u32,
    ) -> i32;
    pub fn RegDeleteValueW(key: *mut c_void, name: *const u16) -> i32;
    pub fn RegDeleteKeyExW(key: *mut c_void, subkey: *const u16, access: u32, reserved: u32)
    -> i32;
    pub fn RegDeleteTreeW(key: *mut c_void, subkey: *const u16) -> i32;
    #[allow(clippy::too_many_arguments)]
    pub fn RegEnumKeyExW(
        key: *mut c_void,
        index: u32,
        name: *mut u16,
        name_length: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_length: *mut u32,
        last_write: *mut FileTime,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    pub fn RegEnumValueW(
        key: *mut c_void,
        index: u32,
        name: *mut u16,
        name_length: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        length: *mut u32,
    ) -> i32;
    pub fn RegCloseKey(key: *mut c_void) -> i32;
}

// Frequently used constants.
pub const INVALID_HANDLE_VALUE: isize = -1;
pub const ERROR_SUCCESS: u32 = 0;
pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_NO_MORE_FILES: u32 = 18;
pub const ERROR_MORE_DATA: u32 = 234;
pub const ERROR_NO_MORE_ITEMS: u32 = 259;
pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const ERROR_NOT_ALL_ASSIGNED: u32 = 1300;
pub const STILL_ACTIVE: u32 = 259;
pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
pub const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const WAIT_FAILED: u32 = 0xFFFF_FFFF;
pub const INFINITE: u32 = 0xFFFF_FFFF;

pub const PROCESS_TERMINATE: u32 = 0x0001;
pub const PROCESS_CREATE_THREAD: u32 = 0x0002;
pub const PROCESS_SET_SESSIONID: u32 = 0x0004;
pub const PROCESS_VM_OPERATION: u32 = 0x0008;
pub const PROCESS_VM_READ: u32 = 0x0010;
pub const PROCESS_VM_WRITE: u32 = 0x0020;
pub const PROCESS_DUP_HANDLE: u32 = 0x0040;
pub const PROCESS_CREATE_PROCESS: u32 = 0x0080;
pub const PROCESS_SET_QUOTA: u32 = 0x0100;
pub const PROCESS_SET_INFORMATION: u32 = 0x0200;
pub const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
pub const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const PROCESS_ALL_ACCESS: u32 = 0x001F_FFFF;
pub const THREAD_TERMINATE: u32 = 0x0001;
pub const THREAD_SUSPEND_RESUME: u32 = 0x0002;
pub const THREAD_GET_CONTEXT: u32 = 0x0008;
pub const THREAD_SET_CONTEXT: u32 = 0x0010;
pub const THREAD_SET_INFORMATION: u32 = 0x0020;
pub const THREAD_QUERY_INFORMATION: u32 = 0x0040;
pub const THREAD_SET_THREAD_TOKEN: u32 = 0x0080;
pub const THREAD_IMPERSONATE: u32 = 0x0100;
pub const THREAD_DIRECT_IMPERSONATION: u32 = 0x0200;
pub const THREAD_ALL_ACCESS: u32 = 0x001F_03FF;

pub const MEM_COMMIT: u32 = 0x0000_1000;
pub const MEM_RESERVE: u32 = 0x0000_2000;
pub const MEM_DECOMMIT: u32 = 0x0000_4000;
pub const MEM_RELEASE: u32 = 0x0000_8000;
pub const MEM_FREE: u32 = 0x0001_0000;
pub const MEM_PRIVATE: u32 = 0x0002_0000;
pub const MEM_MAPPED: u32 = 0x0004_0000;
pub const MEM_IMAGE: u32 = 0x0100_0000;

pub const PAGE_NOACCESS: u32 = 0x01;
pub const PAGE_READONLY: u32 = 0x02;
pub const PAGE_READWRITE: u32 = 0x04;
pub const PAGE_WRITECOPY: u32 = 0x08;
pub const PAGE_EXECUTE: u32 = 0x10;
pub const PAGE_EXECUTE_READ: u32 = 0x20;
pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;
pub const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;
pub const PAGE_GUARD: u32 = 0x100;
pub const PAGE_NOCACHE: u32 = 0x200;
pub const PAGE_WRITECOMBINE: u32 = 0x400;

pub const CREATE_SUSPENDED: u32 = 0x0000_0004;
pub const DETACHED_PROCESS: u32 = 0x0000_0008;
pub const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const STARTF_USESHOWWINDOW: u32 = 0x0000_0001;
pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_SHOWMINIMIZED: i32 = 2;
pub const SW_SHOWMAXIMIZED: i32 = 3;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const SW_SHOW: i32 = 5;
pub const SW_MINIMIZE: i32 = 6;
pub const SW_SHOWMINNOACTIVE: i32 = 7;
pub const SW_SHOWNA: i32 = 8;
pub const SW_RESTORE: i32 = 9;

pub const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;
pub const LOAD_LIBRARY_AS_DATAFILE: u32 = 0x0000_0002;
pub const DONT_RESOLVE_DLL_REFERENCES: u32 = 0x0000_0001;
pub const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
pub const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;

pub const TOKEN_QUERY: u32 = 0x0008;
pub const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
pub const SE_PRIVILEGE_ENABLED: u32 = 0x0000_0002;
pub const TOKEN_USER_CLASS: u32 = 1;
pub const TOKEN_PRIVILEGES_CLASS: u32 = 3;
pub const TOKEN_ELEVATION_CLASS: u32 = 20;
pub const TOKEN_ELEVATION_TYPE_CLASS: u32 = 18;
pub const TOKEN_INTEGRITY_LEVEL_CLASS: u32 = 25;

pub const KEY_QUERY_VALUE: u32 = 0x0001;
pub const KEY_SET_VALUE: u32 = 0x0002;
pub const KEY_CREATE_SUB_KEY: u32 = 0x0004;
pub const KEY_ENUMERATE_SUB_KEYS: u32 = 0x0008;
pub const KEY_READ: u32 = 0x0002_0019;
pub const KEY_WRITE: u32 = 0x0002_0006;
pub const KEY_ALL_ACCESS: u32 = 0x000F_003F;

pub const REG_NONE: u32 = 0;
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;
pub const REG_MULTI_SZ: u32 = 7;
pub const REG_QWORD: u32 = 11;

pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const SM_XVIRTUALSCREEN: i32 = 76;
pub const SM_YVIRTUALSCREEN: i32 = 77;
pub const SM_CXVIRTUALSCREEN: i32 = 78;
pub const SM_CYVIRTUALSCREEN: i32 = 79;

pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;

/// RAII guard for a Win32 handle that must be released with `CloseHandle`.
pub struct OwnedHandle(*mut c_void);

impl OwnedHandle {
    /// # Safety
    /// `handle` must be a handle owned by the caller that should be closed on
    /// drop, or null/`INVALID_HANDLE_VALUE`.
    pub unsafe fn new(handle: *mut c_void) -> Self {
        Self(handle)
    }

    pub fn raw(&self) -> *mut c_void {
        self.0
    }

    pub fn is_invalid(&self) -> bool {
        self.0.is_null() || self.0 as isize == INVALID_HANDLE_VALUE
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.is_invalid() {
            // SAFETY: the guard owns this handle and closes it exactly once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

pub fn wide_without_nul(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().collect()
}

pub fn from_wide_until_nul(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

pub fn last_error() -> u32 {
    // SAFETY: GetLastError has no preconditions.
    unsafe { GetLastError() }
}

pub fn win_error(label: &str) -> String {
    let code = last_error();
    format!(
        "{label} failed with Windows error {code}: {}.",
        error_text(code)
    )
}

pub fn error_with_code(label: &str, code: u32) -> String {
    format!(
        "{label} failed with Windows error {code}: {}.",
        error_text(code)
    )
}

pub fn error_text(code: u32) -> String {
    if code == 0 {
        return "The operation completed successfully".into();
    }
    let mut buffer = vec![0u16; 1024];
    // SAFETY: buffer is valid and writable for its length. FORMAT_MESSAGE_FROM_SYSTEM |
    // FORMAT_MESSAGE_IGNORE_INSERTS = 0x1000 | 0x200.
    let len = unsafe {
        FormatMessageW(
            0x0000_1200,
            std::ptr::null(),
            code,
            0,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            std::ptr::null_mut(),
        )
    };
    if len == 0 {
        return format!("unknown error code {code}");
    }
    let text = String::from_utf16_lossy(&buffer[..len as usize]);
    text.trim().trim_end_matches('.').to_string()
}

/// Parses a protection specification: a numeric page-protection value, a
/// friendly name such as `"readwrite"`/`"rwx"`/`"execute_read"`, or names
/// combined with `+` or `|` (for example `"readwrite+guard"`).
pub fn parse_protection(value: &crate::value::Value) -> Result<u32, String> {
    use crate::value::Value;
    match value {
        Value::Int(number) => u32::try_from(*number)
            .map_err(|_| "Protection value must be a 32-bit unsigned integer.".into()),
        Value::String(text) => parse_protection_text(text),
        other => Err(format!(
            "Expected a protection name or integer, received {}.",
            other.type_name()
        )),
    }
}

pub fn parse_protection_text(text: &str) -> Result<u32, String> {
    let normalized = text.trim().to_ascii_lowercase();
    let normalized = normalized.strip_prefix("page_").unwrap_or(&normalized);
    let normalized = normalized.replace('-', "_").replace(' ', "");
    if let Ok(number) = normalized.parse::<u32>() {
        return Ok(number);
    }
    let mut flags = 0u32;
    for part in normalized.split(['+', '|', ',']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        flags |= match part.replace('_', "").as_str() {
            "noaccess" | "none" | "n" => PAGE_NOACCESS,
            "r" | "ro" | "read" | "readonly" => PAGE_READONLY,
            "rw" | "readwrite" => PAGE_READWRITE,
            "wc" | "writecopy" | "copy" => PAGE_WRITECOPY,
            "x" | "ex" | "exec" | "execute" => PAGE_EXECUTE,
            "rx" | "xr" | "exread" | "executeread" => PAGE_EXECUTE_READ,
            "rwx" | "xrw" | "exreadwrite" | "executereadwrite" | "xrwx" => PAGE_EXECUTE_READWRITE,
            "xwc" | "executewritecopy" | "exwritecopy" => PAGE_EXECUTE_WRITECOPY,
            "guard" => PAGE_GUARD,
            "nocache" => PAGE_NOCACHE,
            "writecombine" | "writecombined" => PAGE_WRITECOMBINE,
            other => return Err(format!("Unknown memory protection '{}'.", other)),
        };
    }
    if flags == 0 {
        return Err("Memory protection name cannot be empty.".into());
    }
    Ok(flags)
}

/// Parses a process-access specification. Accepts an access bitmask or a
/// friendly name: `"all"`, `"inject"`, `"read"`, `"write"`, `"query"`,
/// `"limited"`, `"terminate"`, `"suspend_resume"`, `"synchronize"`, or
/// combinations joined with `|`, `+`, or `,`.
pub fn parse_process_access(value: &crate::value::Value) -> Result<u32, String> {
    use crate::value::Value;
    match value {
        Value::Int(number) => u32::try_from(*number)
            .map_err(|_| "Process access value must be a 32-bit unsigned integer.".into()),
        Value::String(text) => parse_process_access_text(text),
        other => Err(format!(
            "Expected a process access name or integer, received {}.",
            other.type_name()
        )),
    }
}

pub fn parse_process_access_text(text: &str) -> Result<u32, String> {
    let normalized = text.trim().to_ascii_lowercase();
    if let Ok(number) = normalized.parse::<u32>() {
        return Ok(number);
    }
    let mut flags = 0u32;
    for part in normalized.split(['|', '+', ',', ' ']) {
        let part = part.trim().replace('-', "_");
        if part.is_empty() {
            continue;
        }
        flags |= match part.as_str() {
            "all" | "full" | "all_access" => PROCESS_ALL_ACCESS,
            "inject" => {
                PROCESS_CREATE_THREAD
                    | PROCESS_VM_OPERATION
                    | PROCESS_VM_WRITE
                    | PROCESS_VM_READ
                    | PROCESS_QUERY_INFORMATION
            }
            "read" | "read_memory" => PROCESS_VM_READ | PROCESS_QUERY_INFORMATION,
            "write" | "write_memory" => {
                PROCESS_VM_READ
                    | PROCESS_VM_WRITE
                    | PROCESS_VM_OPERATION
                    | PROCESS_QUERY_INFORMATION
            }
            "operate" | "operation" | "vm_operation" => PROCESS_VM_OPERATION,
            "vm_read" => PROCESS_VM_READ,
            "vm_write" => PROCESS_VM_WRITE,
            "query" | "query_information" => PROCESS_QUERY_INFORMATION,
            "limited" | "query_limited" => PROCESS_QUERY_LIMITED_INFORMATION,
            "terminate" => PROCESS_TERMINATE,
            "create_thread" => PROCESS_CREATE_THREAD,
            "suspend_resume" => PROCESS_SUSPEND_RESUME,
            "synchronize" | "sync" => SYNCHRONIZE,
            "set_information" => PROCESS_SET_INFORMATION,
            "dup_handle" | "duplicate" => PROCESS_DUP_HANDLE,
            "create_process" => PROCESS_CREATE_PROCESS,
            "set_sessionid" => PROCESS_SET_SESSIONID,
            "set_quota" => PROCESS_SET_QUOTA,
            other => return Err(format!("Unknown process access right '{}'.", other)),
        };
    }
    if flags == 0 {
        return Err("Process access name cannot be empty.".into());
    }
    Ok(flags)
}

pub fn parse_thread_access(value: &crate::value::Value) -> Result<u32, String> {
    use crate::value::Value;
    match value {
        Value::Int(number) => u32::try_from(*number)
            .map_err(|_| "Thread access value must be a 32-bit unsigned integer.".into()),
        Value::String(text) => {
            let normalized = text.trim().to_ascii_lowercase();
            if let Ok(number) = normalized.parse::<u32>() {
                return Ok(number);
            }
            let mut flags = 0u32;
            for part in normalized.split(['|', '+', ',', ' ']) {
                let part = part.trim().replace('-', "_");
                if part.is_empty() {
                    continue;
                }
                flags |= match part.as_str() {
                    "all" | "full" => THREAD_ALL_ACCESS,
                    "terminate" => THREAD_TERMINATE,
                    "suspend_resume" | "suspend" | "resume" => THREAD_SUSPEND_RESUME,
                    "get_context" | "context" => THREAD_GET_CONTEXT,
                    "set_context" => THREAD_SET_CONTEXT,
                    "set_information" | "priority" => THREAD_SET_INFORMATION,
                    "query" | "query_information" => THREAD_QUERY_INFORMATION,
                    "set_thread_token" => THREAD_SET_THREAD_TOKEN,
                    "impersonate" => THREAD_IMPERSONATE,
                    "direct_impersonation" => THREAD_DIRECT_IMPERSONATION,
                    "synchronize" | "sync" => SYNCHRONIZE,
                    other => return Err(format!("Unknown thread access right '{}'.", other)),
                };
            }
            if flags == 0 {
                return Err("Thread access name cannot be empty.".into());
            }
            Ok(flags)
        }
        other => Err(format!(
            "Expected a thread access name or integer, received {}.",
            other.type_name()
        )),
    }
}

pub fn architecture_name(machine: u16) -> Result<String, String> {
    match machine {
        0x014c => Ok("x86".into()),
        0x01c0 | 0x01c2 | 0x01c4 => Ok("ARM".into()),
        0x8664 => Ok("x86_64".into()),
        0xaa64 | 0xa641 => Ok("ARM64".into()),
        value => Err(format!(
            "Unknown Windows machine architecture 0x{value:04x}."
        )),
    }
}

pub fn protection_strings(protect: u32) -> (bool, bool, bool) {
    let base = protect & 0xFF;
    let guarded = protect & PAGE_GUARD != 0;
    let readable = !guarded
        && matches!(
            base,
            PAGE_READONLY
                | PAGE_READWRITE
                | PAGE_WRITECOPY
                | PAGE_EXECUTE_READ
                | PAGE_EXECUTE_READWRITE
                | PAGE_EXECUTE_WRITECOPY
        );
    let writable = !guarded
        && matches!(
            base,
            PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY
        );
    let executable = !guarded
        && matches!(
            base,
            PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY
        );
    (readable, writable, executable)
}

pub fn protection_name(protect: u32) -> String {
    let mut name = match protect & 0xFF {
        PAGE_NOACCESS => "noaccess",
        PAGE_READONLY => "readonly",
        PAGE_READWRITE => "readwrite",
        PAGE_WRITECOPY => "writecopy",
        PAGE_EXECUTE => "execute",
        PAGE_EXECUTE_READ => "execute_read",
        PAGE_EXECUTE_READWRITE => "execute_readwrite",
        PAGE_EXECUTE_WRITECOPY => "execute_writecopy",
        _ => "unknown",
    }
    .to_string();
    if protect & PAGE_GUARD != 0 {
        name.push_str("+guard");
    }
    if protect & PAGE_NOCACHE != 0 {
        name.push_str("+nocache");
    }
    if protect & PAGE_WRITECOMBINE != 0 {
        name.push_str("+writecombine");
    }
    name
}

pub fn state_name(state: u32) -> &'static str {
    match state {
        MEM_COMMIT => "commit",
        MEM_RESERVE => "reserve",
        MEM_FREE => "free",
        _ => "unknown",
    }
}

pub fn region_type_name(kind: u32) -> &'static str {
    match kind {
        MEM_IMAGE => "image",
        MEM_MAPPED => "mapped",
        MEM_PRIVATE => "private",
        _ => "unknown",
    }
}

/// Reads a NUL-terminated UTF-16 string from an arbitrary process-local
/// pointer. Callers must only pass pointers returned by trusted OS APIs.
pub unsafe fn read_wide_string_pointer(pointer: *const u16, max_units: usize) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut units = Vec::new();
    for index in 0..max_units {
        // SAFETY: caller guarantees the pointer refers to a NUL-terminated wide string.
        let unit = unsafe { *pointer.add(index) };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

pub unsafe fn read_c_string_pointer(pointer: *const u8, max_bytes: usize) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut bytes = Vec::new();
    for index in 0..max_bytes {
        // SAFETY: caller guarantees the pointer refers to a NUL-terminated C string.
        let byte = unsafe { *pointer.add(index) };
        if byte == 0 {
            break;
        }
        bytes.push(byte);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
