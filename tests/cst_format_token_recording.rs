//! Structural guard for opt-in token recording.
//!
//! `format_cst` is the CLI/LSP/range-format path and must render text only.
//! `format_cst_with_tokens` is the testable token-aware entry point that also
//! records `(kind, text, start, end)` for every rendered token. This binary
//! owns a counting global allocator, so it holds exactly one test and no other
//! thread can pollute the measurements.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use mora::syntax::format::{format_cst, format_cst_with_tokens};
use mora::syntax::parse_green_v2;

struct CountingAllocator;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

fn measure<T>(render: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let value = render();
    (value, ALLOCATIONS.load(Ordering::Relaxed) - before)
}

#[test]
fn default_format_path_does_not_build_token_records() {
    // The recording contract is a formatter property, so the tree is built
    // through the v2 CST entry point; the source carries no comments, so it
    // projects identically under any trivia classification.
    let source: String = (0..200)
        .map(|index| format!("let value{index} = {index} + 1\n"))
        .collect();
    let root = parse_green_v2(&source);

    let (plain, plain_allocations) = measure(|| format_cst(&root));
    let (recorded, recorded_allocations) = measure(|| format_cst_with_tokens(&root));

    assert_eq!(plain, recorded.text, "opt-in recording changed the text");
    assert!(
        recorded.tokens.len() > 1_000,
        "fixture must render enough tokens to dominate allocation noise: {}",
        recorded.tokens.len()
    );
    assert!(
        recorded_allocations >= plain_allocations + recorded.tokens.len(),
        "token-aware rendering must allocate at least one record per token: \
         plain={plain_allocations}, recorded={recorded_allocations}, tokens={}",
        recorded.tokens.len()
    );
    assert!(
        plain_allocations < recorded.tokens.len(),
        "format_cst must not build per-token records: plain={plain_allocations}, \
         tokens={}",
        recorded.tokens.len()
    );
}
