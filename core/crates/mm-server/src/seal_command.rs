//! `mailmind-server seal ITEM [--replace] [--random]`: one of an install's secrets, sealed with its key.
//!
//! An install keeps its secrets sealed in the data directory (`sealed_keychain`), under the key
//! MAILMIND_INSTALL_KEY_FILE names; this is how the install puts them there. The secret comes on standard input, never
//! on the command line, and is never printed: what is said names the item and nothing it holds. A trailing line end
//! is not part of the secret, and a secret must be printable ASCII, as every kept one is.
//!
//! The items are a closed set (`ITEMS`): the OAuth client's secret and the Stalwart API key, which the install's
//! provisioning makes, and the salt people's ids are drawn with, which `--random` makes of 32 random bytes (written as
//! 64 hex digits) and which then takes nothing on standard input. To see that it is given nothing, `--random` reads
//! standard input where it isn't a terminal, and waits until a byte or its end comes: a caller whose standard input
//! stays open (`docker compose run`, which forwards it as a pipe) gives it /dev/null, as install.sh does. The
//! install's AI key is the admin page's to set.
//!
//! An item already sealed is kept unless `--replace` says otherwise. It exits 0 when the item was sealed, 1 when it
//! couldn't be (the install's key or its sealed folder can't be read), 2 when what was asked isn't a seal it makes
//! (the usage, an item outside the set, no secret or one it doesn't keep, input given to `--random`), 3 when the item
//! is already sealed and `--replace` wasn't given, and 4 when MAILMIND_INSTALL_KEY_FILE names no key file.

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use mm_kernel::seams::{Keychain, Outside, Secret, keepable_secret};
use zeroize::Zeroizing;

use crate::environment::{Environment, INSTALL_KEY_FILE};
use crate::sealed_keychain::SealedKeychain;

const USAGE: &str = "usage: mailmind-server seal oauth-client-secret|stalwart-api-key|people-salt [--replace] [--random], \
                     the secret on standard input";

/// The items an install seals, and whether each is made at random (`--random`) or given on standard input.
pub const ITEMS: [(&str, Made); 3] =
    [("oauth-client-secret", Made::Given), ("stalwart-api-key", Made::Given), ("people-salt", Made::Random)];

/// Where an item's secret comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// Standard input.
    Given,
    /// `--random`: 32 random bytes, written as 64 hex digits.
    Random,
}

/// The most a secret given on standard input may be.
const LONGEST: u64 = 16 * 1024;
/// How many random bytes `--random` makes.
const RANDOM_BYTES: usize = 32;

/// Why nothing was sealed. Its words name no secret, and no path but the key file's.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The install's key or its sealed folder can't be read, or the item can't be kept.
    CannotSeal(String),
    /// Not a seal this makes.
    Usage(String),
    /// The item is already sealed, and `--replace` wasn't given.
    AlreadySealed(&'static str),
    /// MAILMIND_INSTALL_KEY_FILE names no key file.
    NoInstallKey,
}

impl Refused {
    /// The exit status a program says it with.
    pub fn code(&self) -> u8 {
        match self {
            Refused::CannotSeal(_) => 1,
            Refused::Usage(_) => 2,
            Refused::AlreadySealed(_) => 3,
            Refused::NoInstallKey => 4,
        }
    }

    /// What it says on standard error.
    pub fn words(&self) -> String {
        match self {
            Refused::CannotSeal(said) | Refused::Usage(said) => said.clone(),
            Refused::AlreadySealed(item) => format!("{item} is already sealed: --replace replaces it"),
            Refused::NoInstallKey => format!("{INSTALL_KEY_FILE} names no install key file: there is nowhere to seal"),
        }
    }
}

/// `mailmind-server seal …` as the process runs it: `args` are what follow `seal`.
pub fn main(args: &[String]) -> ExitCode {
    let environment = Environment::of_process();
    let stdin = std::io::stdin();
    // A terminal is no one piping a secret in: it is never read, so a secret is never typed where it shows.
    let mut piped = (!stdin.is_terminal()).then(|| stdin.lock());
    let input = piped.as_mut().map(|lock| lock as &mut dyn Read);
    let mut say = |line: &str| {
        let _ = writeln!(std::io::stdout().lock(), "{line}");
    };
    match run(args, &environment, Arc::new(crate::real::Unguarded), input, &mut say) {
        Ok(()) => ExitCode::SUCCESS,
        Err(refused) => {
            eprintln!("mailmind-server: {}", refused.words());
            ExitCode::from(refused.code())
        }
    }
}

