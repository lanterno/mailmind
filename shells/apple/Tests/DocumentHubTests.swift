import Foundation
import XCTest

/// The Document Hub's Quick Look (#2): the file itself, fetched by its own URL and marked as mail's, never the page's
/// preview document, which the in-process core can only make a note of for a PDF.
final class DocumentHubTests: XCTestCase {
    /// Every target asked, and the bytes each answers: the file's own, or a note saved under its name.
    actor Asked {
        var targets: [String] = []
        func ask(_ target: String) { targets.append(target) }
    }

    func testAFileIsLookedAtByItsOwnBytesMarkedAsMailsAndNotByItsPreview() async throws {
        let pdf = Data("%PDF-1.4 fictional".utf8)
        let doc = API.Document(
            account: "ada@example.test", filename: "invoice.pdf", folder: "INBOX", from: "Dee <dee@example.test>",
            group: "dee@example.test", key: 7, kind: .pdf, partId: "2",
            preview: "/api/message/attachment/preview.html?key=7&folder=INBOX&uid=3&part_id=2", size: pdf.count,
            subject: "An invoice", uid: 3, url: "/api/message/attachment?key=7&folder=INBOX&uid=3&part_id=2",
            when: "2026-11-02T09:00:00+00:00")
        let asked = Asked()
        let wire = Wire(send: { _, target, _ in
            await asked.ask(target)
            let body = target == doc.url ? pdf : Data("<p>This file can’t be previewed.</p>".utf8)
            return CoreAnswer(status: 200, contentType: "application/octet-stream", headers: [], body: body)
        })
        let base = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: base) }

        let url = try await DocumentHub.fileToLook(at: doc, from: wire, in: base)

        let targets = await asked.targets
        XCTAssertEqual(targets, [doc.url], "the file's own URL, never its preview")
        XCTAssertEqual(try Data(contentsOf: url), pdf)
        XCTAssertEqual(url.lastPathComponent, "invoice.pdf")
        let quarantine = try url.resourceValues(forKeys: [.quarantinePropertiesKey]).quarantineProperties
        XCTAssertEqual(quarantine?[kLSQuarantineTypeKey as String] as? String, kLSQuarantineTypeEmailAttachment as String)
        XCTAssertEqual(quarantine?[kLSQuarantineAgentNameKey as String] as? String, "MailMind")
    }
}
