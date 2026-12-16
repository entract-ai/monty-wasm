//! A core wasm32-wasip1 module around Monty's protocol worker.
//!
//! The host writes one framed `ClientRequest` into memory from `monty_alloc`,
//! calls `monty_dispatch`, and reads back that turn's framed `WorkerEvent`s.
#![allow(unsafe_code)]

use std::{cell::RefCell, collections::hash_map::RandomState, time::Instant};

use monty_proto::worker::{HandleOutcome, Worker, dispatch_frame};
use monty_types::memory_limit_with_headroom;

/// The hard limit as a multiple of the interpreter's limit. A dump is charged
/// to the hard limit only and was measured at 5 to 6.5 times the session's
/// size, so a smaller multiple aborts the worker on a session the interpreter
/// allowed.
const DUMP_MEMORY_FACTOR: usize = 7;

#[global_allocator]
static ALLOC: monty_alloc::LimitedAllocator = monty_alloc::LimitedAllocator;

thread_local! {
    static WORKER: RefCell<Worker> = RefCell::new(new_worker());
}

fn new_worker() -> Worker {
    let _ = Instant::now();
    let _ = RandomState::new();
    Worker::default()
}

#[unsafe(no_mangle)]
pub extern "C" fn monty_alloc(len: u32) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len as usize);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// # Safety
/// `ptr` and `cap` must come from `monty_alloc` or a `monty_dispatch` result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn monty_free(ptr: *mut u8, cap: u32) {
    drop(unsafe { Vec::from_raw_parts(ptr, 0, cap as usize) });
}

/// Returns `(ptr << 32) | len` of the event frames; bit 31 of len is unused.
/// The high bit of the result is never set; a shut-down worker is reported by
/// `monty_status`.
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `monty_alloc`, which this call frees.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn monty_dispatch(ptr: *mut u8, len: u32) -> u64 {
    let request = unsafe { Vec::from_raw_parts(ptr, len as usize, len as usize) };
    let (events, outcome) = WORKER.with_borrow_mut(|worker| {
        let result = dispatch_frame(worker, &request);
        let budget = worker.session_budget();
        let with_dump = budget.max_memory.map(|bytes| bytes.saturating_mul(DUMP_MEMORY_FACTOR));
        let _ = monty_alloc::set_hard_limit(memory_limit_with_headroom(with_dump, budget.type_check));
        result
    });
    drop(request);
    STATUS.set(match outcome {
        HandleOutcome::Continue => 0,
        HandleOutcome::Shutdown => 1,
        HandleOutcome::Fatal => 2,
    });
    let mut events = events.into_boxed_slice();
    let out_len = events.len();
    let out_ptr = events.as_mut_ptr();
    std::mem::forget(events);
    ((out_ptr as u64) << 32) | out_len as u64
}

thread_local! {
    static STATUS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// 0 = keep serving, 1 = shut down, 2 = fatal.
#[unsafe(no_mangle)]
pub extern "C" fn monty_status() -> u32 {
    STATUS.get()
}

thread_local! {
    static CHECKER: RefCell<Option<monty_type_checking::TypeChecker>> = const { RefCell::new(None) };
}

/// Type checks a snippet without a session, so one instance can check for
/// many sessions. The request is `stubs_len: u32 LE, prelude_len: u32 LE,
/// stubs, prelude, code`. The reply starts with `O` (clean), `D` (diagnostics
/// follow) or `E` (checker failure follows); see `monty_dispatch` for the
/// return encoding.
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `monty_alloc`, which this call frees.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn monty_typecheck(ptr: *mut u8, len: u32) -> u64 {
    let request = unsafe { Vec::from_raw_parts(ptr, len as usize, len as usize) };
    let reply = typecheck(&request);
    drop(request);
    let mut reply = reply.into_bytes().into_boxed_slice();
    let out_len = reply.len();
    let out_ptr = reply.as_mut_ptr();
    std::mem::forget(reply);
    ((out_ptr as u64) << 32) | out_len as u64
}

fn typecheck(request: &[u8]) -> String {
    let field = |at: usize| request.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let (Some(stubs_len), Some(prelude_len)) = (field(0), field(4)) else {
        return "Etruncated request".to_owned();
    };
    let body = &request[8..];
    let (Some(stubs), Some(prelude), Some(code)) = (
        body.get(..stubs_len).and_then(|b| std::str::from_utf8(b).ok()),
        body.get(stubs_len..stubs_len + prelude_len).and_then(|b| std::str::from_utf8(b).ok()),
        body.get(stubs_len + prelude_len..).and_then(|b| std::str::from_utf8(b).ok()),
    ) else {
        return "Emalformed request".to_owned();
    };
    let stubs_file = monty_type_checking::SourceFile::new(stubs, "repl_type_stubs.pyi");
    let context = monty_type_checking::TypeCheckContext {
        stubs: (!stubs.is_empty()).then_some(&stubs_file),
        module_stubs: &[],
        prelude,
    };
    CHECKER.with_borrow_mut(|checker| {
        let checker = checker.get_or_insert_with(Default::default);
        let source = monty_type_checking::SourceFile::new(code, "repl");
        match checker.run_with(&source, &context, monty_types::TypeCheckingConfig::default()) {
            Ok(None) => "O".to_owned(),
            Ok(Some(diagnostics)) => format!("D{diagnostics}"),
            Err(err) => format!("E{err}"),
        }
    })
}
