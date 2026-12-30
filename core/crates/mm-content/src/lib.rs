//! What a message holds: its MIME parts, and its HTML made safe to show.
//!
//! Pure functions: nothing here reads the disk, the network or the clock.

// A body as the document its frame loads (area B).
pub mod frame;
pub mod mime;
// A PDF's first pages drawn for its preview; the drawing itself only under the `pdf` feature.
pub mod pdf;
pub mod sanitize;
// Whether a message from the reader's own domain is, by its mail server's word.
pub mod verdict;
