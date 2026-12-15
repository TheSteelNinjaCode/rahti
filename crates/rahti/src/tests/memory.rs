use super::*;
use std::alloc::{GlobalAlloc, Layout, System};

#[test]
fn large_allocations_keep_ids_until_free_or_resize() {
    let allocator = Tracked(System);
    let layout = Layout::from_size_align(100_001, 8).unwrap();
    // SAFETY: nonzero valid layouts, unique live pointers and matching frees.
    unsafe {
        let ptr = allocator.alloc_zeroed(layout);
        assert!(!ptr.is_null());
        let first = sample();
        let id = first["live"][0]["id"].as_u64().unwrap();
        #[cfg(windows)]
        {
            let stack = first["live"][0]["stack"].to_string();
            assert!(stack.contains("src/tests/memory.rs:"), "{stack}");
            assert!(!stack.contains(":\\"));
        }
        assert_eq!(first["live"][0]["bytes"], 100_001);
        assert_eq!(sample()["live"][0]["id"], id);
        assert!(first["live"][0].get("address").is_none());
        let moved = allocator.realloc(ptr, layout, 150_000);
        assert!(!moved.is_null());
        assert_ne!(sample()["live"][0]["id"], id);
        allocator.dealloc(moved, Layout::from_size_align(150_000, 8).unwrap());
        assert_eq!(sample()["live"], serde_json::json!([]));
    }
}
