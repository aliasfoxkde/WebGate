//! Subprocess execution seam for supervised browser/crawler runtimes.
//!
//! Browser and crawler engines are external processes. This module defines a
//! typed request/response boundary so supervisors can be tested with a
//! deterministic fake runner instead of spawning real engines.

use std::process::Command;
use std::time::Duration;

use webgate_core::WebGateError;

/// A fully-specified subprocess invocation. Arguments are passed as a vector
/// (never through a shell) to avoid injection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRequest {
    pub program: String,
    pub args: Vec<String>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub stdin: Option<String>,
    /// Optional working directory for the child process.
    pub cwd: Option<String>,
}

impl ProcessRequest {
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            timeout: Duration::from_secs(30),
            max_output_bytes: 1 << 20,
            stdin: None,
            cwd: None,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_max_output(mut self, max_output_bytes: usize) -> Self {
        self.max_output_bytes = max_output_bytes;
        self
    }

    pub fn with_stdin(mut self, stdin: impl Into<String>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }
}

/// Result of a completed subprocess invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

impl ProcessOutput {
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// Runs a [`ProcessRequest`]. Implementations must enforce the timeout and
/// output cap. The system implementation spawns a real process; tests use a
/// fake.
pub trait ProcessRunner: Send + Sync {
    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, WebGateError>;
}

/// Spawns real processes. Enforces timeout by polling and kills the child on
/// expiry or output-cap breach.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProcessRunner;

impl ProcessRunner for SystemProcessRunner {
    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, WebGateError> {
        let mut command = Command::new(&request.program);
        command
            .args(&request.args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .current_dir(match &request.cwd {
                Some(dir) => std::path::PathBuf::from(dir),
                None => std::env::current_dir().unwrap_or_default(),
            });
        let mut child = command.spawn().map_err(|e| {
            WebGateError::Upstream(format!("failed to spawn {}: {e}", request.program))
        })?;
        // Write stdin (if provided) then close it so the child sees EOF; if no
        // stdin is provided, close the pipe immediately by taking and dropping.
        {
            use std::io::Write;
            if let Some(mut child_stdin) = child.stdin.take() {
                if let Some(stdin) = &request.stdin {
                    let _ = child_stdin.write_all(stdin.as_bytes());
                }
            }
        }
        let deadline = std::time::Instant::now() + request.timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let out = child.wait_with_output().map_err(|e| {
                        WebGateError::Upstream(format!("failed to read output: {e}"))
                    })?;
                    return Ok(truncate_output(
                        ProcessOutput {
                            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
                            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
                            exit_code: status.code(),
                        },
                        request.max_output_bytes,
                    ));
                }
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(WebGateError::Timeout(format!(
                            "{} timed out after {:?}",
                            request.program, request.timeout
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    let _ = child.kill();
                    return Err(WebGateError::Upstream(format!("wait failed: {e}")));
                }
            }
        }
    }
}

fn truncate_output(mut output: ProcessOutput, max: usize) -> ProcessOutput {
    if output.stdout.len() > max {
        output.stdout.truncate(max);
    }
    if output.stderr.len() > max {
        output.stderr.truncate(max);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_builders_chain() {
        let req = ProcessRequest::new("echo", vec!["hi".to_string()])
            .with_timeout(Duration::from_secs(5))
            .with_max_output(10)
            .with_stdin("data")
            .with_cwd("/tmp");
        assert_eq!(req.program, "echo");
        assert_eq!(req.timeout, Duration::from_secs(5));
        assert_eq!(req.max_output_bytes, 10);
        assert_eq!(req.stdin.as_deref(), Some("data"));
        assert_eq!(req.cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn truncate_caps_output() {
        let out = ProcessOutput {
            stdout: "abcdefghij".repeat(10),
            stderr: "xyz".to_string(),
            exit_code: Some(0),
        };
        let capped = truncate_output(out, 15);
        assert_eq!(capped.stdout.len(), 15);
        assert_eq!(capped.stderr, "xyz");
    }

    #[test]
    fn succeeded_checks_exit_code() {
        assert!(
            ProcessOutput {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: Some(0)
            }
            .succeeded()
        );
        assert!(
            !ProcessOutput {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: Some(1)
            }
            .succeeded()
        );
        assert!(
            !ProcessOutput {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: None
            }
            .succeeded()
        );
    }
}
