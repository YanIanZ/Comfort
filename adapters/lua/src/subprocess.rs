//! Out-of-process subprocess plugin sandbox for crash, hang, and memory/stdout fault isolation.
//!
//! When hosting untrusted external plugin workers, executing inside a dedicated child OS process
//! ensures that even an abrupt crash (`exit` / `SIGABRT`), infinite blocking syscall, or runaway
//! stdout flood cannot terminate or stall the authoritative `ComfortEngine` process.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use comfort_core::{ComfortError, ComfortResult};
use comfort_engine::GameEvent;
use serde::{Deserialize, Serialize};

use super::{ComfortScriptVm, ScriptCapability, ScriptExecutionOutcome, ScriptSandboxConfig};

/// Resource and deadline limits for an out-of-process plugin worker invocation.
#[derive(Clone, Debug)]
pub struct SubprocessPluginConfig {
    /// Script capability grants and instruction/memory limits passed to the worker and re-verified by the host.
    pub sandbox: ScriptSandboxConfig,
    /// Hard wall-clock deadline before the child process is terminated via `kill()`.
    pub timeout: Duration,
    /// Maximum stdout response bytes read from the child process (default: `64 KiB`).
    pub max_stdout_bytes: usize,
    /// Maximum stderr diagnostic bytes read from the child process (default: `4 KiB`).
    pub max_stderr_bytes: usize,
}

