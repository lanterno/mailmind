//! A POST's JSON body, as every route reads it, and what each kind of field takes of it.
//!
//! The perimeter has judged a declared length, so a body runs past its cap only when it declared none, which is a
//! 413. A body counts only if its length was declared and it isn't empty: otherwise it is `{}`, whatever it holds. A
//! UTF-8 byte order mark may come before its text. What isn't a JSON object, and a field a schema would refuse, is the
//! `bad request` 400. A field nobody reads is ignored, but in a call of the contract's (`typed`), whose type refuses
//! one it doesn't have.
//!
//! A field is read as its schema reads it: text is text or nothing, never a number; a number is what
//! `mm_kernel::parsed::as_int` reads as one; a flag is true or false and nothing else. A route that hands a field on
//! as JSON (`optional`, `required`) reads it with one of the kinds in `kind`, which hand it on as the schema makes it,
//! so `"7"` for a number goes on as 7.

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, Response, header};
use mm_kernel::errors::Problem;
use mm_kernel::parsed;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::answer;
use crate::asked::{self, Here, Part};
use crate::problem;
use crate::serve::body_cap;

/// The fields of a POST's body, and the request they came with, whose route each field read is asked of (`asked`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields(Map<String, Value>, Here);

/// Why a body wasn't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// It ran past its cap without declaring a length.
    TooLarge,
    /// It isn't a JSON object, or not one of what is asked.
    NotAnObject,
}

impl Unread {
    /// What the request is answered.
    pub fn answer(self) -> Response<Body> {
        match self {
            Unread::TooLarge => answer::problem_document(413, &problem::blank(413, "payload too large")),
            Unread::NotAnObject => answer::problem(&Problem::bad_request()),
        }
    }
}

/// The body of `request` as its fields.
pub async fn read(request: Request<Body>) -> Result<Fields, Unread> {
    let cap = usize::try_from(body_cap(request.method(), request.uri().path())).unwrap_or(usize::MAX);
    let declared = request.headers().contains_key(header::CONTENT_LENGTH);
    taken(request.into_body(), cap, declared).await
}

/// The body of `request` as its fields, or what the request is answered instead.
pub async fn fields(request: Request<Body>) -> Result<Fields, Box<Response<Body>>> {
    read(request).await.map_err(|unread| Box::new(unread.answer()))
}

/// The body of a POST to `path` as its fields, for a route handed its parts apart; or what the request is answered
/// instead.
pub async fn object(path: &str, headers: &HeaderMap, body: Body) -> Result<Fields, Box<Response<Body>>> {
    let cap = usize::try_from(body_cap(&Method::POST, path)).unwrap_or(usize::MAX);
    taken(body, cap, headers.contains_key(header::CONTENT_LENGTH)).await.map_err(|unread| Box::new(unread.answer()))
}

/// The body of `request` as what a call of the contract's asks (`routes::contract`), read by that type alone: one it
/// doesn't write is the `bad request`. So is a body that is a list of the call's values, no JSON object as every body
/// is, which the type would read by their order.
pub async fn typed<T: DeserializeOwned>(request: Request<Body>) -> Result<T, Unread> {
    let cap = usize::try_from(body_cap(request.method(), request.uri().path())).unwrap_or(usize::MAX);
    let declared = request.headers().contains_key(header::CONTENT_LENGTH);
    let text = text(request.into_body(), cap, declared).await?;
    match text.iter().find(|byte| !byte.is_ascii_whitespace()) {
        Some(b'{') => serde_json::from_slice(&text).map_err(|_| Unread::NotAnObject),
        _ => Err(Unread::NotAnObject),
    }
}

async fn taken(body: Body, cap: usize, declared: bool) -> Result<Fields, Unread> {
    match serde_json::from_slice(&text(body, cap, declared).await?) {
        Ok(Value::Object(fields)) => Ok(Fields(fields, asked::here())),
        _ => Err(Unread::NotAnObject),
    }
}

