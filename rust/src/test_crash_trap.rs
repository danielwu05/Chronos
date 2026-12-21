#![cfg(all(test, windows))]

use core::ffi::c_void;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};

type Handle = *mut c_void;
type GetThreadDescriptionFn = unsafe extern "system" fn(Handle, *mut *mut u16) -> i32;

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const STD_ERROR_HANDLE: u32 = -12i32 as u32;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const OPEN_ALWAYS: u32 = 4;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const FILE_END: u32 = 2;

const EXCEPTION_ACCESS_VIOLATION: u32 = 0xC000_0005;
const EXCEPTION_STACK_OVERFLOW: u32 = 0xC000_00FD;
const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

#[repr(C)]
struct ExceptionPointers {
    exception_record: *mut ExceptionRecord,
    context_record: *mut c_void,
}

#[repr(C)]
struct ExceptionRecord {
    exception_code: u32,
    exception_flags: u32,
    exception_record: *mut ExceptionRecord,
    exception_address: *mut c_void,
    number_parameters: u32,
    exception_information: [usize; 15],
}

#[link(name = "kernel32")]
extern "system" {
    fn AddVectoredExceptionHandler(
        first: u32,
        handler: Option<unsafe extern "system" fn(*mut ExceptionPointers) -> i32>,
    ) -> *mut c_void;

    fn SetUnhandledExceptionFilter(
        filter: Option<unsafe extern "system" fn(*mut ExceptionPointers) -> i32>,
    ) -> *const c_void;

    fn GetCurrentThread() -> Handle;
    fn GetCurrentThreadId() -> u32;
    fn GetStdHandle(n_std_handle: u32) -> Handle;

    fn GetEnvironmentVariableW(
        lp_name: *const u16,
        lp_buffer: *mut u16,
        n_size: u32,
    ) -> u32;

    fn GetTempPathW(n_buffer_length: u32, lp_buffer: *mut u16) -> u32;

    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *const c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: Handle,
    ) -> Handle;

    fn SetFilePointerEx(
        h_file: Handle,
        li_distance_to_move: i64,
        lp_new_file_pointer: *mut i64,
        dw_move_method: u32,
    ) -> i32;

    fn WriteFile(
        h_file: Handle,
        lp_buffer: *const u8,
        n_number_of_bytes_to_write: u32,
        lp_number_of_bytes_written: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;

    fn FlushFileBuffers(h_file: Handle) -> i32;
    fn CloseHandle(h_object: Handle) -> i32;
    fn GetModuleHandleA(lp_module_name: *const u8) -> Handle;
    fn GetProcAddress(h_module: Handle, lp_proc_name: *const u8) -> *const c_void;
    fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
}

static GET_THREAD_DESCRIPTION: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static ACTIVE_TID: AtomicU32 = AtomicU32::new(0);
static LAST_REPORTED_TID: AtomicU32 = AtomicU32::new(0);
static LAST_REPORTED_CODE: AtomicU32 = AtomicU32::new(0);
static LAST_REPORTED_ADDR: AtomicUsize = AtomicUsize::new(0);

/// Registers the test crash trap during CRT startup before any test thread starts.
#[used]
#[link_section = ".CRT$XCU"]
static INIT_CRASH_TRAP: unsafe extern "C" fn() = init_crash_trap;

unsafe extern "C" fn init_crash_trap() {
    let mut proc = core::ptr::null();
    let k32 = GetModuleHandleA(b"kernel32.dll\0".as_ptr());
    if !k32.is_null() {
        proc = GetProcAddress(k32, b"GetThreadDescription\0".as_ptr());
    }
    if proc.is_null() {
        let kb = GetModuleHandleA(b"KernelBase.dll\0".as_ptr());
        if !kb.is_null() {
            proc = GetProcAddress(kb, b"GetThreadDescription\0".as_ptr());
        }
    }
    GET_THREAD_DESCRIPTION.store(proc as *mut c_void, Ordering::Release);

    AddVectoredExceptionHandler(1, Some(veh_handler));
    SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
}

