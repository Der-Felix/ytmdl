//! Cancellation, subprocesses and HTTP. Commands are argument vectors, never a shell.
use crate::fail;
use crate::util::Result;
use std::fs::File;
use std::future::Future;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("start the async runtime")
});

/// SIGINT and SIGTERM only set a flag, so that a running update can still roll back.
pub fn watch_signals() {
    extern "C" fn interrupted(_: libc::c_int) {
        INTERRUPTED.store(true, Ordering::SeqCst);
    }
    let handler = interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only stores an atomic, which is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
}

#[derive(Clone, Copy)]
pub struct Ctx {
    interruptible: bool,
    deadline: Option<Instant>,
}

impl Ctx {
    /// Ends with the operator's interrupt.
    pub const OPERATOR: Ctx = Ctx {
        interruptible: true,
        deadline: None,
    };
    /// Keeps going after an interrupt: rollback and cleanup.
    pub const BACKGROUND: Ctx = Ctx {
        interruptible: false,
        deadline: None,
    };

    pub fn timeout(self, limit: Duration) -> Ctx {
        let new = Instant::now() + limit;
        Ctx {
            deadline: Some(self.deadline.map_or(new, |old| old.min(new))),
            ..self
        }
    }

    pub fn check(self) -> Result {
        if self.interruptible && INTERRUPTED.load(Ordering::SeqCst) {
            fail!("context canceled");
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            fail!("context deadline exceeded");
        }
        Ok(())
    }

    pub fn sleep(self, duration: Duration) {
        let end = Instant::now() + duration;
        while self.check().is_ok() && Instant::now() < end {
            std::thread::sleep(
                Duration::from_millis(50).min(end.saturating_duration_since(Instant::now())),
            );
        }
    }

    pub fn block_on<T>(self, work: impl Future<Output = T>) -> Result<T> {
        RUNTIME.block_on(async {
            tokio::pin!(work);
            loop {
                self.check()?;
                tokio::select! {
                    done = &mut work => return Ok(done),
                    () = tokio::time::sleep(Duration::from_millis(50)) => {}
                }
            }
        })
    }
}

pub enum Input<'a> {
    None,
    Text(&'a str),
    File(File),
}

pub enum Output {
    Capture,
    Discard,
    File(File),
}

pub struct Run<'a> {
    pub program: &'a str,
    pub args: Vec<String>,
    pub dir: Option<&'a Path>,
    pub env: Vec<(&'a str, &'a str)>,
    pub stdin: Input<'a>,
    pub stdout: Output,
}

#[derive(Default, Debug)]
pub struct Captured {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Captured {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_owned()
    }
}

/// A command that did not start (code -1) or did not succeed.
#[derive(Debug)]
pub struct Failed {
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

const MAX_STDERR: usize = 64 * 1024;

pub fn run(ctx: Ctx, request: Run) -> std::result::Result<Captured, Failed> {
    let program = request.program;
    let failed = |code: i32, why: &dyn std::fmt::Display| Failed {
        code,
        message: format!("command {program:?} failed (exit {code}): {why}"),
    };
    ctx.check().map_err(|e| failed(-1, &e))?;
    let path = find_program(program).ok_or_else(|| {
        failed(
            -1,
            &format!("exec: {program:?}: executable file not found in $PATH"),
        )
    })?;

    let mut command = Command::new(path);
    command.args(&request.args).stderr(Stdio::piped());
    if let Some(dir) = request.dir {
        // Compose names a project after $PWD, which keeps the name of a symlinked directory.
        command
            .current_dir(dir)
            .env("PWD", crate::util::absolute(dir));
    }
    command.envs(request.env);
    let mut text = None;
    command.stdin(match request.stdin {
        Input::None => Stdio::null(),
        Input::File(file) => file.into(),
        Input::Text(value) => {
            text = Some(value);
            Stdio::piped()
        }
    });
    command.stdout(match request.stdout {
        Output::Capture => Stdio::piped(),
        Output::Discard => Stdio::null(),
        Output::File(file) => file.into(),
    });

    let mut child = command.spawn().map_err(|e| failed(-1, &e))?;
    drop(command);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout = std::thread::spawn(move || drain(stdout, usize::MAX));
    let stderr = std::thread::spawn(move || drain(stderr, MAX_STDERR));
    if let (Some(value), Some(mut stdin)) = (text, child.stdin.take()) {
        // A command may exit without reading its input.
        let _ = stdin.write_all(value.as_bytes());
    }

    let mut pause = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => match ctx.check() {
                Ok(()) => std::thread::sleep(pause),
                Err(why) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(why.to_string());
                }
            },
            Err(e) => break Err(e.to_string()),
        }
        pause = (pause * 2).min(Duration::from_millis(20));
    };
    let captured = Captured {
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    };
    match status {
        Err(e) => Err(failed(-1, &e)),
        Ok(status) if status.success() => Ok(captured),
        Ok(status) => Err(match status.code() {
            Some(code) => failed(code, &format!("exit status {code}")),
            None => failed(-1, &status),
        }),
    }
}

