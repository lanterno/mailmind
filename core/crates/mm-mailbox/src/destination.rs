//! Where a filing verb sends a message on an account's server, and what its provider does there. Values in and values
//! out: `find` asks the server which folder plays a role, and only a verb that needs to know calls it; `server_ops`
//! moves the message.

/// What an account's provider does that a move must know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Provider {
    /// Archive drops \Inbox, and the message stays wherever else it is, All Mail at least (Gmail).
    pub archive_is_label_removal: bool,
    /// A move to Trash sets \Seen (Proton).
    pub marks_trash_read: bool,
    /// The Spam folder when LIST shows none.
    pub junk_fallback: Option<String>,
}

impl Provider {
    /// The profile of an account of `kind`.
    pub fn of_kind(kind: &str) -> Provider {
        match kind {
            "gmail" => Provider {
                archive_is_label_removal: true,
                junk_fallback: Some("[Gmail]/Spam".to_owned()),
                ..Provider::default()
            },
            "proton" => Provider { marks_trash_read: true, ..Provider::default() },
            _ => Provider::default(),
        }
    }
}

/// Where a message goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Destination {
    /// None, with no label to drop: the account has nowhere to put it.
    pub folder: Option<String>,
    /// It goes nowhere: only its \Inbox label goes (Gmail's archive).
    pub drop_inbox_label: bool,
    /// Every label goes, \Inbox too, whichever it was asked under (Gmail's Spam and Trash).
    pub drops_every_label: bool,
    /// The server sets \Seen on what lands there, whichever verb sent it, so an Undo has to know what the message was.
    pub marks_read: bool,
}

/// The Destination of a `kind` of filing of a message in the folder `from`. `named` is where the command's row already
/// says it goes: a folder a person picked, for a `move`. `trash` is the account's Trash. `find` asks which folder plays
/// the first of these roles that one plays.
pub fn resolve<E>(
    kind: &str,
    from: &str,
    named: Option<&str>,
    provider: &Provider,
    trash: Option<&str>,
    mut find: impl FnMut(&[&str]) -> Result<Option<String>, E>,
) -> Result<Destination, E> {
    if kind == "archive" && provider.archive_is_label_removal {
        // Nothing of Spam's or the Trash's is in All Mail: a message kept out of either goes there as any move goes.
        let put_away = from != "INBOX" && (Some(from) == trash || junk(provider, &mut find)?.as_deref() == Some(from));
        if !put_away {
            return Ok(Destination { drop_inbox_label: true, ..Destination::default() });
        }
    }
    let folder = match (kind, named.filter(|n| !n.is_empty())) {
        (_, Some(named)) => Some(named.to_owned()),
        ("trash", None) => trash.map(str::to_owned),
        ("junk", None) => junk(provider, &mut find)?,
        ("archive", None) => find(&["archive", "all"])?,
        _ => None,
    };
    let to_trash = kind == "trash" || (folder.is_some() && folder.as_deref() == trash);
    // A person may pick Spam as any folder.
    let drops_every_label = provider.archive_is_label_removal
        && (to_trash || kind == "junk" || (folder.is_some() && junk(provider, &mut find)? == folder));
    Ok(Destination {
        folder,
        drop_inbox_label: false,
        drops_every_label,
        marks_read: provider.marks_trash_read && to_trash,
    })
}

/// The account's Spam, `find` asked for it as `resolve` asks.
fn junk<E>(
    provider: &Provider,
    find: &mut impl FnMut(&[&str]) -> Result<Option<String>, E>,
) -> Result<Option<String>, E> {
    Ok(find(&["junk"])?.or_else(|| provider.junk_fallback.clone()))
}
