//! A client for `codex app-server` over stdio: one long-lived Codex process per agent, spoken to in JSON-RPC lines.
//!
//! The wire format (checked against codex-cli 0.179.0): one JSON object per line, without a `"jsonrpc"` field. Requests carry
//! `id` and `method`, responses `id` and `result` or `error`, notifications only `method`. The server also sends requests of its
//! own (approvals); they are answered here.
//!
//! First version, for the open, auto-approved boss only: the thread runs with `approvalPolicy: "never"` and
//! `sandbox: "danger-full-access"`. Every other agent keeps its terminal. An approval Codex asks for anyway is refused, never
//! accepted, and reported as `CodexEvent::Refused`.
//!
//! Sign-in: ChatGPT only. The thread is forced to `forced_login_method = "chatgpt"` and `model_provider = "openai"`, an API key
//! account is refused, and the key variables are taken out of the child's environment.
//!
//! Delivery: a message is written once. No request is ever sent again on its own; a timeout, disconnect or invalid response leaves its id
//! reserved, because the server may have taken it. The one exception is a steer the server answers with an error after the
//! turn it named has ended: that message was not delivered, so it starts the next turn instead.
//!
//! Events come from the reader thread. `on_event` must return quickly and must not call back into this client (a request made
//! from there would wait on its own reader); post the event to the engine's thread instead.
use super::{js, providers::Spec};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// How long a request waits for its answer unless the config says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a rejected steer waits to see the turn it named end before it gives up.
const STEER_SETTLE: Duration = Duration::from_secs(3);
/// How long a closing server is given before its process tree is killed.
const EXIT_GRACE: Duration = Duration::from_secs(3);
/// How much of the server's standard error is kept for the exit report.
const STDERR_TAIL: usize = 4096;
/// Streams the engine does not need: command and patch output arrive whole in `item/completed`.
const OPT_OUT: [&str; 5] = ["item/commandExecution/outputDelta", "item/fileChange/outputDelta", "command/exec/outputDelta", "process/outputDelta", "thread/sample/textDelta"];

/// How to start the server and the thread it serves.
#[derive(Clone, Debug)]
pub struct CodexRpcConfig {
    /// The `codex` program as `providers::resolve_command("codex")` finds it (a `.cmd` shim runs through cmd.exe).
    pub spec: Spec,
    /// The thread's working folder; the process starts there too.
    pub cwd: PathBuf,
    /// Extra environment for the process (DISPATCH_AGENT, DISPATCH_HOME, CODEX_HOME ...).
    pub env: Vec<(String, String)>,
    /// The model; `None` leaves Codex's own default.
    pub model: Option<String>,
    /// Reasoning effort sent with every new turn (`minimal`, `low`, `medium`, `high`, `xhigh`).
    pub effort: Option<String>,
    /// The agent's standing instructions, added to Codex's own.
    pub developer_instructions: Option<String>,
    /// Config overrides for the thread as JSON, e.g. `{"mcp_servers": {"dispatch": mcp_server(...)}}`.
    pub config: Option<Value>,
    /// A thread to resume; `None` starts a new one.
    pub resume_thread_id: Option<String>,
    /// How long one request waits for its answer.
    pub request_timeout: Duration,
}

impl CodexRpcConfig {
    pub fn new(spec: Spec, cwd: impl Into<PathBuf>) -> Self {
        Self { spec, cwd: cwd.into(), env: vec![], model: None, effort: None, developer_instructions: None, config: None, resume_thread_id: None, request_timeout: DEFAULT_TIMEOUT }
    }
}

/// One MCP server entry for `CodexRpcConfig::config` (`mcp_servers.<name>` in Codex's config).
pub fn mcp_server(command: &str, args: &[String], env: &[(String, String)]) -> Value {
    let mut o = json!({ "command": command, "args": args });
    if !env.is_empty() { o["env"] = Value::Object(env.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect()); }
    o
}

/// The thread's config: the caller's overrides, with the ChatGPT sign-in and the OpenAI provider always forced over them.
fn thread_config(extra: Option<&Value>) -> Value {
    let mut c = extra.and_then(Value::as_object).cloned().unwrap_or_default();
    c.insert("forced_login_method".into(), Value::from("chatgpt"));
    c.insert("model_provider".into(), Value::from("openai"));
    Value::Object(c)
}

/// What kind of failure an error is; it says whether the message may have reached Codex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The process could not be started.
    Spawn,
    /// Codex is not signed in with ChatGPT (signed out, or an API key).
    NotSignedIn,
    /// The server answered with an error: nothing was applied.
    Rejected,
    /// No answer in time: the request may or may not have been applied.
    Timeout,
    /// The server is gone or the client was shut down.
    Closed,
    /// The same client message id was given twice.
    Duplicate,
    /// A turn failed (from an `error` notification or a failed turn).
    Turn,
    /// The server answered something this client does not understand.
    Protocol,
}

#[derive(Clone, Debug)]
pub struct CodexError {
    pub kind: ErrorKind,
    pub message: String,
    /// `codexErrorInfo` of a turn error, or `data` of a JSON-RPC error.
    pub info: Option<Value>,
    /// The JSON-RPC error code when the server rejected a request.
    pub rpc_code: Option<i64>,
}

impl CodexError {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self { Self { kind, message: message.into(), info: None, rpc_code: None } }
    /// True when the message may have been taken by Codex, so sending it again could duplicate it.
    pub fn maybe_delivered(&self) -> bool { matches!(self.kind, ErrorKind::Timeout | ErrorKind::Protocol | ErrorKind::Closed) }
    fn from_turn(v: &Value) -> Self {
        let info = v.get("codexErrorInfo").filter(|x| !x.is_null()).cloned();
        let mut message = v["message"].as_str().unwrap_or("Codex turn failed").to_string();
        if let Some(more) = v["additionalDetails"].as_str().filter(|x| !x.trim().is_empty()) { message = format!("{message}: {more}"); }
        Self { kind: ErrorKind::Turn, message, info, rpc_code: None }
    }
    fn from_rpc(v: &Value) -> Self {
        Self { kind: ErrorKind::Rejected, message: v["message"].as_str().unwrap_or("Codex rejected the request").to_string(), info: v.get("data").filter(|x| !x.is_null()).cloned(), rpc_code: v["code"].as_i64() }
    }
}

