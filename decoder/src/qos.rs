//! macOS quality of service: at the default class a busy Mac runs the decoders on efficiency cores, where the
//! analog decoder takes 2.7 times the CPU (82 % of a core against 30 %) and falls behind.

/// Asks for performance cores for this thread and the threads it starts later.
pub fn interactive() {
    #[cfg(target_os = "macos")]
    {
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos: u32, relative_priority: i32) -> i32;
        }
        // SAFETY: a plain libc call on the current thread.
        let r = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
        if r != 0 {
            eprintln!("qos: pthread_set_qos_class_self_np returned {r}");
        }
    }
}