fn drain(pipe: Option<impl Read>, keep: usize) -> Vec<u8> {
    let (mut kept, mut buffer) = (Vec::new(), [0; 8192]);
    let Some(mut pipe) = pipe else { return kept };
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return kept,
            Ok(n) => kept.extend_from_slice(&buffer[..n.min(keep - kept.len())]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return kept,
        }
    }
}

/// Only absolute PATH entries count, so a project directory can never supply the engine.
fn find_program(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|path| {
            path.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub struct Get<'a> {
    pub url: &'a str,
    pub user_agent: &'a str,
    pub headers: &'a [(&'static str, &'static str)],
    pub timeout: Duration,
    pub redirects: reqwest::redirect::Policy,
    /// The body is cut off after this many bytes.
    pub limit: usize,
}

pub fn get(ctx: Ctx, request: Get) -> Result<Response> {
    let chain = |e: reqwest::Error| {
        let mut text = e.to_string();
        let mut source = std::error::Error::source(&e);
        while let Some(inner) = source {
            text += &format!(": {inner}");
            source = inner.source();
        }
        text
    };
    let mut builder = reqwest::Client::builder()
        .timeout(request.timeout)
        .redirect(request.redirects);
    // A configured HTTP proxy cannot reach this host's loopback address.
    if is_loopback(request.url) {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(chain)?;
    let result = ctx.block_on(async {
        let mut call = client.get(request.url);
        if !request.user_agent.is_empty() {
            call = call.header("User-Agent", request.user_agent);
        }
        for (name, value) in request.headers {
            call = call.header(*name, *value);
        }
        let mut response = call.send().await?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        while body.len() < request.limit
            && let Some(chunk) = response.chunk().await?
        {
            body.extend_from_slice(&chunk[..chunk.len().min(request.limit - body.len())]);
        }
        Ok(Response { status, body })
    })?;
    Ok(result.map_err(chain)?)
}

fn is_loopback(raw: &str) -> bool {
    match url::Url::parse(raw).ok().as_ref().and_then(url::Url::host) {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(ctx: Ctx, script: &str, stdin: Input) -> std::result::Result<Captured, Failed> {
        run(
            ctx,
            Run {
                program: "sh",
                args: vec!["-c".into(), script.into()],
                dir: None,
                env: vec![("YTMDL_VERSION", "9.9.9")],
                stdin,
                stdout: Output::Capture,
            },
        )
    }

    #[test]
    fn runs_with_input_environment_and_bounded_stderr() {
        let ok = sh(
            Ctx::BACKGROUND,
            "cat; echo $YTMDL_VERSION; head -c 100000 /dev/zero >&2",
            Input::Text("in "),
        )
        .unwrap();
        assert_eq!(ok.text(), "in 9.9.9");
        assert_eq!(ok.stderr.len(), MAX_STDERR);
    }

    #[test]
    fn reports_exit_codes_and_kills_after_the_deadline() {
        let failed = sh(Ctx::BACKGROUND, "exit 3", Input::None).unwrap_err();
        assert_eq!(failed.code, 3);
        assert_eq!(
            failed.message,
            "command \"sh\" failed (exit 3): exit status 3"
        );
        let start = Instant::now();
        let ctx = Ctx::BACKGROUND.timeout(Duration::from_millis(100));
        assert_eq!(sh(ctx, "exec sleep 20", Input::None).unwrap_err().code, -1);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
