import XCTest

/// Signing in to an account with its provider, in the browser (#47): what the sheet asks for instead of a password, how
/// the sign-in goes over the core's routes, and what the account's card says of one that ended.
@MainActor
final class AccountSignInTests: XCTestCase {
    private typealias F = StatusFixtures

    private let dee = "dee@outlook.com"
    private let page = "https://login.example.test/authorize?state=1"
    private let imapHelp = API.Link(url: "https://support.example.test/imap", words: "How to turn on IMAP at Outlook.com")

    /// Microsoft's preset, where MailMind can sign in there: for an address at its own domain, or (not `sure`) for one
    /// whose domain's mail its servers take.
    private func microsoft(sure: Bool = true) -> API.PresetFound {
        API.PresetFound(
            domain: sure ? "outlook.com" : "acme.example.test", link: imapHelp, name: "Microsoft",
            note: "You sign in on Microsoft's page.", ok: true, preset: .microsoft,
            settings: API.PresetSettings(host: "outlook.office365.com", port: 993, smtpHost: "smtp-mail.outlook.com",
                                         smtpPort: 587, smtpStarttls: true, starttls: false, type: "imap"),
            signIn: .microsoft, supported: true, sure: sure)
    }

    // MARK: The form

    func testAnAddressThatSignsInWithItsProviderIsAskedForNoServerAndNoPassword() {
        var draft = AccountDraft()
        draft.email = dee
        draft.password = "typed before the address said whose it is"
        XCTAssertNil(draft.signsIn)
        draft.take(microsoft())
        XCTAssertEqual(draft.signsIn, .microsoft)
        XCTAssertFalse(draft.unsupported || draft.typesPassword)
        XCTAssertNil(draft.credential, "nothing typed is sent as its password")
        XCTAssertNil(draft.presetWords, "no settings show, so none are said to be filled in")
        XCTAssertEqual(draft.note, "You sign in on Microsoft's page.")
        XCTAssertEqual(draft.link, imapHelp)

        draft.take(API.PresetFound(domain: "example.test", ok: true, supported: true, sure: false))
        XCTAssertNil(draft.signsIn, "another address is Other IMAP again")
        XCTAssertTrue(draft.typesPassword)
    }

    func testAnOrganisationsAddressSignsInOnceItsOfferIsTaken() {
        var draft = AccountDraft()
        draft.email = "ada@acme.example.test"
        draft.take(microsoft(sure: false))
        XCTAssertNil(draft.signsIn, "its mail may be read elsewhere: the person says")
        draft.useFound()
        XCTAssertEqual(draft.signsIn, .microsoft)
    }

    func testASavedAccountThatSignsInKeepsItsSignInThroughAnEdit() {
        let draft = AccountDraft(editing: F.account(dee, alias: "Dee", style: "signed_in", with: "microsoft"))
        XCTAssertEqual(draft.signsIn, .microsoft)
        XCTAssertFalse(draft.typesPassword)
        XCTAssertNil(draft.body.credential)
        XCTAssertNil(draft.problem)
        XCTAssertEqual(draft.test, API.TryBody(email: dee))
        XCTAssertNil(AccountDraft(editing: F.account("ada@example.test")).signsIn)
    }

    func testTheNameAndSignatureTypedAreKeptAfterTheSignIn() {
        var draft = AccountDraft()
        draft.email = " \(dee) "
        XCTAssertNil(draft.named, "neither was typed")
        draft.alias = " Dee "
        XCTAssertEqual(draft.named, API.AccountBody(alias: "Dee", email: dee, signature: ""))

        var saved = AccountDraft(editing: F.account(dee, alias: "Dee", style: "signed_in", with: "microsoft"))
        saved.alias = ""
        XCTAssertEqual(saved.named, API.AccountBody(alias: "", email: dee, signature: ""), "an edit may take them out")
    }

    // MARK: The sign-in

    private func stands(_ state: API.SignInState, says: String? = nil, link: API.Link? = nil) -> API.SignInStands {
        API.SignInStands(link: link, ok: true, says: says, state: state)
    }

    /// A core that begins a sign-in, and says how it stands as `answers` do in turn.
    private func core(_ answers: API.SignInStands...) -> DeskRoutes {
        let routes = DeskRoutes()
        routes.answer("POST", API.Post.AccountsSignIn.path, API.SignInBegun(id: "s1", ok: true, url: page))
        routes.answer("POST", API.Post.AccountsSignInEnd.path, API.SignInEnded(ok: true))
        for answer in answers { routes.answer("GET", API.Get.AccountsSignIn.path, answer) }
        return routes
    }

    /// The clock moved to the sign-in's next question, once it waits to ask it.
    private func untilItAsks(_ seams: TestSeams) async {
        await deskEventually { !seams.clock.pending.isEmpty }
        await seams.clock.advance(by: AccountSignIn.askEvery)
    }