impl fmt::Display for CodexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.message) }
}
impl std::error::Error for CodexError {}

/// What the server reports, in order, from the reader thread.
#[derive(Clone, Debug)]
pub enum CodexEvent {
    Usage(Value),
    TurnStarted { turn_id: String },
    /// A piece of the reply as it is written.
    Delta { turn_id: String, item_id: String, text: String },
    /// A finished assistant message; `phase` is `commentary`, `partial_answer`, `final_answer` or unknown.
    AgentMessage { turn_id: String, item_id: String, text: String, phase: Option<String> },
    /// Any other item of the turn (commands, file changes, tool calls, reasoning), as Codex sends it.
    Item { turn_id: String, started: bool, item: Value },
    /// The turn is over. `status` is `completed`, `interrupted` or `failed`; `final_text` is the last answer of the turn.
    TurnCompleted { turn_id: String, status: String, final_text: Option<String>, error: Option<CodexError> },
    /// A turn error. With `will_retry` Codex tries again by itself; otherwise `TurnCompleted` with `failed` follows.
    Error { turn_id: Option<String>, error: CodexError, will_retry: bool },
    /// Codex asked something of the client (an approval, a question, a token refresh) and was refused. Tell the boss.
    Refused { method: String, params: Value },
    /// The server's process ended. `expected` is true after `shutdown`.
    Exited { code: Option<i32>, stderr_tail: String, expected: bool },
}

/// How a message went in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
    /// It started a new turn with this id.
    Started(String),
    /// It was added to the running turn with this id.
    Steered(String),
}

type Reply = Result<Value, CodexError>;
type OnEvent = Box<dyn Fn(CodexEvent) + Send + Sync>;

#[derive(Default)]
struct State {
    thread_id: Option<String>,
    model: String,
    active_turn: Option<String>,
    started: HashSet<String>,
    finished: HashSet<String>,
    /// The last assistant message of each running turn, and whether it was declared final.
    last_message: HashMap<String, (String, bool)>,
    completed_items: HashSet<String>,
    sent: HashSet<String>,
    exited: bool,
}

struct Inner {
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    pending: Mutex<HashMap<i64, mpsc::Sender<Reply>>>,
    next_id: AtomicI64,
    state: Mutex<State>,
    changed: Condvar,
    child: Mutex<Option<Child>>,
    stderr: Arc<Mutex<String>>,
    on_event: OnEvent,
    closing: AtomicBool,
    timeout: Duration,
    effort: Option<String>,
    model: Option<String>,
    cwd: String,
}

/// A running `codex app-server` with one thread.
pub struct CodexRpc {
    inner: Arc<Inner>,
    pid: u32,
}

