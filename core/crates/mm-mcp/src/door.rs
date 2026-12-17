//! Whether programs are answered, and at which port, where that is a person's own to choose: an app with no port
//! opens one for them alone once its person says so. Off until then.

use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Problem};
use serde_json::{Value, json};

use crate::ports::DoorDocument;

/// The port where none was chosen: one past the server's own, which a person may run on the same machine.
pub const USUAL_PORT: u16 = 8722;
/// The lowest port there is to choose: those below it are the system's.
pub const LOWEST_PORT: u16 = 1024;
/// What is kept isn't a choice: no door opens by it, and the next choice takes its place.
const UNREADABLE: Fault = Fault::new("DoorUnreadable");

/// What a person chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub on: bool,
    pub port: u16,
}

impl Default for Choice {
    fn default() -> Choice {
        Choice { on: false, port: USUAL_PORT }
    }
}

impl Choice {
    /// This choice with what a person changes of it. A port programs can't be given is refused.
    pub fn changed(self, on: Option<bool>, port: Option<i64>) -> Result<Choice, Problem> {
        let port = match port {
            Some(port) => u16::try_from(port)
                .ok()
                .filter(|port| *port >= LOWEST_PORT)
                .ok_or_else(|| Problem::refused(format!("A port is a number from {LOWEST_PORT} to {}.", u16::MAX)))?,
            None => self.port,
        };
        Ok(Choice { on: on.unwrap_or(self.on), port })
    }
}

/// The choice as it is kept, read afresh each time.
#[derive(Clone, Debug)]
pub struct Door {
    kept: Arc<dyn DoorDocument>,
}

impl Door {
    pub fn new(kept: Arc<dyn DoorDocument>) -> Door {
        Door { kept }
    }

    pub fn choice(&self) -> Result<Choice, Fault> {
        let Some(text) = self.kept.chosen()? else { return Ok(Choice::default()) };
        let kept: Value = serde_json::from_str(&text).map_err(|_| UNREADABLE)?;
        let port = kept.get("port").and_then(Value::as_u64).and_then(|port| u16::try_from(port).ok());
        match (kept.get("on").and_then(Value::as_bool), port) {
            (Some(on), Some(port)) if port >= LOWEST_PORT => Ok(Choice { on, port }),
            _ => Err(UNREADABLE),
        }
    }

    pub fn choose(&self, choice: Choice) -> Result<(), Failure> {
        Ok(self.kept.choose(&json!({"on": choice.on, "port": choice.port}).to_string())?)
    }
}
