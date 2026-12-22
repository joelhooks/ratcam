//! The ratcam command catalogue: the single source of truth for every editor action.
//!
//! Every action (a slider move, a wardrobe click, an agent's call over the socket, a CLI
//! batch) is a named [`Command`] with typed params and results whose JSON Schemas derive from the
//! Rust types, a description, and an [`Effect`] label. The editor UI is just one client:
//! it calls [`Session::call`] like everything else.
//!
//! * `read`: pure query or render.
//! * `edit`: changes editor state; undoable unless the descriptor says `undoable: false`
//!   (camera and display changes).
//! * `files`: reads or writes the fits library or outfits on disk.
//! * `live`: changes what goes out on the camera (`ratcam live`).

pub mod booth;
pub mod catalogue;
pub mod cli;
pub mod control;
pub mod data;
pub mod live;
pub mod render;
pub mod session;

pub use session::{CallOpts, Model, Session, Source};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Read,
    Edit,
    Files,
    Live,
}

/// A command error with a stable code, a message and, where one exists, a fix.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CmdError {
    /// unknown_command | invalid_params | not_found | conflict | locked | requires | io | failed
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl CmdError {
    pub fn new(code: &str, message: impl Into<String>) -> CmdError {
        CmdError { code: code.into(), message: message.into(), hint: None }
    }
    pub fn hint(mut self, h: impl Into<String>) -> CmdError {
        self.hint = Some(h.into());
        self
    }
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)?;
        if let Some(h) = &self.hint {
            write!(f, " (hint: {h})")?;
        }
        Ok(())
    }
}

pub type CmdResult<T> = Result<T, CmdError>;

type Handler = Box<dyn Fn(&mut Session, Value) -> CmdResult<Value> + Send + Sync>;

/// One catalogue entry.
pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub effect: Effect,
    pub undoable: bool,
    pub params_schema: fn() -> schemars::Schema,
    pub result_schema: fn() -> schemars::Schema,
    pub run: Handler,
}

/// What `commands.list` / `commands.describe` return for one command.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CommandInfo {
    pub name: String,
    pub description: String,
    pub effect: Effect,
    pub undoable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_schema: Option<Value>,
}

impl Command {
    pub fn info(&self, schemas: bool) -> CommandInfo {
        CommandInfo {
            name: self.name.into(),
            description: self.description.into(),
            effect: self.effect,
            undoable: self.undoable,
            params_schema: schemas.then(|| serde_json::to_value((self.params_schema)()).unwrap_or(Value::Null)),
            result_schema: schemas.then(|| serde_json::to_value((self.result_schema)()).unwrap_or(Value::Null)),
        }
    }
}

/// Build a typed command: params `P` and result `R` give the schemas.
pub fn command<P, R>(
    name: &'static str,
    effect: Effect,
    undoable: bool,
    description: &'static str,
    f: fn(&mut Session, P) -> CmdResult<R>,
) -> Command
where
    P: for<'de> Deserialize<'de> + JsonSchema + 'static,
    R: Serialize + JsonSchema + 'static,
{
    Command {
        name,
        description,
        effect,
        undoable,
        params_schema: || schemars::schema_for!(P),
        result_schema: || schemars::schema_for!(R),
        run: Box::new(move |s, v| {
            let v = if v.is_null() { Value::Object(Default::default()) } else { v };
            let bad = |e: String| CmdError::new("invalid_params", format!("{name}: {e}")).hint(format!("ratcam commands describe {name}"));
            // serde would read a list as the fields in order.
            if !v.is_object() {
                return Err(bad("params must be an object".into()));
            }
            let p: P = serde_json::from_value(v).map_err(|e| bad(e.to_string()))?;
            let r = f(s, p)?;
            serde_json::to_value(r).map_err(|e| CmdError::new("failed", e.to_string()))
        }),
    }
}
