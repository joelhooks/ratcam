//! The running editor's control socket: newline-delimited JSON-RPC 2.0 over a Unix socket
//! in a per-user runtime directory (0700), socket file 0600.
//!
//! Request:  {"jsonrpc":"2.0","id":1,"method":"rig.set","params":{"gaze_yaw":20}}
//! Response: {"jsonrpc":"2.0","id":1,"result":{...}}
//!       or  {"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"...","data":{"code":"conflict","message":"...","hint":"..."}}}
//! Every catalogue command is a method; `batch` takes {"commands":[{command, params}]}.

use crate::CmdError;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;

/// `$RATCAM_SOCKET`, else `$XDG_RUNTIME_DIR/ratcam/td.sock`, else `$TMPDIR/ratcam/td.sock`
/// (per-user on macOS), else `/tmp/ratcam-$USER/td.sock`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("RATCAM_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR") {
        PathBuf::from(d).join("ratcam")
    } else if let Some(d) = std::env::var_os("TMPDIR").filter(|_| cfg!(target_os = "macos")) {
        PathBuf::from(d).join("ratcam")
    } else {
        PathBuf::from(format!("/tmp/ratcam-{}", std::env::var("USER").unwrap_or_else(|_| "user".into())))
    };
    dir.join("td.sock")
}

/// One request handed to the UI thread, with where to send the reply.
pub struct Request {
    pub method: String,
    pub params: Value,
    pub reply: mpsc::Sender<Result<Value, CmdError>>,
}

/// Bind the socket and serve requests on background threads. Each request goes to `tx`;
/// `wake` nudges the UI to drain it. Returns the path, or why it couldn't bind.
pub fn serve(tx: mpsc::Sender<Request>, wake: impl Fn() + Send + Sync + 'static) -> Result<PathBuf, String> {
    let path = socket_path();
    let dir = path.parent().ok_or("socket path has no parent")?.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", dir.display()))?;
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            return Err(format!("another editor already serves {}", path.display()));
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(|e| format!("{}: {e}", path.display()))?;
    let wake = std::sync::Arc::new(wake);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let tx = tx.clone();
            let wake = wake.clone();
            std::thread::spawn(move || handle(conn, tx, &*wake));
        }
    });
    Ok(path)
}

fn handle(conn: UnixStream, tx: mpsc::Sender<Request>, wake: &(dyn Fn() + Send + Sync)) {
    let Ok(mut out) = conn.try_clone() else { return };
    let reader = BufReader::new(conn);
    for line in reader.lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Err(e) => json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {e}")}}),
            Ok(req) => {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("").to_string();
                let params = req.get("params").cloned().unwrap_or(Value::Null);
                let (rtx, rrx) = mpsc::channel();
                if tx.send(Request { method, params, reply: rtx }).is_err() {
                    return;
                }
                wake();
                match rrx.recv_timeout(std::time::Duration::from_secs(30)) {
                    Ok(Ok(v)) => json!({"jsonrpc":"2.0","id":id,"result":v}),
                    Ok(Err(e)) => {
                        let code = if e.code == "unknown_command" { -32601 } else if e.code == "invalid_params" { -32602 } else { -32000 };
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":e.to_string(),"data":e}})
                    }
                    Err(_) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32001,"message":"editor didn't answer in 30 s"}}),
                }
            }
        };
        if writeln!(out, "{resp}").is_err() {
            return;
        }
    }
}

/// A connected client.
pub struct Client {
    stream: BufReader<UnixStream>,
    next: u64,
}

impl Client {
    pub fn connect() -> Option<Client> {
        UnixStream::connect(socket_path()).ok().map(|s| Client { stream: BufReader::new(s), next: 1 })
    }
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, CmdError> {
        let id = self.next;
        self.next += 1;
        let req = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let io = |e: std::io::Error| CmdError::new("io", format!("socket: {e}"));
        writeln!(self.stream.get_mut(), "{req}").map_err(io)?;
        let mut line = String::new();
        self.stream.read_line(&mut line).map_err(io)?;
        let v: Value = serde_json::from_str(&line).map_err(|e| CmdError::new("io", format!("bad reply: {e}")))?;
        if let Some(r) = v.get("result") {
            return Ok(r.clone());
        }
        let err = v.get("error").cloned().unwrap_or(Value::Null);
        if let Some(data) = err.get("data").and_then(|d| serde_json::from_value::<CmdError>(d.clone()).ok()) {
            return Err(data);
        }
        Err(CmdError::new("failed", err.get("message").and_then(|m| m.as_str()).unwrap_or("unknown error")))
    }
}
