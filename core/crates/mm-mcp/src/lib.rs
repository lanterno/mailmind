//! MailMind's tools over the Model Context Protocol (#119): what another program or an agent may read of the mail, in
//! every account MailMind reads, and what one may change of it, with one set of tools whichever client serves them.
//!
//! - `protocol` reads one message of a client's and answers it, for the stateless protocol of 2026-07-28 and for the
//!   two before it that open with a handshake. It knows nothing of HTTP but the status an answer goes with.
//! - `tools` is the closed set of tools: what each takes, what it answers, and the asking. All but five only read.
//! - `changes` is what a program changes, the drafts it writes and the messages it marks or files: recorded, so many an
//!   hour, and undone by the person.
//! - `consumers` is who may ask: each has a token of its own, kept as its digest alone, the accounts it may read, and
//!   what else it may do in them.
//! - `door` is whether programs are answered, and at which port, where a person chooses that in the app itself.
//! - `arrivals` is new mail since a cursor that lasts: across a restart, and across mail moved to the Trash meanwhile.
//! - `ports` is what they need of the world, which the store and the server give.
//!
//! Nothing here reads the disk, the network or the clock.

pub mod arrivals;
pub mod changes;
pub mod consumers;
pub mod door;
pub mod ports;
pub mod protocol;
pub mod tools;