struct StackBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackBuf<N> {
    const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl<const N: usize> core::fmt::Write for StackBuf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let avail = N.saturating_sub(self.len);
        let mut n = s.len().min(avail);
        while n > 0 && !s.is_char_boundary(n) {
            n -= 1;
        }
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

struct ActiveGuard(bool);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if self.0 {
            ACTIVE_TID.store(0, Ordering::Release);
        }
    }
}

unsafe extern "system" fn veh_handler(exception_info: *mut ExceptionPointers) -> i32 {
    report_exception(exception_info, false);
    EXCEPTION_CONTINUE_SEARCH
}

unsafe extern "system" fn unhandled_exception_filter(
    exception_info: *mut ExceptionPointers,
) -> i32 {
    report_exception(exception_info, true);
    EXCEPTION_CONTINUE_SEARCH
}

unsafe fn report_exception(exception_info: *mut ExceptionPointers, is_fallback_filter: bool) {
    if exception_info.is_null() {
        return;
    }
    let rec = (*exception_info).exception_record;
    if rec.is_null() {
        return;
    }

    let code = (*rec).exception_code;
    if code != EXCEPTION_ACCESS_VIOLATION && code != EXCEPTION_STACK_OVERFLOW {
        return;
    }

    let tid = GetCurrentThreadId();
    let fault_addr = (*rec).exception_address as usize;

    if is_fallback_filter
        && LAST_REPORTED_TID.load(Ordering::Acquire) == tid
        && LAST_REPORTED_CODE.load(Ordering::Acquire) == code
        && LAST_REPORTED_ADDR.load(Ordering::Acquire) == fault_addr
    {
        return;
    }

    // Prevent infinite recursion if a query inside the handler faults on the same thread.
    if ACTIVE_TID.load(Ordering::Acquire) == tid {
        return;
    }

    let mut acquired = false;
    for _ in 0..500_000 {
        if ACTIVE_TID
            .compare_exchange(0, tid, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            acquired = true;
            break;
        }
        if ACTIVE_TID.load(Ordering::Acquire) == tid {
            return;
        }
        core::hint::spin_loop();
    }
    let _guard = ActiveGuard(acquired);

    LAST_REPORTED_TID.store(tid, Ordering::Release);
    LAST_REPORTED_CODE.store(code, Ordering::Release);
    LAST_REPORTED_ADDR.store(fault_addr, Ordering::Release);

    let (access_op, access_addr) =
        if code == EXCEPTION_ACCESS_VIOLATION && (*rec).number_parameters >= 2 {
            (
                Some((*rec).exception_information[0]),
                Some((*rec).exception_information[1]),
            )
        } else {
            (None, None)
        };

    let stderr = GetStdHandle(STD_ERROR_HANDLE);
    let log_file = open_crash_log_file();

    // Phase 1: strictly allocation-free header written & flushed before any API/heap call.
    let mut header = StackBuf::<1024>::new();
    format_crash_header(&mut header, code, tid, fault_addr, access_op, access_addr);
    write_both(stderr, log_file, header.as_bytes());
    flush_handle(log_file);

    // Phase 2: thread name (uses GetThreadDescription via LocalAlloc, then TLS fallback).
    let mut thread_line = StackBuf::<600>::new();
    let _ = thread_line.write_str("thread: ");
    if !write_win32_thread_description(&mut thread_line) {
        write_rust_thread_name_fallback(&mut thread_line);
    }
    let _ = thread_line.write_str("\n");
    write_both(stderr, log_file, thread_line.as_bytes());
    flush_handle(log_file);

    // Phase 3: backtrace (allocates; skipped on stack overflow to avoid nested overflow).
    if code == EXCEPTION_STACK_OVERFLOW {
        write_both(
            stderr,
            log_file,
            b"backtrace: <skipped on EXCEPTION_STACK_OVERFLOW>\n",
        );
    } else {
        write_both(stderr, log_file, b"backtrace:\n");
        let bt = std::panic::catch_unwind(|| {
            std::backtrace::Backtrace::force_capture().to_string()
        });
        match bt {
            Ok(text) => write_both(stderr, log_file, text.as_bytes()),
            Err(_) => write_both(stderr, log_file, b"<backtrace panicked>\n"),
        }
    }

    write_both(stderr, log_file, b"\n=== END CHRONOS TEST CRASH TRAP ===\n");
    flush_handle(log_file);
    if !log_file.is_null() && log_file != INVALID_HANDLE_VALUE {
        CloseHandle(log_file);
    }
}