    func testTheProvidersPageOpensInTheBrowserAndTheCoreIsAskedUntilTheAccountIsSaved() async {
        let seams = TestSeams()
        defer { seams.restore() }
        let routes = core(stands(.waiting), stands(.checking), stands(.done)), signIn = AccountSignIn()
        let run = Task { await signIn.run(.microsoft, to: dee, calls: routes) }
        await deskEventually { !seams.clock.pending.isEmpty }
        XCTAssertEqual(seams.links.opened, [URL(string: page)!])
        XCTAssertEqual(signIn.stands, .waiting(page: URL(string: page)!))
        XCTAssertEqual(routes.sent("POST", API.Post.AccountsSignIn.path).map(\.body),
                       [.object(["email": .string(dee), "with": .string("microsoft")])])
        XCTAssertEqual(routes.sent("GET", API.Get.AccountsSignIn.path), [], "asked a second later")
        await untilItAsks(seams)
        await untilItAsks(seams)
        await deskEventually { signIn.stands == .checking }
        await untilItAsks(seams)
        let saved = await run.value
        XCTAssertEqual(saved, AccountSignIn.Saved(but: nil))
        XCTAssertEqual(signIn.stands, .idle)
        XCTAssertEqual(routes.sent("GET", API.Get.AccountsSignIn.path).map(\.query),
                       Array(repeating: ["id": "s1"], count: 3))
        XCTAssertEqual(routes.sent("POST", API.Post.AccountsSignInEnd.path), [], "nothing is left to give up")
    }

    func testAnAccountThatReadsAndCantSendIsSavedAndSaysSo() async {
        let seams = TestSeams()
        defer { seams.restore() }
        let routes = core(stands(.done, says: "Reading mail works, but it can't send.")), signIn = AccountSignIn()
        let run = Task { await signIn.run(.microsoft, to: dee, calls: routes) }
        await untilItAsks(seams)
        let saved = await run.value
        XCTAssertEqual(saved, AccountSignIn.Saved(but: .failed("Reading mail works, but it can't send.")))
    }

    func testASignInThatFailedOrCantBeginSaysWhyAndSavesNothing() async {
        let seams = TestSeams()
        defer { seams.restore() }
        let signIn = AccountSignIn()
        let refusing = core(stands(.failed, says: "Sign in again, with this address.", link: imapHelp))
        let run = Task { await signIn.run(.microsoft, to: dee, calls: refusing) }
        await untilItAsks(seams)
        let refused = await run.value
        XCTAssertNil(refused)
        XCTAssertEqual(signIn.stands, .failed("Sign in again, with this address.", link: imapHelp))

        let none = DeskRoutes()
        none.refuse("POST", API.Post.AccountsSignIn.path, status: 400, detail: "MailMind can't sign in with Microsoft yet")
        let begun = await signIn.run(.microsoft, to: dee, calls: none)
        XCTAssertNil(begun)
        XCTAssertEqual(signIn.stands, .failed("MailMind can't sign in with Microsoft yet", link: nil))
        XCTAssertEqual(seams.links.opened.count, 1, "no page to open")
    }

    func testASignInStoppedIsGivenUpAndAsksNoMore() async {
        let seams = TestSeams()
        defer { seams.restore() }
        let routes = core(stands(.waiting)), signIn = AccountSignIn()
        let run = Task { await signIn.run(.microsoft, to: dee, calls: routes) }
        await untilItAsks(seams)
        await deskEventually { !seams.clock.pending.isEmpty }
        signIn.stop(calls: routes)
        XCTAssertEqual(signIn.stands, .idle)
        await seams.clock.advance(by: .seconds(5))
        let saved = await run.value
        XCTAssertNil(saved)
        XCTAssertEqual(routes.sent("GET", API.Get.AccountsSignIn.path).count, 1)
        signIn.stop(calls: routes)
        await deskEventually { !routes.sent("POST", API.Post.AccountsSignInEnd.path).isEmpty }
        XCTAssertEqual(routes.sent("POST", API.Post.AccountsSignInEnd.path).map(\.body),
                       [.object(["id": .string("s1")])], "once: no other was under way")
    }

    // MARK: A sign-in that ended

    func testASignInThatEndedIsFixedBySigningInAgainAndByNothingElse() {
        func fix(_ kind: String) -> AccountFix? {
            AccountFix.of(kind: kind, type: "imap", error: nil, credential: "signed_in", appPasswords: true,
                          signedIn: .microsoft)
        }
        XCTAssertEqual(fix("AUTH"), .signIn(.microsoft))
        XCTAssertNil(fix("NETWORK"), "its server is its provider's, never typed")
        XCTAssertEqual(AccountFix.signIn(.microsoft).button, "Sign In Again…")
        XCTAssertNil(AccountFix.providerPage(microsoft(), host: "outlook.office365.com"), "it takes no app password")

        let words = HealthRow.words(kind: "AUTH", error: "SignInNeeded", type: "imap", credential: "signed_in",
                                    providerPage: nil, signedIn: .microsoft)
        XCTAssertEqual(words.text, "Microsoft wants you to sign in again. Until then, no mail comes and none goes.")
        XCTAssertNil(words.link)
        XCTAssertEqual(words.fix, .signIn(.microsoft))
    }

    func testATestOfASignInThatEndedIsTheSyncsTroubleSaidInFull() {
        let out = API.AccountsTestAnswer.couldntLogIn(
            API.CouldntLogIn(connect: false, error: "sign in needed", link: imapHelp, ok: true, says: "Sign in again."))
        XCTAssertEqual(Tested.kind(of: out), "AUTH")
        XCTAssertTrue(Tested.saidInFull("sign in needed") && Tested.saidInFull("SMTP sign in needed"))
    }
}
