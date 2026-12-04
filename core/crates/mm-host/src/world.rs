//! The test world as the host holds it. With the `test-world` feature, `mm-testworld`'s clock and controls; without
//! it (a release), their names alone (`absent`), none of which can be made, so no host has a test world and the build
//! carries none of its code.

use std::sync::Arc;

use mm_kernel::seams::{Clock, Moment};
use mm_server::App;

/// Whether this build has a test world.
pub const BUILT_IN: bool = cfg!(feature = "test-world");

/// A test world's clock, standing where the home asked, before the app is assembled over it.
#[cfg(feature = "test-world")]
pub struct Paused(Arc<mm_testworld::clock::TestClock>);

#[cfg(feature = "test-world")]
impl Paused {
    pub fn at(at: Moment) -> Option<Paused> {
        Some(Paused(Arc::new(mm_testworld::clock::TestClock::at(at))))
    }

    pub fn clock(&self) -> Arc<dyn Clock> {
        self.0.clone()
    }

    /// The test world's hold on the app assembled over this clock.
    pub fn controls(self, app: Arc<App>) -> mm_testworld::Controls {
        mm_testworld::Controls::new(self.0, app)
    }
}

/// No test world's clock: a build without one never has one.
#[cfg(not(feature = "test-world"))]
pub enum Paused {}

#[cfg(not(feature = "test-world"))]
impl Paused {
    pub fn at(_at: Moment) -> Option<Paused> {
        None
    }

    pub fn clock(&self) -> Arc<dyn Clock> {
        match *self {}
    }

    pub fn controls(self, _app: Arc<App>) -> absent::Controls {
        match self {}
    }
}

/// What a shell's bindings name of the test world (`mm_testworld`'s `Controls` and its clock's words), in a build
/// without one: nothing here can be made, so each of a host's test controls says it isn't in a test world.
#[cfg(not(feature = "test-world"))]
pub mod absent {
    use std::time::Duration;

    use mm_kernel::seams::Moment;

    /// A test world's controls, which no host in this build has.
    #[derive(Debug)]
    pub enum Controls {}

    impl Controls {
        pub fn now(&self) -> Moment {
            match *self {}
        }

        pub fn set(&self, _moment: Moment) {
            match *self {}
        }

        pub fn advance(&self, _micros: i64) -> Moment {
            match *self {}
        }

        pub fn kick(&self, _job: &str) {
            match *self {}
        }

        pub fn pump(&self, _job: &str, _arguments: &[&str]) -> Result<(), String> {
            match *self {}
        }

        pub fn pump_kicked(&self) -> Result<(), String> {
            match *self {}
        }

        pub fn settle(&self, _timeout: Duration) -> usize {
            match *self {}
        }

        pub fn high_water(&self) -> String {
            match *self {}
        }
    }

    pub mod clock {
        use mm_kernel::seams::Moment;

        pub use mm_kernel::when::iso;

        /// No time is read for a test world in a build without one.
        pub fn parse_iso(_text: &str) -> Option<Moment> {
            None
        }
    }
}