fn format_crash_header(
    out: &mut impl core::fmt::Write,
    code: u32,
    tid: u32,
    fault_addr: usize,
    access_op: Option<usize>,
    access_addr: Option<usize>,
) {
    let code_name = match code {
        EXCEPTION_ACCESS_VIOLATION => "EXCEPTION_ACCESS_VIOLATION",
        EXCEPTION_STACK_OVERFLOW => "EXCEPTION_STACK_OVERFLOW",
        _ => "UNKNOWN",
    };
    let _ = writeln!(out, "\n=== CHRONOS TEST CRASH TRAP ===");
    let _ = writeln!(out, "code: 0x{code:08X} ({code_name})");
    let _ = writeln!(out, "tid: {tid}");
    let _ = writeln!(out, "address: 0x{fault_addr:016X}");
    if let (Some(op), Some(target)) = (access_op, access_addr) {
        let op_name = match op {
            0 => "read",
            1 => "write",
            8 => "dep",
            _ => "other",
        };
        let _ = writeln!(out, "access: {op_name} 0x{target:016X}");
    }
}

unsafe fn write_win32_thread_description<const N: usize>(out: &mut StackBuf<N>) -> bool {
    let raw = GET_THREAD_DESCRIPTION.load(Ordering::Acquire);
    if raw.is_null() {
        return false;
    }
    let get_desc: GetThreadDescriptionFn = core::mem::transmute(raw);
    let mut ptr: *mut u16 = core::ptr::null_mut();
    let hr = get_desc(GetCurrentThread(), &mut ptr);
    if hr < 0 || ptr.is_null() {
        return false;
    }

    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    let slice = core::slice::from_raw_parts(ptr, len);
    let wrote_any = len > 0;
    for ch in core::char::decode_utf16(slice.iter().copied()) {
        let _ = out.write_char(ch.unwrap_or('\u{FFFD}'));
    }
    LocalFree(ptr as *mut c_void);
    wrote_any
}

fn write_rust_thread_name_fallback<const N: usize>(out: &mut StackBuf<N>) {
    let start_len = out.len;
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(name) = std::thread::current().name() {
            let _ = out.write_str(name);
        }
    }));
    if res.is_err() || out.len == start_len {
        out.len = start_len;
        let _ = out.write_str("<unknown>");
    }
}

unsafe fn open_crash_log_file() -> Handle {
    let mut path_buf = [0u16; 512];
    let ok = build_crash_log_path_utf16(&mut path_buf, |buf| {
        const TEMP_NAME: [u16; 5] = [b'T' as u16, b'E' as u16, b'M' as u16, b'P' as u16, 0];
        let n = GetEnvironmentVariableW(TEMP_NAME.as_ptr(), buf.as_mut_ptr(), buf.len() as u32);
        if n > 0 && (n as usize) < buf.len() {
            return Some(n as usize);
        }
        let n = GetTempPathW(buf.len() as u32, buf.as_mut_ptr());
        if n > 0 && (n as usize) < buf.len() {
            return Some(n as usize);
        }
        None
    });
    if !ok {
        return INVALID_HANDLE_VALUE;
    }

    let handle = CreateFileW(
        path_buf.as_ptr(),
        GENERIC_WRITE,
        FILE_SHARE_ALL,
        core::ptr::null(),
        OPEN_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        core::ptr::null_mut(),
    );
    if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
        let _ = SetFilePointerEx(handle, 0, core::ptr::null_mut(), FILE_END);
    }
    handle
}

