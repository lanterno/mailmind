//! Signing in to an account with its provider, in the browser, where it takes no password: which providers there are.
//!
//! The account's entry names the provider (`{"signed_in": "microsoft"}`) and nothing else: what the sign-in gave, a
//! token that is renewed as long as the account is used, is kept where a password would be (`ports::AccessTokens`).

/// A provider an account signs in with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInWith {
    Microsoft,
}

impl SignInWith {
    pub const ALL: [SignInWith; 1] = [SignInWith::Microsoft];

    /// Its name in the file and on the wire.
    pub fn id(self) -> &'static str {
        match self {
            SignInWith::Microsoft => "microsoft",
        }
    }

    pub fn from_id(id: &str) -> Option<SignInWith> {
        SignInWith::ALL.into_iter().find(|with| with.id() == id)
    }

    /// Its name as a person knows it.
    pub fn name(self) -> &'static str {
        match self {
            SignInWith::Microsoft => "Microsoft",
        }
    }
}