impl CodexRpc {
    /// Starts the server, signs the client in, checks the ChatGPT account and opens (or resumes) the thread.
    pub fn start(cfg: CodexRpcConfig, on_event: impl Fn(CodexEvent) + Send + Sync + 'static) -> Result<Self, CodexError> {
        let mut c = Command::new(&cfg.spec.file);
        c.args(&cfg.spec.args).arg("app-server").current_dir(&cfg.cwd);
        if let Some(env) = &cfg.spec.env { for (k, v) in env { c.env(k, match v { Value::String(s) => s.clone(), other => other.to_string() }); } }
        c.envs(cfg.env.iter().map(|(k, v)| (k, v)));
        // ChatGPT sign-in only: a key in the environment would win over it.
        c.env_remove("OPENAI_API_KEY").env_remove("CODEX_API_KEY").env("NO_COLOR", "1");
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // No console window on Windows; a process group of its own elsewhere, so a terminal's signals never reach it.
        #[cfg(windows)] { use js::Quiet as _; c.creation_flags(0x0800_0000); }
        #[cfg(unix)] { use std::os::unix::process::CommandExt as _; c.process_group(0); }
        let mut child = c.spawn().map_err(|e| CodexError::new(ErrorKind::Spawn, format!("Could not start codex app-server: {e}")))?;
        let pid = child.id();
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(stdin), Some(stdout), Some(stderr)) = (stdin, stdout, stderr) else {
            js::kill_tree(pid); let _ = child.wait();
            return Err(CodexError::new(ErrorKind::Spawn, "codex app-server started without its pipes"));
        };
        let tail = Arc::new(Mutex::new(String::new()));
        let keep = tail.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stderr); let mut line = Vec::new();
            while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let mut t = keep.lock().unwrap(); t.push_str(&String::from_utf8_lossy(&line)); line.clear();
                if t.len() > STDERR_TAIL { let cut = t.len() - STDERR_TAIL; let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(t.len()); t.drain(..cut); }
            }
        });
        // A failed handshake drops the client inside connect, and its shutdown ends the process.
        Self::connect(stdout, stdin, Some(child), tail, &cfg, Box::new(on_event), pid)
    }

    /// Builds the client over any reader and writer (the real pipes, or a fake server in tests) and runs the handshake.
    fn connect(reader: impl Read + Send + 'static, writer: impl Write + Send + 'static, child: Option<Child>, stderr: Arc<Mutex<String>>, cfg: &CodexRpcConfig, on_event: OnEvent, pid: u32) -> Result<Self, CodexError> {
        let inner = Arc::new(Inner {
            writer: Mutex::new(Some(Box::new(writer))),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicI64::new(0),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            child: Mutex::new(child),
            stderr,
            on_event,
            closing: AtomicBool::new(false),
            timeout: cfg.request_timeout,
            effort: cfg.effort.clone().filter(|x| !x.is_empty()),
            model: cfg.model.clone().filter(|x| !x.is_empty()),
            cwd: cfg.cwd.to_string_lossy().into_owned(),
        });
        let reading = inner.clone();
        std::thread::spawn(move || read_loop(reading, reader));
        let me = Self { inner, pid };
        me.handshake(cfg)?;
        Ok(me)
    }

    fn handshake(&self, cfg: &CodexRpcConfig) -> Result<(), CodexError> {
        self.call("initialize", json!({
            "clientInfo": { "name": "dispatch", "title": "Dispatch", "version": env!("CARGO_PKG_VERSION") },
            "capabilities": { "optOutNotificationMethods": OPT_OUT },
        }))?;
        self.inner.write(&json!({ "method": "initialized" }))?;
        let account = self.call("account/read", json!({ "refreshToken": false }))?;
        match account["account"]["type"].as_str() {
            Some("chatgpt") => {}
            Some("apiKey") => return Err(CodexError::new(ErrorKind::NotSignedIn, "Codex is signed in with an API key. Dispatch needs a ChatGPT sign-in: run `codex logout`, then `codex login`.")),
            Some(other) => return Err(CodexError::new(ErrorKind::NotSignedIn, format!("Codex is signed in through {other}. Dispatch needs a ChatGPT sign-in: run `codex login`."))),
            None => return Err(CodexError::new(ErrorKind::NotSignedIn, "Codex is not signed in. Run `codex login` and sign in with ChatGPT.")),
        }
        let mut p = Map::new();
        p.insert("cwd".into(), Value::from(self.inner.cwd.as_str()));
        p.insert("approvalPolicy".into(), Value::from("never"));
        p.insert("sandbox".into(), Value::from("danger-full-access"));
        if let Some(m) = &self.inner.model { p.insert("model".into(), Value::from(m.as_str())); }
        if let Some(d) = cfg.developer_instructions.as_deref().filter(|x| !x.is_empty()) { p.insert("developerInstructions".into(), Value::from(d)); }
        p.insert("modelProvider".into(), Value::from("openai"));
        p.insert("config".into(), thread_config(cfg.config.as_ref()));
        let r = match cfg.resume_thread_id.as_deref().filter(|x| !x.is_empty()) {
            Some(id) => { p.insert("threadId".into(), Value::from(id)); p.insert("excludeTurns".into(), Value::from(true)); self.call("thread/resume", Value::Object(p))? }
            None => self.call("thread/start", Value::Object(p))?,
        };
        let Some(id) = r["thread"]["id"].as_str().filter(|x| !x.is_empty()) else { return Err(CodexError::new(ErrorKind::Protocol, "Codex opened a thread without an id")) };
        let mut st = self.inner.state.lock().unwrap();
        st.thread_id = Some(id.to_string());
        st.model = r["model"].as_str().unwrap_or_default().to_string();
        Ok(())
    }

    /// The thread's id, to resume it later.
    pub fn thread_id(&self) -> String { self.inner.state.lock().unwrap().thread_id.clone().unwrap_or_default() }
    /// The model Codex chose for the thread.
    pub fn model(&self) -> String { self.inner.state.lock().unwrap().model.clone() }
    /// The server's process id (the cmd.exe of a shim on Windows); 0 without a process.
    pub fn pid(&self) -> u32 { self.pid }
    /// The running turn, if any.
    pub fn active_turn(&self) -> Option<String> { self.inner.state.lock().unwrap().active_turn.clone() }
    /// True once the server's output has ended.
    pub fn exited(&self) -> bool { self.inner.state.lock().unwrap().exited }

    /// Sends a message: it steers the running turn, or starts a new one when none runs. `client_id` (Dispatch's message id)
    /// is sent as `clientUserMessageId` and refused if it was already sent; an empty id skips that check.
    pub fn send(&self, text: &str, client_id: &str) -> Result<Sent, CodexError> {
        if !client_id.is_empty() && !self.inner.state.lock().unwrap().sent.insert(client_id.to_string()) {
            return Err(CodexError::new(ErrorKind::Duplicate, format!("Message {client_id} was already sent to Codex")));
        }
        let r = self.deliver(text, client_id);
        // A message the server refused never arrived, so the caller may send it again; after a timeout it may have arrived.
        if let Err(e) = &r && !e.maybe_delivered() && !client_id.is_empty() { self.inner.state.lock().unwrap().sent.remove(client_id); }
        r
    }

    fn deliver(&self, text: &str, client_id: &str) -> Result<Sent, CodexError> {
        let thread = self.thread_id();
        let input = json!([{ "type": "text", "text": text, "text_elements": [] }]);
        if let Some(turn) = self.active_turn() {
            let mut p = json!({ "threadId": thread, "expectedTurnId": turn, "input": input });
            if !client_id.is_empty() { p["clientUserMessageId"] = client_id.into(); }
            match self.call("turn/steer", p) {
                Ok(r) => return Ok(Sent::Steered(r["turnId"].as_str().unwrap_or(&turn).to_string())),
                // Rejected after the turn ended: not delivered, so it opens the next turn. Rejected while it still runs: the caller decides.
                Err(e) if e.kind == ErrorKind::Rejected && self.wait_finished(&turn, STEER_SETTLE) => {}
                Err(e) => return Err(e),
            }
        }
        let mut p = json!({ "threadId": thread, "input": input, "cwd": self.inner.cwd });
        if !client_id.is_empty() { p["clientUserMessageId"] = client_id.into(); }
        if let Some(m) = &self.inner.model { p["model"] = m.as_str().into(); }
        if let Some(e) = &self.inner.effort { p["effort"] = e.as_str().into(); }
        let r = self.call("turn/start", p)?;
        let Some(id) = r["turn"]["id"].as_str().filter(|x| !x.is_empty()).map(String::from) else { return Err(CodexError::new(ErrorKind::Protocol, "Codex started a turn without an id")) };
        self.inner.turn_started(&id);
        Ok(Sent::Started(id))
    }

    /// Stops the running turn; nothing happens when none runs.
    pub fn interrupt(&self) -> Result<(), CodexError> {
        let Some(turn) = self.active_turn() else { return Ok(()) };
        self.call("turn/interrupt", json!({ "threadId": self.thread_id(), "turnId": turn })).map(|_| ())
    }

    /// One request and its answer. Never repeated by this client.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, CodexError> { self.inner.request(method, params) }

    /// True when the turn ends within `wait` (or already has).
    fn wait_finished(&self, turn: &str, wait: Duration) -> bool {
        let st = self.inner.state.lock().unwrap();
        let (st, _) = self.inner.changed.wait_timeout_while(st, wait, |s| !s.finished.contains(turn) && !s.exited).unwrap();
        st.finished.contains(turn)
    }

    /// Returns at once. Waiting requests fail now; a thread of its own closes standard input, gives the server a moment to
    /// leave, then ends its whole process tree.
    pub fn shutdown(&mut self) {
        if self.inner.closing.swap(true, Ordering::SeqCst) { return }
        self.inner.fail_pending(CodexError::new(ErrorKind::Closed, "Codex was shut down"));
        let inner = self.inner.clone();
        let pid = self.pid;
        std::thread::spawn(move || {
            inner.writer.lock().unwrap().take();
            let Some(mut c) = inner.child.lock().unwrap().take() else { return };
            let end = Instant::now() + EXIT_GRACE;
            let gone = loop { match c.try_wait() { Ok(Some(_)) => break true, Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(25)), _ => break false } };
            if !gone { js::kill_tree(pid); let _ = c.kill(); }
            let _ = c.wait();
        });
    }
}