impl Default for SubprocessPluginConfig {
    fn default() -> Self {
        Self {
            sandbox: ScriptSandboxConfig::default(),
            timeout: Duration::from_millis(500),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 4 * 1024,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct WorkerRequest {
    source: String,
    inputs: HashMap<String, i64>,
    max_instructions: u64,
    max_memory_bytes: usize,
    max_depth: usize,
    capabilities: Vec<ScriptCapability>,
}

#[derive(Serialize, Deserialize)]
struct WireCustomEvent {
    topic: String,
    payload: String,
}

#[derive(Serialize, Deserialize)]
struct WorkerResponse {
    ok: bool,
    error: Option<String>,
    instructions_used: u64,
    memory_bytes_used: usize,
    vars: HashMap<String, i64>,
    events: Vec<WireCustomEvent>,
    score_awarded: i64,
}

/// Out-of-process plugin runner executing untrusted plugin workers over bounded JSON stdio pipes.
#[derive(Clone, Debug)]
pub struct SubprocessPluginSandbox {
    worker_program: PathBuf,
    worker_args: Vec<String>,
    worker_env: Vec<(String, String)>,
    cfg: SubprocessPluginConfig,
}

impl SubprocessPluginSandbox {
    /// Creates a subprocess sandbox targeting `worker_program` with `worker_args` and `cfg`.
    pub fn new(
        worker_program: impl AsRef<Path>,
        worker_args: Vec<String>,
        cfg: SubprocessPluginConfig,
    ) -> ComfortResult<Self> {
        if cfg.timeout.is_zero() || cfg.timeout > Duration::from_secs(60) {
            return Err(ComfortError::config(
                "subprocess plugin timeout must be within 1ms..=60s",
            ));
        }
        if cfg.max_stderr_bytes > 4 * 1024 * 1024 {
            return Err(ComfortError::config(
                "subprocess stderr budget exceeds 4 MiB",
            ));
        }
        if cfg.max_stdout_bytes < 256 || cfg.max_stdout_bytes > 4 * 1024 * 1024 {
            return Err(ComfortError::config(
                "subprocess max_stdout_bytes must be 256..=4194304",
            ));
        }
        Ok(Self {
            worker_program: worker_program.as_ref().to_path_buf(),
            worker_args,
            worker_env: Vec::new(),
            cfg,
        })
    }

    /// Adds an explicit allowlisted environment variable to the cleared child process environment.
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.worker_env.push((key.into(), value.into()));
        self
    }

    /// Executes `source` with `inputs` inside a fresh OS child process, killing the child on timeout
    /// and re-verifying all returned capabilities and resource budgets on the host.
    pub fn execute(
        &self,
        source: &str,
        inputs: &HashMap<String, i64>,
    ) -> ComfortResult<ScriptExecutionOutcome> {
        super::validate_script_input(&self.cfg.sandbox, source, inputs)?;
        let req = WorkerRequest {
            source: source.to_owned(),
            inputs: inputs.clone(),
            max_instructions: self.cfg.sandbox.max_instructions,
            max_memory_bytes: self.cfg.sandbox.max_memory_bytes,
            max_depth: self.cfg.sandbox.max_depth,
            capabilities: self.cfg.sandbox.capabilities.iter().copied().collect(),
        };
        let payload = serde_json::to_vec(&req).map_err(|e| {
            ComfortError::script(format!("failed serializing subprocess request: {e}"))
        })?;

        if payload.len() > 1024 * 1024 {
            return Err(ComfortError::limit_exceeded(
                "subprocess request exceeds 1 MiB",
            ));
        }
        let mut cmd = Command::new(&self.worker_program);
        cmd.args(&self.worker_args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &self.worker_env {
            cmd.env(k, v);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| ComfortError::script(format!("failed spawning plugin worker: {e}")))?;

        // A worker may never read stdin. Keep pipe backpressure inside the deadline.
        let started = Instant::now();
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| ComfortError::script("missing child stdin pipe"))?;
        let writer = thread::spawn(move || stdin.write_all(&payload));

        let stdout_limit = self.cfg.max_stdout_bytes;
        let stderr_limit = self.cfg.max_stderr_bytes;
        let mut child_stdout = child
            .stdout
            .take()
            .ok_or_else(|| ComfortError::script("missing child stdout pipe"))?;
        let child_stderr = child
            .stderr
            .take()
            .ok_or_else(|| ComfortError::script("missing child stderr pipe"))?;

        let out_handle = thread::spawn(move || -> std::io::Result<(Vec<u8>, bool)> {
            let mut buf = Vec::new();
            let cap = u64::try_from(stdout_limit)
                .unwrap_or(u64::MAX)
                .saturating_add(1);
            child_stdout.by_ref().take(cap).read_to_end(&mut buf)?;
            let truncated = buf.len() > stdout_limit;
            if truncated {
                buf.truncate(stdout_limit);
            }
            Ok((buf, truncated))
        });

        let err_handle = thread::spawn(move || -> Vec<u8> {
            let mut buf = Vec::new();
            let cap = u64::try_from(stderr_limit).unwrap_or(4096);
            let _ = child_stderr.take(cap).read_to_end(&mut buf);
            buf
        });

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() >= self.cfg.timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = writer.join();
                        let _ = out_handle.join();
                        let _ = err_handle.join();
                        return Err(ComfortError::limit_exceeded(format!(
                            "subprocess plugin timed out after {:?} and was killed",
                            self.cfg.timeout
                        )));
                    }
                    thread::sleep(Duration::from_millis(2));
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ComfortError::script(format!(
                        "failed waiting on plugin subprocess: {err}"
                    )));
                }
            }
        };

        let write_result = writer
            .join()
            .map_err(|_| ComfortError::script("plugin stdin writer thread panicked"))?;
        let (stdout_bytes, stdout_overflow) = out_handle
            .join()
            .map_err(|_| ComfortError::script("plugin stdout reader thread panicked"))?
            .map_err(|e| ComfortError::script(format!("plugin stdout read failed: {e}")))?;
        let _ = err_handle.join();

        if stdout_overflow {
            return Err(ComfortError::limit_exceeded(format!(
                "subprocess plugin stdout exceeded {} byte budget",
                self.cfg.max_stdout_bytes
            )));
        }
        if !status.success() {
            return Err(ComfortError::script(format!(
                "subprocess plugin terminated abnormally ({status})"
            )));
        }
        if write_result.is_err() {
            return Err(ComfortError::script("incomplete plugin request"));
        }

        let resp: WorkerResponse = serde_json::from_slice(&stdout_bytes).map_err(|e| {
            ComfortError::script(format!("invalid JSON from subprocess plugin: {e}"))
        })?;
        if !resp.ok {
            return Err(ComfortError::script(resp.error.unwrap_or_else(|| {
                "subprocess plugin reported execution failure".to_owned()
            })));
        }

        self.verify_worker_response(resp, inputs)
    }

    fn verify_worker_response(
        &self,
        resp: WorkerResponse,
        inputs: &HashMap<String, i64>,
    ) -> ComfortResult<ScriptExecutionOutcome> {
        let caps = &self.cfg.sandbox.capabilities;
        if !resp.events.is_empty() && !caps.contains(&ScriptCapability::EmitEvents) {
            return Err(ComfortError::forbidden(
                "subprocess plugin emitted events without EmitEvents capability",
            ));
        }
        if resp.score_awarded != 0 && !caps.contains(&ScriptCapability::GrantScore) {
            return Err(ComfortError::forbidden(
                "subprocess plugin awarded score without GrantScore capability",
            ));
        }
        if !(0..=1_000_000).contains(&resp.score_awarded) {
            return Err(ComfortError::validation(
                "subprocess plugin score_awarded outside allowed range",
            ));
        }
        if !caps.contains(&ScriptCapability::StateVars) && resp.vars != *inputs {
            return Err(ComfortError::forbidden(
                "subprocess plugin mutated state variables without StateVars capability",
            ));
        }
        if resp.instructions_used > self.cfg.sandbox.max_instructions {
            return Err(ComfortError::limit_exceeded(
                "subprocess plugin exceeded max_instructions budget",
            ));
        }

        let mut emitted_events = Vec::with_capacity(resp.events.len());
        let mut accounted_bytes = 0usize;
        for k in resp.vars.keys() {
            accounted_bytes = accounted_bytes.saturating_add(k.len().saturating_add(16));
        }
        for ev in resp.events {
            accounted_bytes = accounted_bytes
                .saturating_add(ev.topic.len())
                .saturating_add(ev.payload.len())
                .saturating_add(32);
            emitted_events.push(GameEvent::Custom {
                topic: ev.topic,
                payload: ev.payload,
            });
        }
        let memory_bytes_used = resp.memory_bytes_used.max(accounted_bytes);
        if memory_bytes_used > self.cfg.sandbox.max_memory_bytes {
            return Err(ComfortError::limit_exceeded(
                "subprocess plugin output exceeded max_memory_bytes budget",
            ));
        }

        Ok(ScriptExecutionOutcome {
            instructions_used: resp.instructions_used,
            memory_bytes_used,
            vars: resp.vars,
            emitted_events,
            score_awarded: resp.score_awarded,
        })
    }

    /// Entry point for a dedicated ComfortScript worker child process reading one JSON request from
    /// `stdin` and writing one JSON response to `stdout`.
    pub fn run_comfort_script_worker_stdio() -> ComfortResult<()> {
        let mut raw = Vec::new();
        std::io::stdin()
            .take(1024 * 1024)
            .read_to_end(&mut raw)
            .map_err(|e| ComfortError::script(format!("worker stdin read failed: {e}")))?;
        let req: WorkerRequest = serde_json::from_slice(&raw)
            .map_err(|e| ComfortError::script(format!("worker JSON decode failed: {e}")))?;
        let vm = ComfortScriptVm::new(ScriptSandboxConfig {
            max_instructions: req.max_instructions,
            max_memory_bytes: req.max_memory_bytes,
            max_depth: req.max_depth,
            capabilities: req.capabilities.into_iter().collect(),
        });
        let resp = match vm.execute(&req.source, &req.inputs) {
            Ok(out) => {
                let events = out
                    .emitted_events
                    .into_iter()
                    .filter_map(|e| match e {
                        GameEvent::Custom { topic, payload } => {
                            Some(WireCustomEvent { topic, payload })
                        }
                        _ => None,
                    })
                    .collect();
                WorkerResponse {
                    ok: true,
                    error: None,
                    instructions_used: out.instructions_used,
                    memory_bytes_used: out.memory_bytes_used,
                    vars: out.vars,
                    events,
                    score_awarded: out.score_awarded,
                }
            }
            Err(err) => WorkerResponse {
                ok: false,
                error: Some(err.to_string()),
                instructions_used: 0,
                memory_bytes_used: 0,
                vars: HashMap::new(),
                events: Vec::new(),
                score_awarded: 0,
            },
        };
        let encoded = serde_json::to_vec(&resp)
            .map_err(|e| ComfortError::script(format!("worker JSON encode failed: {e}")))?;
        std::io::stdout()
            .write_all(&encoded)
            .and_then(|()| std::io::stdout().flush())
            .map_err(|e| ComfortError::script(format!("worker stdout write failed: {e}")))
    }
}
