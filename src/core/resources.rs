//! Per-window process measurements. A missing sample is distinct from an idle CPU.
use super::events::Wake;
use std::time::{Duration, Instant};

const PERIOD: Duration = Duration::from_millis(setting!(stats.process_refresh_ms));

#[derive(Default, Clone, Copy)]
pub(crate) struct Usage {
    pub(crate) cpu_percent: Option<f64>,
    pub(crate) working_set: Option<usize>,
}

#[derive(Default)]
pub(crate) struct ProcessMonitor {
    last: Option<Instant>,
    cpu_ticks: Option<u64>,
    usage: Usage,
}

impl ProcessMonitor {
    pub(crate) fn poll(&mut self, wake: &Wake) {
        wake.after(self.update(Instant::now(), counters));
    }

    pub(crate) fn usage(&self) -> Usage {
        self.usage
    }

    fn update(&mut self, now: Instant, read: impl FnOnce() -> Counters) -> Duration {
        let elapsed = self.last.map(|last| now.duration_since(last));
        if let Some(elapsed) = elapsed.filter(|d| *d < PERIOD) {
            return PERIOD - elapsed;
        }
        let current = read();
        // FILETIME counts 100 ns units summed across the process's threads.
        self.usage.cpu_percent = current.cpu_ticks.and_then(|ticks| {
            let used = ticks.checked_sub(self.cpu_ticks?)? as f64;
            let capacity = elapsed?.as_secs_f64() * 10_000_000. * f64::from(current.processors);
            (capacity > 0.).then(|| (used * 100. / capacity).min(100.))
        });
        self.usage.working_set = current.working_set;
        self.last = Some(now);
        self.cpu_ticks = current.cpu_ticks;
        PERIOD
    }
}

#[derive(Default)]
struct Counters {
    cpu_ticks: Option<u64>,
    processors: u32,
    working_set: Option<usize>,
}

#[cfg(windows)]
fn counters() -> Counters {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{
                GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes, ALL_PROCESSOR_GROUPS,
            },
        },
    };
    fn ticks(time: FILETIME) -> u64 {
        (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
    }
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: the current-process pseudo handle is borrowed. Each output pointer
    // refers to a distinct, initialized structure that lives through the call.
    unsafe {
        let process = GetCurrentProcess();
        let times = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
        let mem = K32GetProcessMemoryInfo(process, &mut memory, size);
        Counters {
            cpu_ticks: (times != 0).then(|| ticks(kernel) + ticks(user)),
            processors: GetActiveProcessorCount(ALL_PROCESSOR_GROUPS),
            working_set: (mem != 0).then_some(memory.WorkingSetSize),
        }
    }
}

#[cfg(not(windows))]
fn counters() -> Counters {
    Counters::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_uses_real_elapsed_time_and_recovers_from_missing_counters() {
        let start = Instant::now();
        let mut monitor = ProcessMonitor::default();
        let read = |ticks| Counters {
            cpu_ticks: Some(ticks),
            working_set: Some(123),
            processors: 4,
        };
        monitor.update(start, || read(10));
        assert_eq!(monitor.usage().cpu_percent, None);
        assert_eq!(monitor.usage().working_set, Some(123));
        assert_eq!(
            monitor.update(start + PERIOD / 2, || panic!("sampled too soon")),
            PERIOD / 2
        );
        monitor.update(start + PERIOD * 2, || read(20_000_010));
        assert_eq!(monitor.usage().cpu_percent, Some(25.));
        monitor.update(start + PERIOD * 3, Counters::default);
        assert_eq!(monitor.usage().cpu_percent, None);
        assert_eq!(monitor.usage().working_set, None);
        monitor.update(start + PERIOD * 4, || read(20));
        assert_eq!(monitor.usage().cpu_percent, None);
        monitor.update(start + PERIOD * 5, || read(20));
        assert_eq!(monitor.usage().cpu_percent, Some(0.));
    }

    #[cfg(windows)]
    #[test]
    fn can_read_the_current_windows_process() {
        let sample = counters();
        assert!(sample.cpu_ticks.is_some());
        assert!(sample.processors > 0);
        assert!(sample.working_set.is_some_and(|bytes| bytes > 0));
    }
}
