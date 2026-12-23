use super::Result;
use ort::environment::{Environment, GlobalThreadPoolOptions, ThreadManager};
use std::{path::Path, thread};

pub(crate) fn lower_priority() {
    // Tests wait for their workers, which a busy PC would starve.
    #[cfg(all(windows, not(test)))]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: the pseudo-handle always refers to the calling worker.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
}

struct Workers;
impl ThreadManager for Workers {
    type Thread = thread::JoinHandle<()>;
    fn create(&self, work: impl FnOnce() + Send + 'static) -> ort::Result<Self::Thread> {
        thread::Builder::new()
            .spawn(move || {
                lower_priority();
                work()
            })
            .map_err(|_| ort::Error::new("ONNX thread"))
    }
    fn join(thread: Self::Thread) -> ort::Result<()> {
        thread.join().map_err(|_| ort::Error::new("ONNX thread"))
    }
}

// ort allows only one environment per process. Keep it across validation, jobs and
// model changes, serializing initialization but allowing a failed DLL load to be retried.
pub(crate) fn environment(folder: &Path) -> Result<Environment> {
    let dll = folder.join("onnxruntime.dll");
    if !dll.is_absolute() || !dll.is_file() {
        return Err("missing ONNX runtime".into());
    }
    static CURRENT: std::sync::Mutex<Option<Environment>> = std::sync::Mutex::new(None);
    let mut current = crate::media::lock(&CURRENT);
    if let Some(env) = current.as_ref() {
        return Ok(env.clone());
    }
    let builder = ort::init_from(dll)?;
    let pool = GlobalThreadPoolOptions::default()
        .with_intra_threads(4)?
        .with_inter_threads(1)?
        .with_spin_control(false)?
        .with_thread_manager(Workers)?;
    let env = builder.with_global_thread_pool(pool).build()?;
    *current = Some(env.clone());
    Ok(env)
}
