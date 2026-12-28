            if let Some(function) = slot.as_ref() {
                let before = alloc::vm_counts();
                let (_, cost) = alloc::count_in_scope(|| drop(function.clone()));
                assert_eq!(alloc::vm_counts(), before);
                println!(
                    "bind {name} hook={hook} allocations={} bytes={}",
                    cost.allocations, cost.bytes
                );
            }