impl Drop for CodexRpc {
    fn drop(&mut self) { self.shutdown(); }
}

impl Inner {
    fn write(&self, v: &Value) -> Result<(), CodexError> {
        let mut line = serde_json::to_string(v).map_err(|e| CodexError::new(ErrorKind::Protocol, e.to_string()))?;
        line.push('\n');
        let mut w = self.writer.lock().unwrap();
        let Some(w) = w.as_mut() else { return Err(CodexError::new(ErrorKind::Closed, "Codex is closed")) };
        w.write_all(line.as_bytes()).and_then(|_| w.flush()).map_err(|e| CodexError::new(ErrorKind::Closed, format!("Codex is not listening: {e}")))
    }

    fn request(&self, method: &str, params: Value) -> Reply {
        if self.closing.load(Ordering::SeqCst) { return Err(CodexError::new(ErrorKind::Closed, "Codex was shut down")) }
        if self.state.lock().unwrap().exited { return Err(CodexError::new(ErrorKind::Closed, "Codex app-server has exited")) }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);
        if let Err(e) = self.write(&json!({ "id": id, "method": method, "params": params })) { self.pending.lock().unwrap().remove(&id); return Err(e) }
        match rx.recv_timeout(self.timeout) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => { self.pending.lock().unwrap().remove(&id); Err(CodexError::new(ErrorKind::Timeout, format!("Codex did not answer {method} in {} s", self.timeout.as_secs()))) }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CodexError::new(ErrorKind::Closed, "Codex app-server has exited")),
        }
    }

    fn fail_pending(&self, e: CodexError) {
        for (_, tx) in self.pending.lock().unwrap().drain() { let _ = tx.send(Err(e.clone())); }
    }

    fn emit(&self, e: CodexEvent) { (self.on_event)(e); }

    /// Marks a turn as running, once; a turn already over is not opened again.
    fn turn_started(&self, id: &str) {
        let fresh = {
            let mut st = self.state.lock().unwrap();
            if st.finished.contains(id) { false } else { st.active_turn = Some(id.to_string()); st.started.insert(id.to_string()) }
        };
        if fresh { self.emit(CodexEvent::TurnStarted { turn_id: id.to_string() }); }
    }

    fn ours(&self, p: &Value) -> bool {
        let st = self.state.lock().unwrap();
        match (st.thread_id.as_deref(), p["threadId"].as_str()) { (Some(mine), Some(t)) => mine == t, _ => false }
    }

    fn on_message(&self, m: Value) {
        let method = m["method"].as_str().map(String::from);
        match (m.get("id").filter(|x| !x.is_null()), method) {
            (Some(id), Some(method)) => self.on_server_request(id.clone(), &method, &m["params"]),
            (Some(id), None) => {
                let Some(id) = id.as_i64() else { return };
                let Some(tx) = self.pending.lock().unwrap().remove(&id) else { return };
                let _ = tx.send(match m.get("error").filter(|e| !e.is_null()) { Some(e) => Err(CodexError::from_rpc(e)), None => Ok(m.get("result").cloned().unwrap_or(Value::Null)) });
            }
            (None, Some(method)) => self.on_notification(&method, &m["params"]),
            (None, None) => {}
        }
    }

    /// With `approvalPolicy: "never"` no approval should be asked. One that comes anyway is refused, never accepted, and reported.
    fn on_server_request(&self, id: Value, method: &str, params: &Value) {
        const WHY: &str = "Dispatch runs this agent without approvals; the request was refused.";
        let result = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => Some(json!({ "decision": "decline" })),
            "applyPatchApproval" | "execCommandApproval" => Some(json!({ "decision": { "denied": { "rejection": WHY } } })),
            "item/permissions/requestApproval" => Some(json!({ "permissions": {} })),
            "mcpServer/elicitation/request" => Some(json!({ "action": "decline" })),
            "item/tool/requestUserInput" => Some(json!({ "answers": {} })),
            _ => None,
        };
        let _ = match result {
            Some(result) => self.write(&json!({ "id": id, "result": result })),
            None => self.write(&json!({ "id": id, "error": { "code": -32601, "message": format!("Dispatch does not handle {method}") } })),
        };
        self.emit(CodexEvent::Refused { method: method.to_string(), params: params.clone() });
    }

    fn on_notification(&self, method: &str, p: &Value) {
        if method == "thread/tokenUsage/updated" && self.ours(p) { self.emit(CodexEvent::Usage(p["tokenUsage"].clone())); return; }
        if !matches!(method, "turn/started" | "turn/completed" | "item/started" | "item/completed" | "item/agentMessage/delta" | "error") || !self.ours(p) { return }
        let turn_id = p["turnId"].as_str().or_else(|| p["turn"]["id"].as_str()).unwrap_or_default().to_string();
        match method {
            "turn/started" => if !turn_id.is_empty() { self.turn_started(&turn_id) },
            "item/agentMessage/delta" => {
                let text = p["delta"].as_str().unwrap_or_default();
                if !text.is_empty() { self.emit(CodexEvent::Delta { turn_id, item_id: p["itemId"].as_str().unwrap_or_default().into(), text: text.into() }); }
            }
            "item/started" | "item/completed" => {
                let item = &p["item"];
                let started = method == "item/started";
                if item["type"] == "agentMessage" {
                    if started { return }
                    let item_id = item["id"].as_str().unwrap_or_default().to_string();
                    let text = item["text"].as_str().unwrap_or_default().to_string();
                    let phase = item["phase"].as_str().map(String::from);
                    {
                        let mut st = self.state.lock().unwrap();
                        if !item_id.is_empty() && !st.completed_items.insert(item_id.clone()) { return }
                        let is_final = phase.as_deref() == Some("final_answer");
                        let keep = st.last_message.get(&turn_id).is_none_or(|(_, was_final)| is_final || !was_final);
                        if keep && !text.is_empty() { st.last_message.insert(turn_id.clone(), (text.clone(), is_final)); }
                    }
                    self.emit(CodexEvent::AgentMessage { turn_id, item_id, text, phase });
                } else {
                    if !started && let Some(id) = item["id"].as_str() && !self.state.lock().unwrap().completed_items.insert(id.to_string()) { return }
                    self.emit(CodexEvent::Item { turn_id, started, item: item.clone() });
                }
            }
            "error" => {
                let tid = (!turn_id.is_empty()).then_some(turn_id);
                self.emit(CodexEvent::Error { turn_id: tid, error: CodexError::from_turn(&p["error"]), will_retry: p["willRetry"].as_bool().unwrap_or(false) });
            }
            "turn/completed" => {
                if turn_id.is_empty() { return }
                let turn = &p["turn"];
                let final_text = {
                    let mut st = self.state.lock().unwrap();
                    if !st.finished.insert(turn_id.clone()) { return }
                    st.started.remove(&turn_id);
                    if st.active_turn.as_deref() == Some(&turn_id) { st.active_turn = None; }
                    st.completed_items.clear();
                    st.last_message.remove(&turn_id).map(|(t, _)| t)
                };
                self.changed.notify_all();
                // Codex may list the turn's items here too; they answer when the stream said nothing.
                let final_text = final_text.or_else(|| turn["items"].as_array()?.iter().rev().find(|i| i["type"] == "agentMessage").and_then(|i| i["text"].as_str()).filter(|t| !t.is_empty()).map(String::from));
                let error = turn.get("error").filter(|e| !e.is_null()).map(CodexError::from_turn);
                self.emit(CodexEvent::TurnCompleted { turn_id, status: turn["status"].as_str().unwrap_or("completed").to_string(), final_text, error });
            }
            _ => {}
        }
    }

    /// The server's output has ended: every waiting request fails and the exit is reported once.
    fn on_eof(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.exited = true;
            st.active_turn = None;
        }
        self.changed.notify_all();
        let expected = self.closing.load(Ordering::SeqCst);
        self.fail_pending(CodexError::new(ErrorKind::Closed, if expected { "Codex was shut down" } else { "Codex app-server has exited" }));
        let mut code = None;
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            // After shutdown its own thread holds the process and reaps it; the code is then not known here.
            let Ok(mut child) = self.child.try_lock() else { if Instant::now() < end { std::thread::sleep(Duration::from_millis(25)); continue } break };
            let Some(c) = child.as_mut() else { break };
            match c.try_wait() {
                Ok(Some(s)) => { code = s.code(); break }
                Ok(None) if Instant::now() < end => { drop(child); std::thread::sleep(Duration::from_millis(25)); }
                _ => break,
            }
        }
        let stderr_tail = self.stderr.lock().unwrap().clone();
        self.emit(CodexEvent::Exited { code, stderr_tail, expected });
    }
}

