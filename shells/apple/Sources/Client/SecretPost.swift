import Foundation

/// How a secret a person types reaches the core: straight to its route, in a body encoded here, whose bytes are written
/// over once the core has answered. The core keeps it in the Keychain (in a test or a demo, the file standing in
/// for it) and never answers with it, its length or any part of it.
///
/// Swift gives no way to wipe a `String`, so a field's text is let go of as soon as it is sent: the field is emptied,
/// and nothing here keeps, logs or describes it.
enum SecretPost {
    /// POST `body` to `route` and read its answer, as `Core.post` does, with the encoded body overwritten after.
    static func post<R: PostRoute>(_ core: Core, _ route: R.Type, _ body: R.Body) async throws -> R.Answer
        where R.Answer: Decodable
    {
        var sent = try JSONEncoder().encode(body)
        let answer = await core.send("POST", R.path, sent)
        sent.resetBytes(in: 0..<sent.count)
        return try Core.decoded(R.Answer.self, from: answer)
    }
}