/// Seal what `args` name in the data directory `environment` says, under the install key it names, from `input`
/// (None when standard input is a terminal). What it did is said through `say`, naming only the item.
pub fn run(
    args: &[String],
    environment: &Environment,
    outside: Arc<dyn Outside>,
    input: Option<&mut dyn Read>,
    say: &mut dyn FnMut(&str),
) -> Result<(), Refused> {
    let asked = asked(args)?;
    let key_file = install_key_file(environment)?;
    let secret = match asked.made {
        Made::Given => given(input)?,
        Made::Random => random(input)?,
    };
    let home = environment.settings().map_err(Refused::CannotSeal)?.home;
    let sealed = SealedKeychain::open(&key_file, &home, outside).map_err(Refused::CannotSeal)?;
    let cannot = || Refused::CannotSeal(format!("{} can't be sealed", asked.item));
    if asked.replace {
        sealed.put(asked.item, &secret).map_err(|_| cannot())?;
        say(&format!("Sealed {}.", asked.item));
        return Ok(());
    }
    if sealed.find(asked.item).map_err(|_| cannot())?.is_some() {
        return Err(Refused::AlreadySealed(asked.item));
    }
    sealed.put_new(asked.item, &secret).map_err(|_| cannot())?;
    // Another process may have sealed one between the look and the keep, and `put_new` keeps the first.
    match sealed.find(asked.item).map_err(|_| cannot())? {
        Some(kept) if kept.expose() == secret.expose() => {
            say(&format!("Sealed {}.", asked.item));
            Ok(())
        }
        Some(_) => Err(Refused::AlreadySealed(asked.item)),
        None => Err(cannot()),
    }
}

/// What the words after `seal` ask.
struct Asked {
    item: &'static str,
    made: Made,
    replace: bool,
}

fn asked(args: &[String]) -> Result<Asked, Refused> {
    let usage = || Refused::Usage(USAGE.into());
    let (mut item, mut replace, mut random) = (None, false, false);
    for word in args {
        match word.as_str() {
            "--replace" if !replace => replace = true,
            "--random" if !random => random = true,
            named if item.is_none() && !named.starts_with('-') => {
                // Named by the set's own words, so an unknown one is never echoed back.
                let found = ITEMS.iter().find(|(name, _)| *name == named);
                item = Some(found.ok_or_else(|| Refused::Usage(format!("not an item it seals; {USAGE}")))?);
            }
            _ => return Err(usage()),
        }
    }
    let &(item, made) = item.ok_or_else(usage)?;
    match (made, random) {
        (Made::Given, true) => Err(Refused::Usage(format!("{item} is given on standard input, never made at random"))),
        (Made::Random, false) => Err(Refused::Usage(format!("{item} is made at random: give --random"))),
        _ => Ok(Asked { item, made, replace }),
    }
}

fn install_key_file(environment: &Environment) -> Result<PathBuf, Refused> {
    match environment.install_key_file() {
        Ok(Some(file)) => Ok(file),
        Ok(None) => Err(Refused::NoInstallKey),
        Err(said) => Err(Refused::CannotSeal(said)),
    }
}

/// The secret standard input gives, without its trailing line end.
fn given(input: Option<&mut dyn Read>) -> Result<Secret, Refused> {
    let none = || Refused::Usage("no secret on standard input: pipe it in".into());
    let input = input.ok_or_else(none)?;
    let mut bytes = Zeroizing::new(Vec::new());
    input
        .take(LONGEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Refused::CannotSeal("standard input can't be read".into()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LONGEST {
        return Err(Refused::Usage(format!("the secret is longer than {LONGEST} bytes")));
    }
    let mut text = &bytes[..];
    if let Some(rest) = text.strip_suffix(b"\n") {
        text = rest.strip_suffix(b"\r").unwrap_or(rest);
    }
    if text.is_empty() {
        return Err(none());
    }
    let text = std::str::from_utf8(text).map_err(|_| unkept())?;
    if !keepable_secret(text) {
        return Err(unkept());
    }
    Ok(Secret::new(text.to_owned()))
}

fn unkept() -> Refused {
    Refused::Usage("the secret isn't one it keeps: printable ASCII on one line".into())
}

/// 32 random bytes as 64 hex digits, refused when standard input gives anything: a secret given there would be lost.
/// It waits for a byte or the end of `input`, so a caller with nothing to give closes it (/dev/null).
fn random(input: Option<&mut dyn Read>) -> Result<Secret, Refused> {
    if let Some(input) = input {
        let mut byte = Zeroizing::new([0u8; 1]);
        let read = input.read(&mut byte[..]).map_err(|_| Refused::CannotSeal("standard input can't be read".into()))?;
        if read > 0 {
            return Err(Refused::Usage("--random takes nothing on standard input".into()));
        }
    }
    let mut bytes = Zeroizing::new([0u8; RANDOM_BYTES]);
    getrandom::fill(&mut bytes[..]).map_err(|_| Refused::CannotSeal("no random bytes could be drawn".into()))?;
    let mut hex = String::with_capacity(RANDOM_BYTES * 2);
    for byte in bytes.iter() {
        hex.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        hex.push(char::from_digit(u32::from(byte & 0xf), 16).unwrap_or('0'));
    }
    Ok(Secret::new(hex))
}
