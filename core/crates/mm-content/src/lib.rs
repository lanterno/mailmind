//! What a message holds: its MIME parts, and its HTML made safe to show.
//!
//! Pure functions: nothing here reads the disk, the network or the clock.

// A body as the document its frame loads (area B).
pub mod frame;
pub mod mime;
pub mod sanitize;
