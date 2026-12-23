//! The Message Batches API (`messages.batches`), as the SDK's adapter calls it: a batch created and never sent again,
//! asked whether it has ended, its results read as JSON lines once it has, and removed.
//!
//! Every call goes where `ClaudeApi::call` sends one, with the same key, TLS and bounds. A batch's results are read
//! once the batch names a `results_url`, where it names them, as the SDK does: a gateway whose URL has a path may
//! serve them anywhere on its host. The SDK fetches that URL with the key wherever it points; this never sends the key
//! anywhere but the endpoint it was given for, so a `results_url` on another scheme, host or port, or one a base URL
//! couldn't be (`ai_provider::base_url`: plain HTTP off this machine, a user, a query), is read where the API serves
//! results under the endpoint's own base instead. A batch's id goes into the path percent-encoded, and one that would
//! name another path is refused unsent.

use mm_assistant::ports::{BatchResult, ModelError, Prompt};
use serde_json::{Value, json};

use crate::{BINARY, Call, ClaudeApi, Endpoint, JSON, parsed, wire};

/// Where the batches hang from.
const BATCHES: &str = "/v1/messages/batches";

/// `id` as one segment of a path: every byte but a letter, a digit and `-._~` percent-encoded. None for an id that is
/// empty or a dot-segment, which would name another path; the SDK refuses those too.
pub fn segment(id: &str) -> Option<String> {
    if id.is_empty() || id == "." || id == ".." {
        return None;
    }
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(out)
}

/// The path of the batch `id`, and what comes after it.
fn path(id: &str, after: &str) -> Result<String, ModelError> {
    match segment(id) {
        Some(segment) => Ok(format!("{BATCHES}/{segment}{after}")),
        None => Err(ModelError::new("Claude API failed: no batch is named", None)),
    }
}

/// The path from the host's root that `results_url` names, where it is on `endpoint`, the one the key is for: the
/// same scheme, host and port, and a URL a base URL could be (`ai_provider::base_url`). None for any other, which is
/// never asked.
pub fn results_path(endpoint: &Endpoint, results_url: &str) -> Option<String> {
    let named = Endpoint::parse(&mm_kernel::ai_provider::base_url(results_url)?)?;
    let same =
        named.tls == endpoint.tls && named.host.eq_ignore_ascii_case(&endpoint.host) && named.port == endpoint.port;
    (same && named.base.starts_with('/')).then_some(named.base)
}

impl ClaudeApi {
    /// Each (custom id, prompt) as one request of one batch, sent once: the batch's id.
    pub(crate) fn send_batch(&self, requests: &[(String, Prompt)]) -> Result<String, ModelError> {
        let requests: Vec<Value> = requests.iter().map(|(id, prompt)| wire::batch_request(id, prompt)).collect();
        let body = serde_json::to_vec(&json!({ "requests": requests }))
            .map_err(|_| ModelError::new("Claude API failed", None))?;
        // No key says "the same batch", so another try could pay for it twice, and one that a stop let go of would be
        // paid for and never read.
        let call = Call {
            method: "POST",
            path: BATCHES,
            from_root: false,
            accept: JSON,
            beta: None,
            body: Some(&body),
            retries: 0,
            heard_out: true,
        };
        let made = parsed(&self.call(&call)?)?;
        match made.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            Some(id) => Ok(id.to_owned()),
            None => Err(ModelError::new("Claude API failed: APIResponseValidationError", None)),
        }
    }

    /// The batch as the API describes it.
    pub(crate) fn retrieve(&self, id: &str) -> Result<Value, ModelError> {
        let path = path(id, "")?;
        let call = Call {
            method: "GET",
            path: &path,
            from_root: false,
            accept: JSON,
            beta: None,
            body: None,
            retries: self.retries,
            heard_out: false,
        };
        parsed(&self.call(&call)?)
    }

    /// What each request of a batch that has ended came to. One with no results yet fails, as the SDK's does.
    pub(crate) fn results(&self, id: &str, asked: &str) -> Result<Vec<BatchResult>, ModelError> {
        let named = self.retrieve(id)?;
        let Some(results_url) = named.get("results_url").and_then(Value::as_str).filter(|url| !url.is_empty()) else {
            return Err(ModelError::new("Claude API failed: AnthropicError", None));
        };
        // Where `results_url` names them, on the endpoint the key is for; else under the endpoint's base.
        let named_path = self.endpoint.as_ref().and_then(|endpoint| results_path(endpoint, results_url));
        let (path, from_root) = match named_path {
            Some(path) => (path, true),
            None => (path(id, "/results")?, false),
        };
        let call = Call {
            method: "GET",
            path: &path,
            from_root,
            accept: BINARY,
            beta: None,
            body: None,
            retries: self.retries,
            heard_out: false,
        };
        wire::batch_results(&self.call(&call)?.body, asked)
    }

    /// Remove what the API keeps of a batch.
    pub(crate) fn delete(&self, id: &str) -> Result<(), ModelError> {
        let path = path(id, "")?;
        let call = Call {
            method: "DELETE",
            path: &path,
            from_root: false,
            accept: JSON,
            beta: None,
            body: None,
            retries: self.retries,
            heard_out: false,
        };
        self.call(&call).map(drop)
    }
}
