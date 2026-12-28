use sapphire_core::alloc::{self, CountingAllocator};
use sapphire_gameplay::HookFrame;
use sapphire_script::{HookEnd, Limits, ScriptVm, cook};
#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);
fn main() {
    assert!(alloc::is_installed() && alloc::PER_THREAD_COUNTS);
    println!("{}", env!("M7_VARIANT"));
    for (capacity, warm) in [(0, false), (0, true), (128, false), (128, true)] {
        let vm = ScriptVm::new(Limits::default()).unwrap();
        let expr = if capacity == 0 {
            "{}"
        } else {
            "table.create(128)"
        };
        let source = format!(
            "return {{hook = function(a, b, c) local t = {expr} for i = 1, 32 do t[i] = {{i}} end sapphire.set_board(0, a + b + c + #t) end}}"
        );
        let h = vm
            .load(&cook(&source).unwrap(), "=boundary")
            .unwrap()
            .hook("hook")
            .unwrap()
            .unwrap();
        let mut frame = HookFrame::new(0);
        let (_, count) = alloc::count_in_scope(|| {
            if warm {
                drop(h.clone())
            }
        });
        print!(
            "capacity={capacity} warm={warm} binds={}/{}",
            count.allocations, count.bytes
        );
        for _ in 0..2 {
            let before = alloc::vm_counts();
            let (end, cost) = alloc::count_in_scope(|| vm.fire(&mut frame, &h, (2., 3., 5.)));
            let after = alloc::vm_counts();
            assert_eq!(end, HookEnd::Returned);
            assert_eq!(frame.board[0], 42.);
            assert_eq!(cost.allocations, 0);
            print!(
                " fire={}/{}",
                after.allocations - before.allocations,
                after.bytes - before.bytes
            );
        }
        println!();
    }
}