/// A body's JSON text, read up to `cap` as it comes: `{}` for one that counts for nothing. A client that leaves before
/// its body has come is answered as one that sent too much: no one hears it.
async fn text(body: Body, cap: usize, declared: bool) -> Result<Bytes, Unread> {
    let Ok(bytes) = axum::body::to_bytes(body, cap).await else { return Err(Unread::TooLarge) };
    if !declared || bytes.is_empty() {
        return Ok(Bytes::from_static(b"{}"));
    }
    // A UTF-8 byte order mark may come before the text.
    let mark = if bytes.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };
    Ok(bytes.slice(mark..))
}

impl Fields {
    /// What the body says for `name`, the route asked it.
    fn at(&self, name: &str) -> Option<&Value> {
        self.1.ask(Part::Body, name);
        self.0.get(name)
    }

    /// What the body says for `name`, a null included; None where it says nothing.
    pub fn given(&self, name: &str) -> Option<&Value> {
        self.at(name)
    }

    /// An object one of the fields held, as fields of its own, read for the same request. Read it inside the field
    /// that held it (`asked::inside`), so each name it is asked is `<field>.<name>`.
    pub fn nested(&self, fields: &Map<String, Value>) -> Fields {
        Fields(fields.clone(), self.1.clone())
    }

    /// A `Number | None` field: None where it is left out or null, and the `bad request` refusal where it isn't one.
    pub fn number(&self, name: &str) -> Result<Option<i64>, Problem> {
        match self.at(name) {
            None | Some(Value::Null) => Ok(None),
            Some(given) => parsed::as_int(given).map(Some).ok_or_else(Problem::bad_request),
        }
    }

    /// A `Number` field a request must give.
    pub fn required_number(&self, name: &str) -> Result<i64, Problem> {
        self.number(name)?.ok_or_else(Problem::bad_request)
    }

    /// A `str | None` field: a JSON string, else None where it is left out or null; anything else is refused, a
    /// number included.
    pub fn text(&self, name: &str) -> Result<Option<&str>, Problem> {
        match self.at(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(Problem::bad_request()),
        }
    }

    /// A `str` field a request must give.
    pub fn required_text(&self, name: &str) -> Result<&str, Problem> {
        self.text(name)?.ok_or_else(Problem::bad_request)
    }

    /// A `str` field a request must give, taken out of the body, so what reads it holds the only copy: a secret's.
    pub fn take_text(mut self, name: &str) -> Result<String, Problem> {
        self.1.ask(Part::Body, name);
        match self.0.remove(name) {
            Some(Value::String(text)) => Ok(text),
            _ => Err(Problem::bad_request()),
        }
    }

