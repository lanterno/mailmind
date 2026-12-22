import Foundation

/// What the app asks of its core: a route, as the page asks one, and the calls of the core's contract (`mm_app`), which
/// list mail and change it, in the contract's own types. The app's is `Core`; a test's stand-in is another, so what a
/// window does is tested with no mailbox behind it.
protocol CoreCalls: Sendable {
    /// Any request as the page would send it, answered as it would read it, a refusal included. `overLimit` carries the
    /// person's leave to go over today's AI limit (`X-MailMind-AI-Over-Limit: allow`), the one header the core lets a
    /// shell add.
    func send(_ method: String, _ target: String, _ body: Data, overLimit: Bool) async -> CoreAnswer

    /// Open a list of mail as a view the core holds, with the rows shown first and the row open in the reader, if one
    /// is.
    func openList(_ list: MailList, keep: RowName?, shown: RowsShown) async throws -> OpenedList
    /// Show other rows of a view: what the window lacks of them, and which it is to hold.
    func showRows(_ view: UInt32, _ shown: RowsShown) async throws -> ViewAnswer
    /// Have a view hear that its list may have changed, with the row open in the reader now: what moved.
    func hearChange(_ view: UInt32, keep: RowName?) async throws -> ViewAnswer
    /// Let a view go, which no window shows any more.
    func closeView(_ view: UInt32) async
    /// The row an account's folder lists of one message, by its uid there, or by its key where that isn't known.
    func findRow(account: String, folder: String, uid: Int?, key: Int?) async throws -> MessageRow
    /// Carry out a change to the person's mail: what it came to.
    func run(_ command: Command) async throws -> CommandDone
}

extension CoreCalls {
    /// What `route` answers to a GET with `query`.
    func get<R: GetRoute>(_ route: R.Type, _ query: KeyValuePairs<String, String?> = [:]) async throws -> R.Answer
        where R.Answer: Decodable
    {
        try Core.decoded(R.Answer.self, from: await send("GET", R.path + Core.query(query), Data(), overLimit: false))
    }

    /// What `route` answers to a POST of `body`.
    func post<R: PostRoute>(_ route: R.Type, _ body: R.Body) async throws -> R.Answer where R.Answer: Decodable {
        try Core.decoded(R.Answer.self, from: await send("POST", R.path, try JSONEncoder().encode(body), overLimit: false))
    }

    /// `post`, with the person's leave to go over today's AI limit, as the page sends one again once they say yes to
    /// its question.
    func postOverLimit<R: PostRoute>(_ route: R.Type, _ body: R.Body) async throws -> R.Answer
        where R.Answer: Decodable
    {
        try Core.decoded(R.Answer.self, from: await send("POST", R.path, try JSONEncoder().encode(body), overLimit: true))
    }

    /// A route that answers no JSON (a mail body's frame, an attachment): its bytes and their type, or its problem.
    func document<R: GetRoute>(_ route: R.Type, _ query: KeyValuePairs<String, String?> = [:]) async throws -> NotJSON
        where R.Answer == NotJSON
    {
        try await bytes(at: R.path + Core.query(query))
    }

    /// The bytes a route answers that aren't JSON, by the URL the server names them with (a document's download).
    func bytes(at target: String) async throws -> NotJSON {
        guard target.hasPrefix("/api/") else {
            throw Problem(CoreAnswer(status: 400, contentType: "", headers: [], body: Data()))
        }
        let answer = await send("GET", target, Data(), overLimit: false)
        guard (200..<300).contains(answer.status) else { throw Problem(answer) }
        return NotJSON(data: answer.body, contentType: answer.contentType)
    }
}
