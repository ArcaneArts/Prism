//! Run the worker's media tools without changing PATH for other processes.
//! HLS may run in a supervisor with a private scratch directory as its cwd.

use std::env;
use std::path::Path;
use std::process::Command;

use crate::{PrismError, Result};

pub fn ffmpeg() -> Result<Command> {
    command("ffmpeg")
}

pub fn ffprobe() -> Result<Command> {
    command("ffprobe")
}

fn command(name: &str) -> Result<Command> {
    let configured = env::var_os("PRISM_MEDIA_TOOLS_DIR");
    if let Some(dir) = configured.as_deref().filter(|dir| !dir.is_empty()) {
        let dir = Path::new(dir);
        if !dir.is_absolute() {
            return Err(PrismError::Media(
                "PRISM_MEDIA_TOOLS_DIR must be an absolute path".into(),
            ));
        }
        // A configured location is authoritative, even if an executable is missing.
        return Ok(Command::new(
            dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)),
        ));
    }

    let executable = env::current_exe().ok();
    let path = env::var_os("PATH").unwrap_or_default();
    let mut dirs = Vec::new();
    if let Some(dir) = executable.as_deref().and_then(Path::parent) {
        dirs.push(dir.join("prism-tools"));
        if let Some(contents) = dir
            .parent()
            .filter(|p| p.ends_with("Contents") && dir.ends_with("MacOS"))
        {
            dirs.push(contents.join("Resources/prism-tools"));
        }
    }
    // Do not search scratch or the launching directory via relative or empty PATH entries.
    dirs.extend(env::split_paths(&path).filter(|p| p.is_absolute()));
    let mut cmd = Command::new(name);
    let path = env::join_paths(dirs).map_err(|_| {
        PrismError::Media("cannot build media tool search path, set PRISM_MEDIA_TOOLS_DIR".into())
    })?;
    if path.is_empty() {
        return Err(PrismError::Media(
            "no media tool directories, set PRISM_MEDIA_TOOLS_DIR".into(),
        ));
    }
    cmd.env("PATH", path);
    Ok(cmd)
}
