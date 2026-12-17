//! M1-2: ModuleInstanceTable initializes each ModuleId at most once.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mora::common::ids::ModuleId;
use mora::runtime::CoreRuntime;
use mora::runtime::vm::{ModuleInstanceTable, init_globals};
use mora::test_support::pipeline;

#[test]
fn module_instance_table_is_idempotent_by_module_id_and_shared_across_clones() {
    let (program, warnings) = pipeline::compile("let x = 1\nx").expect("compile module fixture");
    assert!(warnings.is_empty(), "unexpected type errors: {warnings:?}");
    let template = init_globals(&program);
    let table = ModuleInstanceTable::new();
    let id = ModuleId::new(0x4d31_0001);
    let init_calls = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&init_calls);
    let first = table.get_or_init(id, || {
        calls.fetch_add(1, Ordering::SeqCst);
        template.clone()
    });
    let calls = Arc::clone(&init_calls);
    let second = table.get_or_init(id, || {
        calls.fetch_add(1, Ordering::SeqCst);
        template.clone()
    });
    assert_eq!(init_calls.load(Ordering::SeqCst), 1);
    assert!(Arc::ptr_eq(&first, &second));
    assert!(table.contains(id));
    assert_eq!(table.len(), 1);

    let other = table.get_or_init(ModuleId::new(0x4d31_0002), || init_globals(&program));
    assert!(!Arc::ptr_eq(&first, &other));
    assert_eq!(table.len(), 2);

    let core = CoreRuntime::default();
    let core_clone = core.clone();
    let core_calls = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&core_calls);
    let core_globals = core.module_instances().get_or_init(id, || {
        calls.fetch_add(1, Ordering::SeqCst);
        template.clone()
    });
    let calls = Arc::clone(&core_calls);
    let cloned_globals = core_clone.module_instances().get_or_init(id, || {
        calls.fetch_add(1, Ordering::SeqCst);
        template.clone()
    });
    assert_eq!(core_calls.load(Ordering::SeqCst), 1);
    assert!(Arc::ptr_eq(&core_globals, &cloned_globals));

    let shared = ModuleInstanceTable::new();
    let shared_id = ModuleId::new(0x4d31_0003);
    let thread_calls = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let table = shared.clone();
            let template = template.clone();
            let calls = Arc::clone(&thread_calls);
            std::thread::spawn(move || {
                table.get_or_init(shared_id, || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    template
                })
            })
        })
        .collect();
    let initialized: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().expect("join module init worker"))
        .collect();
    assert_eq!(thread_calls.load(Ordering::SeqCst), 1);
    assert!(
        initialized
            .windows(2)
            .all(|pair| Arc::ptr_eq(&pair[0], &pair[1]))
    );
    assert!(Arc::ptr_eq(&initialized[0], &initialized[1]));
}
