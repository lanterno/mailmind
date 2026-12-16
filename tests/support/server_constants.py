"""What the server holds itself to, where a test's arithmetic needs the number: each a literal here, beside the name of
the constant in the Rust core it mirrors, so a test never imports the server. A test that moves the clock past one, or
counts up to one, fails if the server's changes without this.
"""

# mm-compose, outbox_item.rs: MAX_ATTEMPTS, the tries a send gets before the outbox gives it up.
OUTBOX_MAX_ATTEMPTS = 5
# mm-compose, outbox_item.rs: BACKOFF_CAP, the most seconds between two tries of a send.
OUTBOX_BACKOFF_CAP = 900

# mm-server, events.rs: MAX_LISTENERS, the event streams open at once.
MAX_LISTENERS = 8

# mm-assistant, governor.rs: PRESENCE_SECONDS, how long after the last request someone still counts as here.
PRESENCE_SECONDS = 45 * 60

# mm-attention, followups.rs: EXPIRE_DAYS, how long a received nudge nags.
EXPIRE_DAYS = 14

# mm-server, assistant_wiring.rs: UI_QUIET, the API routes a hidden tab fetches on its own, which say nothing of
# someone being here.
UI_QUIET = frozenset({"/api/events", "/api/folders", "/api/outbox", "/api/pending", "/api/stats", "/api/upcoming",
                      "/api/ai/draft-ahead", "/api/debug/health", "/api/places"})

# mm-server, perimeter/csp.rs: page_policy(), the page's Content-Security-Policy.
PAGE_POLICY = ("default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src data:; "
               "font-src 'self'; connect-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'none'; "
               "frame-ancestors 'none'; object-src 'none'")

# mm-mailbox, warm.rs: WARM_RECENT, the newest messages a folder's first warming reads.
WARM_RECENT = 1500
