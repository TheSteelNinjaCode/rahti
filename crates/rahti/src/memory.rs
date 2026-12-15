//! Opt-in development allocation sampling. Never allocate from the allocator.
#[cfg(debug_assertions)]
mod tracking {
    use std::alloc::{GlobalAlloc, Layout};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    const MIN: usize = 64 * 1024;
    const SLOTS: usize = 256;
    static ENABLED: AtomicBool = AtomicBool::new(false);
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    static MISSED: AtomicUsize = AtomicUsize::new(0);
    #[cfg(windows)]
    const DEPTH: usize = 32;

    #[cfg(windows)]
    fn capture(stack: &[AtomicUsize; DEPTH]) {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn RtlCaptureStackBackTrace(
                skip: u32,
                count: u32,
                frames: *mut *mut std::ffi::c_void,
                hash: *mut u32,
            ) -> u16;
        }
        let mut frames = [std::ptr::null_mut(); DEPTH];
        // SAFETY: fixed stack buffer holds count pointers. Capture only raw
        // return PCs here. Symbol lookup can allocate and must wait for sample().
        unsafe {
            RtlCaptureStackBackTrace(2, DEPTH as u32, frames.as_mut_ptr(), std::ptr::null_mut());
        }
        for (cell, pc) in stack.iter().zip(frames) {
            cell.store(pc.addr(), SeqCst);
        }
    }

    #[cfg(windows)]
    fn source(pc: usize) -> Option<String> {
        let mut site = None;
        backtrace::resolve(pc as *mut _, |symbol| {
            let (Some(path), Some(line)) = (symbol.filename(), symbol.lineno()) else {
                return;
            };
            let path = path.to_string_lossy().replace('\\', "/");
            // Never publish absolute paths, symbol arguments or PCs.
            let relative = path
                .rsplit_once("/src/")
                .map(|(_, s)| s)
                .or_else(|| path.strip_prefix("src/"));
            if let Some(file) = relative.filter(|s| s.len() <= 128 && s.ends_with(".rs")) {
                let name = symbol.name().map(|n| format!("{n:#}")).unwrap_or_default();
                site = Some(format!(
                    "{} (src/{file}:{line})",
                    name.chars().take(80).collect::<String>()
                ));
            }
        });
        site
    }

    struct Slot {
        #[cfg(windows)]
        stack: [AtomicUsize; DEPTH],
        address: AtomicUsize,
        id: AtomicUsize,
        bytes: AtomicUsize,
    }
    static LIVE: [Slot; SLOTS] = [const {
        Slot {
            #[cfg(windows)]
            stack: [const { AtomicUsize::new(0) }; DEPTH],
            address: AtomicUsize::new(0),
            id: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
        }
    }; SLOTS];

    fn add(ptr: *mut u8, bytes: usize) {
        if !ENABLED.load(SeqCst) {
            ENABLED.store(true, SeqCst);
        }
        if bytes < MIN || ptr.is_null() {
            return;
        }
        for slot in &LIVE {
            if slot
                .address
                .compare_exchange(0, ptr.addr(), SeqCst, SeqCst)
                .is_ok()
            {
                #[cfg(windows)]
                capture(&slot.stack);
                slot.bytes.store(bytes, SeqCst);
                // Publish last. No caller has the new pointer until we return.
                slot.id.store(NEXT.fetch_add(1, SeqCst), SeqCst);
                return;
            }
        }
        MISSED.fetch_add(1, SeqCst);
    }
    fn remove(ptr: *mut u8, bytes: usize) {
        if bytes < MIN {
            return;
        }
        for slot in &LIVE {
            if slot.address.load(SeqCst) == ptr.addr() {
                slot.id.store(0, SeqCst);
                slot.address.store(0, SeqCst);
                return;
            }
        }
    }

    /// Wrap the application's global allocator in a development binary.
    pub struct Tracked<A>(pub A);

    // SAFETY: forward every layout and pointer unchanged to the same
    // allocator. The ledger stores integers only and never dereferences
    // tracked addresses. No locks, formatting or heap use on these paths.
    unsafe impl<A: GlobalAlloc> GlobalAlloc for Tracked<A> {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { self.0.alloc(layout) };
            add(ptr, layout.size());
            ptr
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { self.0.alloc_zeroed(layout) };
            add(ptr, layout.size());
            ptr
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            remove(ptr, layout.size());
            unsafe { self.0.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // Forget the address before the underlying allocator can reuse it.
            remove(ptr, layout.size());
            let new = unsafe { self.0.realloc(ptr, layout, new_size) };
            if new.is_null() {
                add(ptr, layout.size());
            } else {
                add(new, new_size);
            }
            new
        }
    }

    pub(super) fn sample() -> serde_json::Value {
        if !ENABLED.load(SeqCst) {
            return serde_json::Value::Null;
        }
        // Read an ID twice to exclude a concurrently recycled slot.
        #[cfg(windows)]
        let mut symbols = std::collections::HashMap::new();
        let live: Vec<_> = LIVE
            .iter()
            .filter_map(|slot| {
                let id = slot.id.load(SeqCst);
                let bytes = slot.bytes.load(SeqCst);
                if id == 0 {
                    return None;
                }
                #[cfg(windows)]
                let pcs = slot.stack.each_ref().map(|pc| pc.load(SeqCst));
                if id != slot.id.load(SeqCst) {
                    return None;
                }
                #[cfg(windows)]
                let stack: Vec<_> = pcs
                    .into_iter()
                    .take_while(|pc| *pc != 0)
                    .filter_map(|pc| symbols.entry(pc).or_insert_with(|| source(pc)).clone())
                    .filter(|s| {
                        !s.starts_with("alloc::")
                            && !s.starts_with("core::")
                            && !s.starts_with("std::")
                    })
                    .take(8)
                    .collect();
                #[cfg(not(windows))]
                let stack = serde_json::Value::Null;
                Some(serde_json::json!({"id":id,"bytes":bytes,"stack":stack}))
            })
            .collect();
        serde_json::json!({"minimumBytes":MIN,"capacity":SLOTS,"missed":MISSED.load(SeqCst),"live":live})
    }
}
#[cfg(debug_assertions)]
pub use tracking::Tracked;

pub(crate) fn sample() -> serde_json::Value {
    #[cfg(debug_assertions)]
    {
        tracking::sample()
    }
    #[cfg(not(debug_assertions))]
    {
        serde_json::Value::Null
    }
}

#[cfg(all(test, debug_assertions))]
#[path = "tests/memory.rs"]
mod tests;