fn read_loop(inner: Arc<Inner>, reader: impl Read) {
    let mut r = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match r.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim();
                if text.is_empty() { continue }
                // Anything that is not a JSON object (a stray log line) is skipped.
                if let Ok(m @ Value::Object(_)) = serde_json::from_str::<Value>(text) { inner.on_message(m); }
            }
        }
    }
    inner.on_eof();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::PipeWriter;

    /// A scripted app-server on in-memory pipes. `script` sees every client message and the server's writer.
    struct Fake { log: Arc<Mutex<Vec<Value>>>, events: Arc<Mutex<Vec<CodexEvent>>>, to_client: Arc<Mutex<Option<PipeWriter>>> }

    fn send(w: &Arc<Mutex<Option<PipeWriter>>>, v: Value) {
        if let Some(w) = w.lock().unwrap().as_mut() { let _ = writeln!(w, "{v}"); let _ = w.flush(); }
    }

    fn account(kind: Option<&str>) -> Value {
        match kind { Some("chatgpt") => json!({ "account": { "type": "chatgpt", "email": "someone@example.com", "planType": "plus" }, "requiresOpenaiAuth": true }), Some(k) => json!({ "account": { "type": k }, "requiresOpenaiAuth": true }), None => json!({ "account": null, "requiresOpenaiAuth": true }) }
    }

    /// The usual answers: a signed-in ChatGPT account, thread `th-1`, turns `turn-1`, `turn-2` ...; `extra` may answer first.
    fn fake(cfg: &CodexRpcConfig, account_kind: Option<&'static str>, extra: impl Fn(&Value, &Arc<Mutex<Option<PipeWriter>>>) -> bool + Send + 'static) -> (Result<CodexRpc, CodexError>, Fake) {
        let (client_r, server_w) = std::io::pipe().unwrap();
        let (server_r, client_w) = std::io::pipe().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let to_client = Arc::new(Mutex::new(Some(server_w)));
        let (l, w) = (log.clone(), to_client.clone());
        std::thread::spawn(move || {
            let mut turns = 0;
            for line in BufReader::new(server_r).lines() {
                let Ok(line) = line else { break };
                let m: Value = serde_json::from_str(&line).unwrap();
                l.lock().unwrap().push(m.clone());
                if extra(&m, &w) { continue }
                let id = m["id"].clone();
                let result = match m["method"].as_str() {
                    Some("initialize") => json!({ "userAgent": "fake", "codexHome": "/tmp", "platformFamily": "unix", "platformOs": "linux" }),
                    Some("account/read") => account(account_kind),
                    Some("thread/start") | Some("thread/resume") => json!({ "thread": { "id": m["params"]["threadId"].as_str().unwrap_or("th-1") }, "model": "gpt-test" }),
                    Some("turn/start") => { turns += 1; json!({ "turn": { "id": format!("turn-{turns}"), "items": [], "status": "inProgress" } }) }
                    Some("turn/steer") => json!({ "turnId": m["params"]["expectedTurnId"] }),
                    Some("turn/interrupt") => json!({}),
                    _ => continue,
                };
                send(&w, json!({ "id": id, "result": result }));
            }
        });
        let ev = events.clone();
        let rpc = CodexRpc::connect(client_r, client_w, None, Arc::new(Mutex::new(String::new())), cfg, Box::new(move |e| ev.lock().unwrap().push(e)), 0);
        (rpc, Fake { log, events, to_client })
    }

    fn cfg() -> CodexRpcConfig {
        let mut c = CodexRpcConfig::new(Spec { file: "codex".into(), args: vec![], env: None }, "/work");
        c.request_timeout = Duration::from_secs(5);
        c
    }

    fn methods(f: &Fake) -> Vec<String> { f.log.lock().unwrap().iter().filter_map(|m| m["method"].as_str().map(String::from)).collect() }
    fn last(f: &Fake, method: &str) -> Value { f.log.lock().unwrap().iter().rev().find(|m| m["method"] == method).cloned().unwrap_or(Value::Null) }
    fn wait_for(f: &Fake, ok: impl Fn(&[CodexEvent]) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end { if ok(&f.events.lock().unwrap()) { return true } std::thread::sleep(Duration::from_millis(10)); }
        false
    }

    #[test]
    fn start_signs_in_and_opens_an_auto_approved_thread() {
        let mut c = cfg();
        c.model = Some("gpt-6.1-sol".into());
        c.developer_instructions = Some("You are boss.".into());
        c.config = Some(json!({ "mcp_servers": { "dispatch": mcp_server("dispatch", &["mcp".into()], &[("A".into(), "1".into())]) } }));
        let (rpc, f) = fake(&c, Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        assert_eq!(rpc.thread_id(), "th-1");
        assert_eq!(rpc.model(), "gpt-test");
        assert_eq!(methods(&f), ["initialize", "initialized", "account/read", "thread/start"]);
        let init = last(&f, "initialize");
        assert_eq!(init["params"]["clientInfo"]["name"], "dispatch");
        assert!(init.get("jsonrpc").is_none());
        assert!(last(&f, "initialized").get("id").is_none());
        let p = &last(&f, "thread/start")["params"];
        assert_eq!(p["approvalPolicy"], "never");
        assert_eq!(p["sandbox"], "danger-full-access");
        assert_eq!(p["developerInstructions"], "You are boss.");
        assert_eq!(p["model"], "gpt-6.1-sol");
        assert_eq!(p["cwd"], "/work");
        assert_eq!(p["config"]["mcp_servers"]["dispatch"]["args"][0], "mcp");
        assert_eq!(p["config"]["mcp_servers"]["dispatch"]["env"]["A"], "1");
    }

    #[test]
    fn api_key_or_no_account_is_refused() {
        for kind in [Some("apiKey"), None] {
            let (rpc, f) = fake(&cfg(), kind, |_, _| false);
            let e = rpc.err().unwrap();
            assert_eq!(e.kind, ErrorKind::NotSignedIn);
            assert!(!methods(&f).contains(&"thread/start".to_string()));
        }
    }

    #[test]
    fn resume_opens_the_old_thread_without_its_history() {
        let mut c = cfg();
        c.resume_thread_id = Some("th-old".into());
        let (rpc, f) = fake(&c, Some("chatgpt"), |_, _| false);
        assert_eq!(rpc.unwrap().thread_id(), "th-old");
        let p = &last(&f, "thread/resume")["params"];
        assert_eq!(p["threadId"], "th-old");
        assert_eq!(p["excludeTurns"], true);
        assert_eq!(p["approvalPolicy"], "never");
    }

    #[test]
    fn first_message_starts_a_turn_and_the_next_steers_it() {
        let mut c = cfg();
        c.effort = Some("high".into());
        let (rpc, f) = fake(&c, Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        assert_eq!(rpc.send("hello", "m1").unwrap(), Sent::Started("turn-1".into()));
        let p = &last(&f, "turn/start")["params"];
        assert_eq!(p["threadId"], "th-1");
        assert_eq!(p["effort"], "high");
        assert_eq!(p["clientUserMessageId"], "m1");
        assert_eq!(p["input"][0]["text"], "hello");
        assert_eq!(rpc.active_turn().as_deref(), Some("turn-1"));
        assert_eq!(rpc.send("also this", "m2").unwrap(), Sent::Steered("turn-1".into()));
        let p = &last(&f, "turn/steer")["params"];
        assert_eq!(p["expectedTurnId"], "turn-1");
        assert_eq!(p["clientUserMessageId"], "m2");
        assert!(wait_for(&f, |e| e.iter().filter(|e| matches!(e, CodexEvent::TurnStarted { .. })).count() == 1));
    }

    #[test]
    fn interleaved_reports_and_user_correction_across_resume() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        rpc.send("request", "u1").unwrap();
        for id in ["a-progress", "b-progress", "u-correction", "b-final"] {
            assert_eq!(rpc.send(id, id).unwrap(), Sent::Steered("turn-1".into()));
        }
        send(&f.to_client, json!({"method":"turn/completed","params":{"threadId":"th-1",
            "turn":{"id":"turn-1","status":"completed","items":[]}}}));
        assert!(wait_for(&f, |events| events.iter().any(|e| matches!(e, CodexEvent::TurnCompleted { .. }))));
        let mut c = cfg();
        c.resume_thread_id = Some(rpc.thread_id());
        drop(rpc);
        let (rpc, g) = fake(&c, Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        rpc.send("late report", "a-final").unwrap();
        assert_eq!(rpc.send("late report", "a-final").unwrap_err().kind, ErrorKind::Duplicate);
        let mut ids = Vec::new();
        for server in [&f, &g] {
            for msg in server.log.lock().unwrap().iter() {
                if let Some(id) = msg["params"]["clientUserMessageId"].as_str() {
                    ids.push(id.to_owned());
                }
            }
        }
        assert_eq!(ids, ["u1","a-progress","b-progress","u-correction","b-final","a-final"]);
        assert_eq!(last(&g,"thread/resume")["params"]["threadId"], "th-1");
    }

    #[test]
    fn the_same_message_is_never_sent_twice() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        rpc.send("hello", "m1").unwrap();
        let before = f.log.lock().unwrap().len();
        assert_eq!(rpc.send("hello", "m1").unwrap_err().kind, ErrorKind::Duplicate);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(f.log.lock().unwrap().len(), before);
    }

    #[test]
    fn stream_and_completion_report_the_final_answer_once() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        rpc.send("hi", "m1").unwrap();
        let w = f.to_client.clone();
        send(&w, json!({ "method": "turn/started", "params": { "threadId": "th-1", "turn": { "id": "turn-1", "items": [], "status": "inProgress" } } }));
        send(&w, json!({ "method": "item/agentMessage/delta", "params": { "threadId": "th-1", "turnId": "turn-1", "itemId": "a1", "delta": "Wor" } }));
        send(&w, json!({ "method": "item/agentMessage/delta", "params": { "threadId": "other", "turnId": "x", "itemId": "z", "delta": "subagent" } }));
        let note = json!({ "method": "item/completed", "params": { "threadId": "th-1", "turnId": "turn-1", "completedAtMs": 1, "item": { "type": "agentMessage", "id": "a0", "text": "Looking.", "phase": "commentary" } } });
        send(&w, note);
        let done = json!({ "method": "item/completed", "params": { "threadId": "th-1", "turnId": "turn-1", "completedAtMs": 2, "item": { "type": "agentMessage", "id": "a1", "text": "Working.", "phase": "final_answer" } } });
        send(&w, done.clone());
        send(&w, done);
        send(&w, json!({ "method": "item/completed", "params": { "threadId": "th-1", "turnId": "turn-1", "completedAtMs": 3, "item": { "type": "commandExecution", "id": "c1", "command": "ls", "status": "completed" } } }));
        send(&w, json!({ "method": "turn/completed", "params": { "threadId": "th-1", "turn": { "id": "turn-1", "items": [], "status": "completed" } } }));
        send(&w, json!({ "method": "turn/completed", "params": { "threadId": "th-1", "turn": { "id": "turn-1", "items": [], "status": "completed" } } }));
        assert!(wait_for(&f, |e| e.iter().any(|e| matches!(e, CodexEvent::TurnCompleted { .. }))));
        std::thread::sleep(Duration::from_millis(50));
        let ev = f.events.lock().unwrap();
        let deltas: Vec<_> = ev.iter().filter_map(|e| if let CodexEvent::Delta { text, .. } = e { Some(text.clone()) } else { None }).collect();
        assert_eq!(deltas, ["Wor"]);
        assert_eq!(ev.iter().filter(|e| matches!(e, CodexEvent::AgentMessage { .. })).count(), 2);
        assert_eq!(ev.iter().filter(|e| matches!(e, CodexEvent::Item { .. })).count(), 1);
        let done: Vec<_> = ev.iter().filter_map(|e| if let CodexEvent::TurnCompleted { final_text, status, .. } = e { Some((final_text.clone(), status.clone())) } else { None }).collect();
        assert_eq!(done, [(Some("Working.".to_string()), "completed".to_string())]);
        drop(ev);
        assert_eq!(rpc.active_turn(), None);
        // The next message starts a fresh turn.
        assert_eq!(rpc.send("next", "m2").unwrap(), Sent::Started("turn-2".into()));
    }

    #[test]
    fn failed_turn_reports_its_error() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        rpc.send("hi", "m1").unwrap();
        let w = f.to_client.clone();
        send(&w, json!({ "method": "error", "params": { "threadId": "th-1", "turnId": "turn-1", "willRetry": false, "error": { "message": "Usage limit reached", "codexErrorInfo": "usageLimitExceeded" } } }));
        send(&w, json!({ "method": "turn/completed", "params": { "threadId": "th-1", "turn": { "id": "turn-1", "items": [], "status": "failed", "error": { "message": "Usage limit reached", "codexErrorInfo": "usageLimitExceeded" } } } }));
        assert!(wait_for(&f, |e| e.iter().any(|e| matches!(e, CodexEvent::TurnCompleted { .. }))));
        let ev = f.events.lock().unwrap();
        assert!(ev.iter().any(|e| matches!(e, CodexEvent::Error { will_retry: false, error, .. } if error.info == Some(json!("usageLimitExceeded")))));
        assert!(ev.iter().any(|e| matches!(e, CodexEvent::TurnCompleted { status, error: Some(_), final_text: None, .. } if status == "failed")));
    }

    #[test]
    fn unexpected_approvals_are_refused_and_reported() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let _rpc = rpc.unwrap();
        let w = f.to_client.clone();
        send(&w, json!({ "id": 900, "method": "item/commandExecution/requestApproval", "params": { "threadId": "th-1", "turnId": "turn-1", "itemId": "c1", "command": "rm -rf x" } }));
        send(&w, json!({ "id": 901, "method": "item/fileChange/requestApproval", "params": { "threadId": "th-1", "turnId": "turn-1", "itemId": "f1" } }));
        send(&w, json!({ "id": 902, "method": "execCommandApproval", "params": {} }));
        send(&w, json!({ "id": 903, "method": "item/permissions/requestApproval", "params": {} }));
        send(&w, json!({ "id": 904, "method": "account/chatgptAuthTokens/refresh", "params": {} }));
        let end = Instant::now() + Duration::from_secs(5);
        let answers = loop {
            let a: Vec<Value> = f.log.lock().unwrap().iter().filter(|m| m["id"].as_i64().is_some_and(|i| i >= 900)).cloned().collect();
            if a.len() == 5 || Instant::now() > end { break a }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(answers[0], json!({ "id": 900, "result": { "decision": "decline" } }));
        assert_eq!(answers[1], json!({ "id": 901, "result": { "decision": "decline" } }));
        assert!(answers[2]["result"]["decision"]["denied"]["rejection"].is_string());
        assert_eq!(answers[3], json!({ "id": 903, "result": { "permissions": {} } }));
        assert_eq!(answers[4]["error"]["code"], -32601);
        assert!(!f.log.lock().unwrap().iter().any(|m| m.to_string().contains("\"accept\"") || m.to_string().contains("\"approved\"")));
        assert!(wait_for(&f, |e| e.iter().filter(|e| matches!(e, CodexEvent::Refused { .. })).count() == 5));
        assert!(f.events.lock().unwrap().iter().any(|e| matches!(e, CodexEvent::Refused { method, params } if method == "item/commandExecution/requestApproval" && params["command"] == "rm -rf x")));
    }

    #[test]
    fn chatgpt_and_openai_are_forced_over_the_callers_config() {
        let mut c = cfg();
        c.config = Some(json!({ "model_provider": "ollama", "forced_login_method": "api", "mcp_servers": {} }));
        let (rpc, f) = fake(&c, Some("chatgpt"), |_, _| false);
        let _rpc = rpc.unwrap();
        let p = &last(&f, "thread/start")["params"];
        assert_eq!(p["modelProvider"], "openai");
        assert_eq!(p["config"]["model_provider"], "openai");
        assert_eq!(p["config"]["forced_login_method"], "chatgpt");
        assert!(p["config"]["mcp_servers"].is_object());
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let _rpc = rpc.unwrap();
        assert_eq!(last(&f, "thread/start")["params"]["config"], json!({ "forced_login_method": "chatgpt", "model_provider": "openai" }));
    }

    #[test]
    fn shutdown_returns_at_once_and_fails_waiting_requests() {
        let mut c = cfg();
        c.request_timeout = Duration::from_secs(30);
        let (rpc, f) = fake(&c, Some("chatgpt"), |m, _| m["method"] == "turn/start");
        let rpc = Arc::new(Mutex::new(Some(rpc.unwrap())));
        let inner = rpc.lock().unwrap().as_ref().unwrap().inner.clone();
        let waiting = std::thread::spawn(move || inner.request("turn/start", json!({})));
        let end = Instant::now() + Duration::from_secs(5);
        while !methods(&f).contains(&"turn/start".to_string()) && Instant::now() < end { std::thread::sleep(Duration::from_millis(10)); }
        let t = Instant::now();
        drop(rpc.lock().unwrap().take());
        assert!(t.elapsed() < Duration::from_millis(500));
        assert_eq!(waiting.join().unwrap().unwrap_err().kind, ErrorKind::Closed);
    }

    #[test]
    fn steer_refused_after_the_turn_ended_starts_the_next_turn() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |m, w| {
            if m["method"] != "turn/steer" { return false }
            // The turn ends just as the steer arrives: the server refuses it, then reports the end.
            send(w, json!({ "id": m["id"], "error": { "code": -32600, "message": "no active turn to steer" } }));
            send(w, json!({ "method": "turn/completed", "params": { "threadId": "th-1", "turn": { "id": "turn-1", "items": [], "status": "completed" } } }));
            true
        });
        let rpc = rpc.unwrap();
        rpc.send("one", "m1").unwrap();
        assert_eq!(rpc.send("two", "m2").unwrap(), Sent::Started("turn-2".into()));
        assert_eq!(methods(&f).iter().filter(|m| *m == "turn/steer").count(), 1);
        assert_eq!(last(&f, "turn/start")["params"]["clientUserMessageId"], "m2");
    }

    #[test]
    fn steer_refused_while_the_turn_runs_is_returned_and_can_be_sent_again() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |m, w| {
            if m["method"] != "turn/steer" { return false }
            send(w, json!({ "id": m["id"], "error": { "code": -32600, "message": "turn is not steerable", "data": { "activeTurnNotSteerable": { "turnKind": "review" } } } }));
            true
        });
        let rpc = rpc.unwrap();
        rpc.send("one", "m1").unwrap();
        let e = rpc.send("two", "m2").unwrap_err();
        assert_eq!(e.kind, ErrorKind::Rejected);
        assert_eq!(e.rpc_code, Some(-32600));
        assert!(!e.maybe_delivered());
        assert_eq!(methods(&f).iter().filter(|m| *m == "turn/start").count(), 1);
        // Not delivered, so the id is free again.
        assert_ne!(rpc.send("two", "m2").map_err(|e| e.kind).err(), Some(ErrorKind::Duplicate));
    }

    #[test]
    fn a_timeout_is_not_retried_and_keeps_the_id_reserved() {
        let mut c = cfg();
        c.request_timeout = Duration::from_millis(300);
        let (rpc, f) = fake(&c, Some("chatgpt"), |m, _| m["method"] == "turn/start");
        let rpc = rpc.unwrap();
        let e = rpc.send("hello", "m1").unwrap_err();
        assert_eq!(e.kind, ErrorKind::Timeout);
        assert!(e.maybe_delivered());
        assert_eq!(rpc.send("hello", "m1").unwrap_err().kind, ErrorKind::Duplicate);
        assert_eq!(methods(&f).iter().filter(|m| *m == "turn/start").count(), 1);
    }

    #[test]
    fn server_exit_fails_waiting_requests_and_is_reported() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |m, w| {
            if m["method"] != "turn/start" { return false }
            w.lock().unwrap().take();
            true
        });
        let rpc = rpc.unwrap();
        assert_eq!(rpc.send("hello", "m1").unwrap_err().kind, ErrorKind::Closed);
        assert_eq!(rpc.send("hello", "m1").unwrap_err().kind, ErrorKind::Duplicate);
        assert!(wait_for(&f, |e| e.iter().any(|e| matches!(e, CodexEvent::Exited { expected: false, .. }))));
        assert!(rpc.exited());
        assert_eq!(rpc.send("again", "m2").unwrap_err().kind, ErrorKind::Closed);
    }

    #[test]
    fn interrupt_names_the_running_turn() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |_, _| false);
        let rpc = rpc.unwrap();
        rpc.interrupt().unwrap();
        assert!(!methods(&f).contains(&"turn/interrupt".to_string()));
        rpc.send("hello", "m1").unwrap();
        rpc.interrupt().unwrap();
        let p = &last(&f, "turn/interrupt")["params"];
        assert_eq!((p["threadId"].as_str(), p["turnId"].as_str()), (Some("th-1"), Some("turn-1")));
    }

    #[test]
    fn stray_lines_are_skipped() {
        let (rpc, f) = fake(&cfg(), Some("chatgpt"), |m, w| {
            if m["method"] != "turn/start" { return false }
            if let Some(w) = w.lock().unwrap().as_mut() { let _ = writeln!(w, "WARN something on stdout"); let _ = writeln!(w); }
            send(w, json!({ "id": m["id"], "result": { "turn": { "id": "turn-9", "items": [], "status": "inProgress" } } }));
            true
        });
        assert_eq!(rpc.unwrap().send("hello", "").unwrap(), Sent::Started("turn-9".into()));
        drop(f);
    }

    /// The real server on this computer: start, ChatGPT check, a thread, shutdown. Needs `codex login`. It never starts a turn,
    /// so it spends nothing on the account.
    #[test]
    #[ignore]
    fn real_codex_app_server_opens_a_thread() {
        let spec = super::super::providers::resolve_command("codex").expect("codex on PATH");
        let mut c = CodexRpcConfig::new(spec, std::env::temp_dir());
        c.request_timeout = Duration::from_secs(60);
        let mut rpc = CodexRpc::start(c, |_| {}).expect("codex app-server");
        assert!(!rpc.thread_id().is_empty());
        assert!(rpc.pid() > 0);
        rpc.shutdown();
    }
}
