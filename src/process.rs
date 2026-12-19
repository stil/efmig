//! Runs child processes with line-by-line output and cancellation of the whole process tree.

use std::{
    ffi::OsStr,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

const POLL: Duration = Duration::from_millis(50);
/// How long to wait for remaining output once the process has exited. A build server that
/// outlives its parent can hold the pipes open forever.
const DRAIN: Duration = Duration::from_secs(1);
/// How long a cancelled process gets to shut down cleanly.
const TERMINATE_GRACE: Duration = Duration::from_secs(3);

/// Runs `command` to completion, passing each output line to `on_line`.
pub fn run(
    command: &mut Command,
    cancel: &CancelToken,
    mut on_line: impl FnMut(Stream, String),
) -> io::Result<ExitStatus> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    isolate(command);
    let mut child = command.spawn()?;

    let (tx, rx) = mpsc::channel();
    forward_lines(child.stdout.take(), Stream::Stdout, tx.clone());
    forward_lines(child.stderr.take(), Stream::Stderr, tx);

    let mut status = None;
    let mut drain_until = None;
    let mut terminated_at: Option<Instant> = None;
    let mut killed = false;
    let mut pipes_open = true;
    loop {
        if pipes_open {
            match rx.recv_timeout(POLL) {
                Ok((stream, line)) => on_line(stream, line),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => pipes_open = false,
            }
        } else if status.is_none() {
            thread::sleep(POLL / 5);
        }

        if status.is_none() {
            status = child.try_wait()?;
            if status.is_some() {
                drain_until = Some(Instant::now() + DRAIN);
            } else if cancel.is_cancelled() {
                match terminated_at {
                    None => {
                        stop_tree(&mut child, false);
                        terminated_at = Some(Instant::now());
                    }
                    Some(at) if !killed && at.elapsed() > TERMINATE_GRACE => {
                        stop_tree(&mut child, true);
                        killed = true;
                    }
                    Some(_) => {}
                }
            }
        }

        if let Some(status) = status
            && (!pipes_open || drain_until.is_some_and(|until| Instant::now() > until))
        {
            return Ok(status);
        }
    }
}

fn forward_lines(
    pipe: Option<impl Read + Send + 'static>,
    stream: Stream,
    tx: mpsc::Sender<(Stream, String)>,
) {
    let Some(pipe) = pipe else { return };
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut buffer = Vec::new();
        // Bytes, not `lines()`: output is not guaranteed to be valid UTF-8 on Windows.
        while matches!(reader.read_until(b'\n', &mut buffer), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&buffer);
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            if tx.send((stream, line)).is_err() {
                break;
            }
            buffer.clear();
        }
    });
}

#[cfg(unix)]
fn isolate(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    // A group of its own lets `stop_tree` reach grandchildren.
    command.process_group(0);
}

#[cfg(unix)]
fn stop_tree(child: &mut Child, force: bool) {
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: plain syscall. The child has not been reaped yet, so its id cannot have been reused.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), signal);
    }
}

#[cfg(windows)]
fn isolate(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(windows)]
fn stop_tree(child: &mut Child, _force: bool) {
    let mut taskkill = Command::new("taskkill");
    taskkill.args(["/T", "/F", "/PID", &child.id().to_string()]);
    isolate(&mut taskkill);
    let stopped = taskkill
        .output()
        .is_ok_and(|output| output.status.success());
    if !stopped {
        let _ = child.kill();
    }
}

/// Finds the `dotnet` executable. Apps started from Finder do not get the shell's `PATH`, so the
/// standard install locations are checked too.
pub fn find_dotnet() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "dotnet.exe"
    } else {
        "dotnet"
    };
    let from_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    let from_root = std::env::var_os("DOTNET_ROOT").map(PathBuf::from);
    let program_files = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("dotnet"));
    let in_home = std::env::home_dir().map(|home| home.join(".dotnet"));
    let standard: &[&str] = if cfg!(windows) {
        &[]
    } else {
        &[
            "/usr/local/share/dotnet",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/share/dotnet",
            "/usr/lib/dotnet",
            "/usr/bin",
        ]
    };
    from_path
        .into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .chain(from_root)
        .chain(program_files)
        .chain(standard.iter().map(PathBuf::from))
        .chain(in_home)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// A `dotnet` command. `dotnet-ef` itself starts `dotnet` by name, so its folder goes on `PATH`.
pub fn dotnet_command(dotnet: &Path, dir: &Path) -> Command {
    let mut command = Command::new(dotnet);
    command
        .current_dir(dir)
        .env("DOTNET_NOLOGO", "1")
        // Otherwise MSBuild leaves worker processes running after every build.
        .env("MSBUILDDISABLENODEREUSE", "1");
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(bin) = dotnet.parent()
        && !std::env::split_paths(&path).any(|entry| entry == bin)
        && let Ok(joined) =
            std::env::join_paths(std::env::split_paths(&path).chain([bin.to_owned()]))
    {
        command.env("PATH", AsRef::<OsStr>::as_ref(&joined));
    }
    command
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn collects_both_streams_and_the_exit_code() {
        let mut lines = Vec::new();
        let status = run(
            &mut sh("printf 'one\\r\\ntwo\\n'; printf 'bad\\377' >&2; exit 3"),
            &CancelToken::default(),
            |stream, line| lines.push((stream, line)),
        )
        .unwrap();
        assert_eq!(status.code(), Some(3));
        lines.sort_by_key(|(stream, _)| *stream == Stream::Stderr);
        assert_eq!(
            lines,
            [
                (Stream::Stdout, "one".to_owned()),
                (Stream::Stdout, "two".to_owned()),
                (Stream::Stderr, "bad\u{fffd}".to_owned()),
            ]
        );
    }

    #[test]
    fn cancelling_stops_grandchildren() {
        let cancel = CancelToken::default();
        let started = Instant::now();
        let mut pid = None;
        run(&mut sh("sleep 60 & echo $!; wait"), &cancel, |_, line| {
            pid = line.parse::<libc::pid_t>().ok();
            cancel.cancel();
        })
        .unwrap();
        assert!(started.elapsed() < Duration::from_secs(10));
        let pid = pid.expect("the script prints the pid of its child");
        // The orphan is reaped by init shortly after it dies.
        let gone = (0..100).any(|_| {
            thread::sleep(Duration::from_millis(20));
            // SAFETY: signal 0 only checks whether the process exists.
            unsafe { libc::kill(pid, 0) != 0 }
        });
        assert!(gone);
    }

    #[test]
    fn a_lingering_child_holding_the_pipe_does_not_block() {
        let started = Instant::now();
        let status = run(
            &mut sh("sleep 8 & exit 0"),
            &CancelToken::default(),
            |_, _| {},
        )
        .unwrap();
        assert!(status.success());
        assert!(started.elapsed() < Duration::from_secs(6));
    }
}