    /// A `Flag | None` field (`StrictBool`): true or false, else None where it is left out or null.
    pub fn flag(&self, name: &str) -> Result<Option<bool>, Problem> {
        match self.at(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(on)) => Ok(Some(*on)),
            Some(_) => Err(Problem::bad_request()),
        }
    }

    /// A `Literal[...] | None` field: one of `allowed`, else None where it is left out or null.
    pub fn one_of(&self, name: &str, allowed: &[&str]) -> Result<Option<&str>, Problem> {
        match self.text(name)? {
            Some(given) if !allowed.contains(&given) => Err(Problem::bad_request()),
            given => Ok(given),
        }
    }

    /// A `list[Any] | None` field: the values as they came, None where it is left out or null.
    pub fn values(&self, name: &str) -> Result<Option<&[Value]>, Problem> {
        match self.at(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) => Ok(Some(items)),
            Some(_) => Err(Problem::bad_request()),
        }
    }

    /// A `list[Model] | None` field, each item an object read by `item` as fields of its own, so each name it reads is
    /// asked of the request as `name.<it>`: None where it is left out or null. An item that isn't an object is the
    /// `bad request`.
    pub fn list<T>(&self, name: &str, item: impl Fn(&Fields) -> Result<T, Problem>) -> Result<Option<Vec<T>>, Problem> {
        let Some(items) = self.values(name)? else { return Ok(None) };
        items
            .iter()
            .map(|one| match one {
                Value::Object(fields) => asked::inside(name, || item(&self.nested(fields))),
                _ => Err(Problem::bad_request()),
            })
            .collect::<Result<Vec<T>, Problem>>()
            .map(Some)
    }

    /// What a field of the kind `take` reads makes of the value under `name`, into `dumped` when the body named it:
    /// null as null, else what `take` makes of it, or `bad request`.
    pub fn optional(
        &self,
        name: &str,
        take: impl Fn(&Value) -> Option<Value>,
        dumped: &mut Map<String, Value>,
    ) -> Result<(), Problem> {
        match self.at(name) {
            None => Ok(()),
            Some(Value::Null) => {
                dumped.insert(name.to_owned(), Value::Null);
                Ok(())
            }
            Some(given) => {
                let taken = asked::inside(name, || take(given)).ok_or_else(Problem::bad_request)?;
                dumped.insert(name.to_owned(), taken);
                Ok(())
            }
        }
    }

    /// An object one of the fields held that a use case judges itself, in its own words: only the fields `names` it
    /// reads, each asked of the request. Read it inside the field that held it (`asked::inside`), as `nested`.
    pub fn picked(&self, fields: &Map<String, Value>, names: &[&str]) -> Map<String, Value> {
        let given = self.nested(fields);
        names.iter().filter_map(|name| Some(((*name).to_owned(), given.given(name)?.clone()))).collect()
    }

    /// A value a use case judges itself: an object as `picked` makes it, anything else as it came, for the use case to
    /// refuse in its own words.
    pub fn picked_value(&self, value: &Value, names: &[&str]) -> Value {
        match value {
            Value::Object(fields) => Value::Object(self.picked(fields, names)),
            other => other.clone(),
        }
    }

    /// A field the body must name, as what `take` makes of it, or `bad request`.
    pub fn required(&self, name: &str, take: impl Fn(&Value) -> Option<Value>) -> Result<Value, Problem> {
        self.at(name).and_then(|value| asked::inside(name, || take(value))).ok_or_else(Problem::bad_request)
    }
}

/// The kinds a field is read as when it is handed on as JSON (`Fields::optional`, `Fields::required`): each makes of
/// a value what the schema makes of it, or None for one it refuses.
pub mod kind {
    use mm_kernel::parsed;
    use serde_json::{Number, Value};

    /// `Number`: a whole number, or what reads as one (`mm_kernel::parsed::as_int`): true is 1, 7.9 is 7, `" 7 "` is
    /// 7; nothing past 2^53 either way.
    pub fn number(value: &Value) -> Option<Value> {
        parsed::as_int(value).map(Value::from)
    }

    /// `Flag`: true or false, and nothing that reads as one.
    pub fn flag(value: &Value) -> Option<Value> {
        value.is_boolean().then(|| value.clone())
    }

    /// `str`: text, and no number.
    pub fn text(value: &Value) -> Option<Value> {
        value.is_string().then(|| value.clone())
    }

    /// A `Literal` of words: one of them.
    pub fn choice(value: &Value, words: &[&str]) -> Option<Value> {
        value.as_str().filter(|word| words.contains(word)).map(|_| value.clone())
    }

    /// `Dollars`: a number as a page's number field sends one, as a float; true is no number, and nor is `"12"`.
    pub fn dollars(value: &Value) -> Option<Value> {
        match value {
            Value::Number(n) => n.as_f64().and_then(Number::from_f64).map(Value::Number),
            _ => None,
        }
    }

    /// `Any`: the value as it came, for the use case to judge in its own words.
    pub fn any(value: &Value) -> Option<Value> {
        Some(value.clone())
    }
}
