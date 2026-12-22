# Classification

`mm_curation::classifier::classify` assigns one of seven buckets (`Bucket`: `Spam`, `Blocked`, `Marketing`,
`Notifications`, `Receipts`, `Protected`, `Personal`); `Bucket::is_junk` decides what ingest marks as junk. It's a pure
function of a message's sender, subject and List headers and the rule book's lists (`rules::RuleSets`), and the sync calls
it with the rules as they stand (`RuleBookClassifier`, in `mm-server`'s `sync_wiring`). That builds the rule sets once each
time the rules change, and a domain's rule is found by asking the set for the domain and each of its parents
(`rules::domain_listed`), so classifying a message costs no more however many rules there are.
A person's reply or forward in a list's thread (a subject that opens `Re:`, `Fwd:` or a kin of them, from an address
`looks_human` says is a person's) is `Personal`, read before the list headers make it marketing: a group's, a club's or
a school's list puts its headers on every reply. The list's own mail, a role's address (`news@`) and a no-reply one stay
marketing.
`mm_curation::rulebook` is a learned per-sender/domain keep/block list on top (`Rules`), kept in the database, which is
encrypted ([At rest](security.md#at-rest)), as the `rules` document (the `documents` table, through `mm_store::blocks`).
Its body is JSON; nothing reads or writes a file of it. The same
document holds expiry rules (`expire_hours`: sender/domain → hours), enforced by the server's `expire` job
(`Expiry::round`), hourly unless `MAILMIND_EXPIRE_SECS` says otherwise, and never in a read-only process. A round reads
each account's Inbox off its server (`expiry::expired`): the mail from each rule's sender, aged by when the server says
it arrived (else by its Date, one with no zone or `-0000`, which knows none, read in the person's own zone), and what is older than its rule's hours goes to Trash, whatever its flags. A sender's own rule decides its
mail before its domain's does, and of the domains that cover a sender the shortest life does (`expiry::expiry_rule`).
`Rules::remove` deliberately leaves expiry alone.
`POST /api/rules` with the verdict `expire` sets a shelf life (`Expiry::set`, through `Rules::set_expiry`): `hours` on
one address or one domain, as a keep or a block names one (`names_a_sender`), in place of any it had, and 0 clears it,
asking only `is_token` as a removal does. A shelf life is a whole number of hours, 1 or more
(`rulebook::is_shelf_life`, the check the rule book makes as it reads the document), and anything else is refused in
words the page and the Mac app show (`expiry::NOT_HOURS`). It changes the rule book alone, in a read-only process too,
as a keep or a block does: no mail moves until a round, and it reclassifies nothing. `GET /api/rules/expiry?token=&hours=`
is the preview a person sees before one is kept (`Expiry::preview`): what the next round would take under that shelf
life, with the other rules as they stand. It reads each account's Inbox on its gate through the round's own `expired`,
asked for that rule's senders alone and keeping only the mail that rule decides, and answers how many, the newest
`expiry::SHOWN` (5) with when each arrived, and each account's count, or the class of why its server couldn't say. It
saves nothing and moves nothing. Curate's rules list each shelf life with Change and Clear, in the page
(`features/curation/ShelfLife.tsx`) and the Mac app (`ShelfLifeSheet`).
`POST /api/rules` keeps or blocks only one address or one domain with a dot in it (`rulebook::names_a_sender`): a number
pasted before an address, two addresses or a name in brackets would make a rule that never matches,
so it is refused in words the page and the Mac app show (`screener::NOT_A_SENDER`). A removal asks only `is_token`, so a
rule kept before still goes.
It also holds a person's filters (`rulebook::Filter`, changed through `filters::Filters`): a search that stars or marks
read. `Ingest` (`mm_mailbox::ingest`) runs them (`Arriving::on_arrival`) only on mail never seen before (a copy in the
account's own Sent aside, as a note to oneself has), on an incremental sync of the Inbox (`FolderPlan::arrives_in`), and what they ask is queued for the server as a flag change is; a read-only
process runs none, since a mark kept here alone would be taken back by the same sync's read of the flags. A filter takes
the search's grammar and its index (`mm_store::discovery::fits`), and refuses what mail arriving can't answer yet
(`mm_discovery::arrival::refusal`: `body:`, `has:attachment`, `category:`, dates).
`mm_store::curation::CurationStore` (the `RuleBook` port, the document's one writer) writes it whole, a version on,
and a change reads, changes and writes it in one write block (`Database::write`), which takes the database's write lock
before it reads, so two requests can't lose each other's: the second waits, then reads what the first wrote.
Every reader reads it through that one port (`RuleBook::load`): the Screener, the rules routes, a sweep's stored plan
(`StoredPlans`) and the sync's classifier (`sync_wiring::RuleBookClassifier`), once for each batch it sorts. A
document that won't read as rules fails the rules routes and a plan, but stops no sync: new mail is sorted as if no
rule had been made.

A rule change classifies again the stored mail it covers (`screener::reclassify`, called by whatever adds or removes a
rule: `Screener::rule`, a cleanup's block and Undo's `Screener::reverse_block`): each row a rule decides now or decided
before. A row no rule had a say in stays as ingest judged it, since not all it read then is kept, but once: when the
classifier's version (`classifier::VERSION`) is past the one the `classifier` document says stored mail was sorted
under, a start sorts every stored message no rule decides again (`resort::once`, #20), a batch a write block, here alone
(a bucket is the database's, and nothing moves on a server), and logs how many changed bucket. A row is read as listed
or not as its reason or its kept way out says (`resort::listed`, `classifier::listed_by_reason`), and one that says
neither is sorted again only where the classifier makes the same of it either way.

A block, by Screen out at the Screener's gate or in Curate's rules, moves nothing: the sender's mail stays where it is,
read now as `Blocked`, as their mail arriving later will be, and a sweep files it as it files any junk. Junk asks
nothing of you (`mm_kernel::verdict::Asks::of`, which the lists ask through `mm_mailbox::listing::asks`): a row read as
junk needs you in no list, whatever the AI said of it before the block, so the Inbox's Needs you leaves it out as the
brief does, and both count the same. What the AI said stays, and needs you again once the rule goes. A sender's cleanup
is the way to block and file their mail at once, under one Undo.

Ingest keeps a message's unsubscribe headers (`messages.list_unsub_raw` and `list_unsub_method`, through
`mm_content::mime::fields`), `none` included. `Unsubscribing::resolve` answers for a sender from the newest message
that can say: those columns, a stored body, or for older mail the two headers read off the server, within
`UNSUB_READ_WAIT` on the account's gate (`ServerListHeaders`, in `mm-server`'s `cleanup_wiring`). The `sender_unsub`
table keeps the answer past the sender's mail,
so a second try after a cleanup's sweep still knows the way. The senders list names each sender's way out
(`unsub_method`: `one-click`, `mailto`, `http-page`, or `none`) from the newest of its stored mail whose columns say one
(`SenderMail::ways_out`), before any preview, and a sender none of whose headers were read names none.

An account's sweep (`Sweeps::run`, in `mm_curation::sweeping`) reads the Inbox off the server, flags and all, and
classifies it as it is now. Junk that is starred (`\Flagged`) or unread (no `\Seen`, or flags the server didn't say) stays,
and the answer counts it (`held_back`). It takes the newest `SWEEP_MAX` (500) of the rest by UID and says when that left
some (`capped`). A dry run's plan lists what goes (`going`): each junk bucket that has any, in the classifier's order,
with its count, the `LISTED` (5) senders with the most of it and its newest five subjects. Once the account's first
scan has read its Inbox whole (`sync_state.scan_state` `synced`), the dry run reads the stored Inbox instead
(`ScannedInbox`), so it answers at once on an Inbox of any size, asks no server and waits
for no gate: each row is read as a sweep reads one off the server (`sweeping::read_from_stored`), its List headers as
ingest saw them (`sweep_plan::listed`: its bucket or its kept way out) and its flags as the last sync left them. Until
then (a first scan still reading older mail, `down-to:N`, or only warmed, `recent-by-date`) the dry run reads the server. Confirm
always reads the Inbox off the server, once, and moves what it says is still junk, still read and still unstarred: junk
starred or marked unread elsewhere since the last sync stays, and junk read elsewhere since may go too. Once the Inbox
counts as read whole, Confirm takes nothing older than the stored Inbox's oldest message (`sweeping::since_stored`),
and with nothing stored it takes nothing: an Inbox can count as read whole while older mail in it was never stored, and
the preview never named that mail. It audits, moves and verifies (`move_verified`), then puts a way back for each
message that went under one undo
group, `sweep:` and a name of its own, which the answer says (`undo_group`, null when nothing went). Each child is a
`sweep_back` from the Trash to the Inbox, an account's put back together on one session and found again by its
Message-ID, so one with none goes but can't come back (`no_undo`). The Trash is the one the server lists, found before
anything moves (`LiveSession::trash`): the mail goes there and its way back
names it; a server whose folders can't be listed moves nothing. A sweep the server stops part way reads the Inbox
again on a fresh session: what left it is `moved`, has its rows forgotten and a way back, and a sweep that moved nothing
leaves the undo stack as it was ([Writes and Undo](writes-and-undo.md)).

The Curate card's numbers come from the stored plan (`mm_curation::sweep_plan::StoredPlans::plans_stored`), with no
server asked: `junk` and `keep` as the classifier judges the stored Inbox now, and `sweepable`, the junk a sweep would
move, stored as read (`seen`) and not starred (`flagged`). The card's **Sweep** button offers `sweepable` and isn't
there when it is none; Undo is offered after a sweep only when it moved something, or stopped where the server couldn't
be asked again how much went (`moved` 0 with an `undo_group`): the words say so, and Undo puts back whatever did.

The preview's `confirm_token` (the `ConfirmTokens` port; `RunTokens`, in `mm-server`'s `cleanup_wiring`) is
`<time>.<hmac>`, over the purpose, the sender, the way out it showed and where that goes (`unsubscribe::preview_said`),
under the run's secret, the page's CSRF token, so a restart ends every one. It stands for `TOKEN_LIFE`, ten minutes. A
cleanup with one out of date or naming another way out sends nothing and answers `no_token`, and its block and sweep stand.
