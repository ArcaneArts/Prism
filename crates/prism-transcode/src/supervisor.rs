use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;

use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::sync::oneshot;

const SUPERVISE: &str = "--prism-supervise-hls";
static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();

pub fn init_hls_supervisor() {
    if std::env::args_os().nth(1).as_deref() == Some(OsStr::new(SUPERVISE)) {
        std::process::exit(supervise());
    }
    match std::env::current_exe() {
        Ok(path) => {
            let _ = EXECUTABLE.set(path);
        }
        Err(error) => eprintln!("HLS crash supervision unavailable: {error}"),
    }
}

pub(super) async fn spawn(mut encoder: Command, output: &Path) -> io::Result<Child> {
    let (mut command, request) = if let Some(executable) = EXECUTABLE.get() {
        let args = encoder.as_std().get_args().collect::<Vec<_>>();
        let mut helper = Command::new(executable);
        helper.arg(SUPERVISE).stdin(Stdio::piped());
        #[cfg(unix)]
        helper.process_group(0);
        (helper, Some(serde_json::to_vec(&args)?))
    } else {
        encoder.stdin(Stdio::null()).kill_on_drop(true);
        (encoder, None)
    };
    let mut child = command
        .current_dir(output)
        .env_remove("FFREPORT")
        .env_remove("http_proxy")
        .env_remove("HTTP_PROXY")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(request) = request {
        let connection = child.stdin.as_mut().expect("piped supervisor stdin");
        if let Err(error) = connection.write_all(&request).await {
            let _ = child.wait().await;
            return Err(error);
        }
    }
    Ok(child)
}

#[tokio::main(flavor = "current_thread")]
async fn supervise() -> i32 {
    let Ok(args) = Vec::<OsString>::deserialize(&mut serde_json::Deserializer::from_reader(
        io::stdin().lock().take(1024 * 1024),
    )) else {
        return 1;
    };
    let (worker, disconnected) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = io::stdin().read_exact(&mut [0]);
        drop(worker);
    });
    let Ok(mut command) = crate::ffmpeg::executable() else {
        eprintln!("Cannot start FFmpeg");
        return 1;
    };
    let mut encoder = match command
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            eprintln!("Cannot start FFmpeg");
            return 1;
        }
    };
    tokio::select! {
        status = encoder.wait() => status.ok().and_then(|status| status.code()).unwrap_or(1),
        _ = disconnected => {
            let _ = encoder.kill().await;
            1
        }
    }
}
