//! One log line on what the process and wgpu hold, for finding what runs out before the GPU's device is lost.

/// Private memory of this process in MB (Windows; 0 elsewhere or unknown).
fn private_mb() -> u64 {
    #[cfg(target_os = "windows")]
    {
        /// `PROCESS_MEMORY_COUNTERS_EX`
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            page_faults: u32,
            sizes: [usize; 8],
            private: usize,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
        }
        let mut c = Counters::default();
        let size = std::mem::size_of::<Counters>() as u32;
        c.cb = size;
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, size) } != 0 {
            return (c.private >> 20) as u64;
        }
    }
    0
}

/// [`log`] each time the process's memory has grown by another 500 MB, to find what takes it.
pub fn watch(g: &video::Gpu, what: impl FnOnce() -> String) {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    use std::sync::atomic::Ordering::Relaxed;
    let now = private_mb();
    let last = LAST.load(Relaxed);
    if now >= last + 500 {
        LAST.store(now, Relaxed);
        log(g, &what());
    } else if now + 500 <= last {
        LAST.store(now, Relaxed);
    }
}

pub fn log(g: &video::Gpu, what: &str) {
    let (used, reserved) = g
        .device
        .generate_allocator_report()
        .map_or((0, 0), |r| (r.total_allocated_bytes >> 20, r.total_reserved_bytes >> 20));
    let held = g.instance.generate_report().map_or(String::new(), |r| {
        let h = r.hub_report();
        format!(
            ", {} textures, {} buffers, {} bind groups, {} render pipelines",
            h.textures.num_allocated,
            h.buffers.num_allocated,
            h.bind_groups.num_allocated,
            h.render_pipelines.num_allocated
        )
    });
    eprintln!(
        "x5desk: memory {what}: process {} MB, GPU allocations {used} MB of {reserved} MB reserved{held}",
        private_mb()
    );
}