fn build_crash_log_path_utf16(
    out: &mut [u16; 512],
    read_temp_dir: impl FnOnce(&mut [u16]) -> Option<usize>,
) -> bool {
    const SUFFIX: &[u8] = b"\\chronos_test_crash.txt\0";
    let max_dir = out.len().saturating_sub(SUFFIX.len());
    if max_dir == 0 {
        return false;
    }

    let mut dir_len = match read_temp_dir(&mut out[..max_dir]) {
        Some(n) if n <= max_dir => n,
        _ => {
            out[0] = b'.' as u16;
            1
        }
    };

    while dir_len > 0 && (out[dir_len - 1] == b'\\' as u16 || out[dir_len - 1] == b'/' as u16) {
        dir_len -= 1;
    }
    if dir_len == 0 {
        out[0] = b'.' as u16;
        dir_len = 1;
    }

    for (i, &b) in SUFFIX.iter().enumerate() {
        out[dir_len + i] = b as u16;
    }
    true
}

unsafe fn write_both(stderr: Handle, file: Handle, data: &[u8]) {
    write_all(stderr, data);
    write_all(file, data);
}

unsafe fn write_all(handle: Handle, data: &[u8]) {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE || data.is_empty() {
        return;
    }
    let mut offset = 0usize;
    while offset < data.len() {
        let chunk = (data.len() - offset).min(u32::MAX as usize) as u32;
        let mut written: u32 = 0;
        let ok = WriteFile(
            handle,
            data.as_ptr().add(offset),
            chunk,
            &mut written,
            core::ptr::null_mut(),
        );
        if ok == 0 || written == 0 {
            break;
        }
        offset += written as usize;
    }
}

unsafe fn flush_handle(handle: Handle) {
    if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
        FlushFileBuffers(handle);
    }
}

#[test]
fn crash_trap_formats_header_and_path() {
    let mut buf = StackBuf::<512>::new();
    format_crash_header(
        &mut buf,
        EXCEPTION_ACCESS_VIOLATION,
        42,
        0x1234_5678,
        Some(1),
        Some(0x1000),
    );
    let text = core::str::from_utf8(buf.as_bytes()).expect("valid utf8");
    assert!(text.contains("0xC0000005 (EXCEPTION_ACCESS_VIOLATION)"));
    assert!(text.contains("tid: 42"));
    assert!(text.contains("address: 0x0000000012345678"));
    assert!(text.contains("access: write 0x0000000000001000"));

    let mut path = [0u16; 512];
    assert!(build_crash_log_path_utf16(&mut path, |dst| {
        let sample = b"C:\\Temp\\";
        for (i, &b) in sample.iter().enumerate() {
            dst[i] = b as u16;
        }
        Some(sample.len())
    }));
    let nul = path.iter().position(|&c| c == 0).unwrap();
    let decoded = String::from_utf16(&path[..nul]).unwrap();
    assert_eq!(decoded, "C:\\Temp\\chronos_test_crash.txt");
}

#[test]
#[ignore = "Diagnostic test: intentionally triggers 0xC0000005 to verify crash trap output"]
fn crash_trap_reports_thread_name() {
    // Non-null, page-aligned unmapped address avoids Rust's debug `ub_checks` null panic
    // so the CPU raises a genuine hardware STATUS_ACCESS_VIOLATION (0xC0000005).
    unsafe {
        let ptr = std::hint::black_box(0x1000usize as *mut u8);
        ptr.write_volatile(1);
    }
}
