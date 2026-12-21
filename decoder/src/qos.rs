//! macOS quality of service. At the default class a busy Mac may run the decoders on efficiency cores, where
//! the analog decoder takes 2.7 times the CPU (82 % of a core against 30 %).

/// Sets this thread's (and its later threads') QoS class from `WVRX_QOS`: interactive (the default),
/// default (leave it to the OS), utility or background.
pub fn from_env() {
    let name = std::env::var("WVRX_QOS").unwrap_or_default();
    let class = match name.as_str() {
        "" | "interactive" => 0x21,
        "utility" => 0x11,
        "background" => 0x09,
        "default" | "0" => return,
        other => {
            eprintln!("qos: unknown WVRX_QOS {other:?}, leaving the default");
            return;
        }
    };
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos: u32, relative_priority: i32) -> i32;
        }
        // SAFETY: a plain libc call on the current thread.
        let r = unsafe { pthread_set_qos_class_self_np(class, 0) };
        if r != 0 {
            eprintln!("qos: pthread_set_qos_class_self_np returned {r}");
        }
    }
    // Windows has no QoS classes; interactive raises the thread's priority so the decoder keeps up while OBS and
    // the rest of a race PC compete for the CPU, and utility or background lower it.
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentThread() -> isize;
            fn SetThreadPriority(thread: isize, priority: i32) -> i32;
        }
        let prio = match class {
            0x21 => 2,  // THREAD_PRIORITY_HIGHEST
            0x11 => -1, // THREAD_PRIORITY_BELOW_NORMAL
            _ => -2,    // THREAD_PRIORITY_LOWEST
        };
        // SAFETY: plain Win32 calls on the current thread's pseudo-handle.
        if unsafe { SetThreadPriority(GetCurrentThread(), prio) } == 0 {
            eprintln!("qos: SetThreadPriority failed");
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = class;
}
