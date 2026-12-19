import Foundation
import Testing
@testable import YTMDLAppleSupport
@testable import YTMDLCore

/// A server with 2,345 titles "0" to "2344" that answers by position.
private final class WindowsProtocol: URLProtocol, @unchecked Sendable {
    static let total = 2_345
    struct Script: Sendable { var status = 200; var total = WindowsProtocol.total; var delay = 0.0; var requests: [String] = []
        /// Other names, another title in the first row, and windows with a row too few, after a time.
        var prefix = "", first = 0, short = false, windowDelay = 0.0 }
    // Tests of this suite run one after the other.
    nonisolated(unsafe) private static var script = Script()
    private static let lock = NSLock()
    static func set(_ change: (inout Script) -> Void) { lock.withLock { change(&script) } }
    static var requests: [String] { lock.withLock { script.requests } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let url = request.url!
        let query = Dictionary((URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []).map { ($0.name, $0.value ?? "") }) { $1 }
        let index = url.path.contains("/library/index/")
        let script = Self.lock.withLock {
            Self.script.requests.append(index ? "index" : "\(query["after"] ?? "-")+\(query["offset"] ?? "0")")
            return Self.script
        }
        let later = !index && query["offset"] ?? "0" != "0"
        if later { Thread.sleep(forTimeInterval: script.windowDelay) } else if script.delay > 0 { Thread.sleep(forTimeInterval: script.delay) }
        let body: String
        if script.status != 200 { body = #"{"error":{"code":"INTERNAL","message":"no"}}"# }
        else if index {
            body = #"{"data":{"total":\#(script.total),"step":1000,"positions":["p1000","p2000"],"letters":[{"letter":"\u0023","start":0,"count":1500},{"letter":"A","start":1500,"count":845}]}}"#
        } else {
            let first = (Int((query["after"] ?? "").dropFirst()) ?? 0) + (Int(query["offset"] ?? "0") ?? 0), limit = Int(query["limit"] ?? "") ?? 0
            let rows = (first..<max(first, min(script.total, first + limit) - (later && script.short ? 1 : 0))).map { $0 + script.first }.map { #"{"id":"t\#($0)","title":"\#(script.prefix)\#($0)","artists":[],"album":"","duration_ms":1}"# }
            body = #"{"data":[\#(rows.joined(separator: ","))],"meta":{"count":\#(rows.count),"next":"x"}}"#
        }
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: url, statusCode: script.status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8)); client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@Suite(.serialized) @MainActor struct LibraryListTests {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-List-" + UUID().uuidString)
    private let query = LibraryQuery(.tracks, sort: .title)
    private let model: AppModel
    private let client: APIClient
    init() throws {
        WindowsProtocol.set { $0 = .init() }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [WindowsProtocol.self]
        client = try APIClient(server: ServerAddress("https://fixture.example"), persist: false, configuration: configuration)
        model = AppModel(localLibrary: LocalLibrary(root: root, constrained: { false }))
        model.client = client
    }
    private func wait(_ condition: () -> Bool) async {
        for _ in 0..<500 where !condition() { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(condition())
    }

    @Test func aWindowIsFetchedWhereTheRowIs() async {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        #expect(list.filled && list.count == 2_345 && list.letters.map(\.start) == [0, 1500])
        #expect(Set(WindowsProtocol.requests) == ["index", "+0"])
        #expect(list.item(at: 99)?.title == "99" && list.item(at: 100) == nil)
        await list.need(2_150, model: model)
        await wait { list.item(at: 2_150) != nil }
        // Every row of the window is there, and the window begins at a hundred.
        #expect(list.item(at: 2_100)?.title == "2100" && list.item(at: 2_199)?.title == "2199")
        #expect(WindowsProtocol.requests.last == "p2000+100")
        await list.need(2_101, model: model)
        // Shown again without a change: nothing is asked.
        await list.show(query, from: .server(client, revision: 0), model: model)
        #expect(WindowsProtocol.requests.count == 3)
        // The last window is shorter, and nothing lies behind it.
        await list.need(2_344, model: model)
        await wait { list.item(at: 2_344) != nil }
        #expect(list.item(at: 2_345) == nil && list.item(at: -1) == nil)
    }
    @Test func aRowThatFliesByAsksForNothing() async {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        let flying = Task { await list.need(1_000, model: model) }
        await Task.yield(); flying.cancel(); await flying.value
        #expect(WindowsProtocol.requests.count == 2)
    }
    @Test func aFailureKeepsTheRowsAndCanBeTriedAgain() async {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        WindowsProtocol.set { $0.status = 500 }
        await list.need(500, model: model)
        await wait { list.windowFailure != nil }
        #expect(list.item(at: 0) != nil && list.phase == .ready)
        await list.show(query, from: .server(client, revision: 0), reload: true, model: model)
        #expect(list.item(at: 0) != nil && list.phase == .ready && list.windowFailure != nil)
        WindowsProtocol.set { $0.status = 200 }
        let version = list.version
        // Without a source, only the rows on screen ask again.
        await list.retry(model)
        #expect(list.windowFailure == nil && list.version > version)
        await list.need(500, model: model)
        await wait { list.item(at: 500) != nil }
        // Without any rows, the reason takes their place.
        WindowsProtocol.set { $0.status = 500 }
        let other = LibraryList<Track>()
        await other.show(query, from: .server(client, revision: 0), model: model)
        guard case .failed = other.phase else { Issue.record("\(other.phase)"); return }
    }
    @Test func everyFailedWindowIsNamedUntilItArrives() async {
        model.serverFeatures = ServerFeatures(["library.windows"])
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        WindowsProtocol.set { $0.status = 500 }
        await list.need(500, model: model)
        await wait { list.windowFailure != nil }
        WindowsProtocol.set { $0.status = 200 }
        await list.need(600, model: model)
        await wait { list.item(at: 600) != nil }
        #expect(list.windowFailure != nil && list.item(at: 500) == nil)
        await list.need(500, model: model)
        await wait { list.item(at: 500) != nil }
        #expect(list.windowFailure == nil)
        // The list itself did not answer: trying again asks for it.
        WindowsProtocol.set { $0.status = 500 }
        await list.show(query, from: .server(client, revision: 1), model: model)
        #expect(list.windowFailure != nil && list.item(at: 500) != nil)
        WindowsProtocol.set { $0.status = 200; $0.total = 2_000; $0.requests = [] }
        await list.retry(model)
        #expect(list.windowFailure == nil && list.count == 2_000 && WindowsProtocol.requests.contains("index"))
    }
    @Test func anotherOrderThatFailsDoesNotShowTheOldRows() async {
        let list = LibraryList<Track>(), recent = LibraryQuery(.tracks, sort: .recent)
        await list.show(query, from: .server(client, revision: 0), model: model)
        WindowsProtocol.set { $0.status = 500 }
        await list.show(recent, from: .server(client, revision: 0), model: model)
        guard case .failed = list.phase else { Issue.record("\(list.phase)"); return }
        #expect(list.count == 0 && list.item(at: 0) == nil && list.query == recent && list.wanted == recent)
        WindowsProtocol.set { $0.status = 200 }
        await list.show(recent, from: .server(client, revision: 0), model: model)
        #expect(list.filled && list.query == recent)
    }
    @Test func theLastChoiceWins() async {
        let list = LibraryList<Track>(), recent = LibraryQuery(.tracks, sort: .recent), source = LibrarySource.server(client, revision: 0)
        await list.show(query, from: source, model: model)
        WindowsProtocol.set { $0.delay = 0.1; $0.requests = [] }
        let other = Task { await list.show(recent, from: source, model: model) }
        await wait { !WindowsProtocol.requests.isEmpty }
        // Back to what is still there, which needs no answer.
        await list.show(query, from: source, model: model)
        await other.value
        #expect(list.query == query && list.filled)
        // Signed out meanwhile: nothing comes back.
        let late = Task { await list.show(recent, from: source, model: model) }
        await wait { WindowsProtocol.requests.count >= 3 }
        list.reset()
        await late.value
        #expect(list.phase == .idle && list.count == 0 && list.query == nil)
    }
    @Test func aNewAnswerOfTheServerChecksTheList() async {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        await list.need(500, model: model)
        await wait { list.item(at: 500) != nil }
        let version = list.version
        // Nothing changed: the rows on screen are not touched.
        await list.show(query, from: .server(client, revision: 1), model: model)
        #expect(list.version == version && list.item(at: 500) != nil && WindowsProtocol.requests.filter { $0 == "index" }.count == 2)
        // Something did: the old rows stay until the new ones are there.
        WindowsProtocol.set { $0.total = 2_346; $0.requests = [] }
        await list.show(query, from: .server(client, revision: 2), model: model)
        #expect(list.count == 2_346 && list.version > version && list.item(at: 500)?.title == "500")
        await list.need(500, model: model)
        await wait { WindowsProtocol.requests.contains("+500") }
    }
    @Test func askedForEveryRowIsReadAgain() async {
        model.serverFeatures = ServerFeatures(["library.windows"])
        let list = LibraryList<Track>(), source = LibrarySource.server(client, revision: 0)
        await list.show(query, from: source, model: model)
        await list.need(500, model: model)
        await wait { list.item(at: 500) != nil }
        // The index is the same, but a title in the middle has another name.
        WindowsProtocol.set { $0.prefix = "New "; $0.requests = [] }
        let version = list.version
        await list.show(query, from: source, reload: true, model: model)
        #expect(list.version > version && list.item(at: 0)?.title == "New 0" && list.item(at: 500)?.title == "500")
        await list.need(500, model: model)
        await wait { list.item(at: 500)?.title == "New 500" }
    }
    @Test func aLateWindowDoesNotUndoAChoice() async {
        model.serverFeatures = ServerFeatures(["library.windows"])
        let list = LibraryList<Track>(), recent = LibraryQuery(.tracks, sort: .recent)
        await list.show(query, from: .server(client, revision: 0), model: model)
        list.repairPause = .zero
        // The window is too short, which asks for the whole list again.
        WindowsProtocol.set { $0.short = true; $0.windowDelay = 0.1; $0.delay = 0.3; $0.requests = [] }
        let window = Task { await list.need(500, model: model) }
        await wait { !WindowsProtocol.requests.isEmpty }
        let choice = Task { await list.show(recent, from: .server(client, revision: 0), model: model) }
        await choice.value; await window.value
        #expect(list.query == recent && list.wanted == recent && list.filled)
    }
    @Test func aRowOfTheOrderBeforeAsksForNothing() async {
        let list = LibraryList<Track>(), recent = LibraryQuery(.tracks, sort: .recent), source = LibrarySource.server(client, revision: 0)
        await list.show(query, from: source, model: model)
        // Its pause ends when the other order is there already.
        let row = Task { await list.need(500, model: model) }
        await Task.yield()
        await list.show(recent, from: source, model: model)
        WindowsProtocol.set { $0.requests = [] }
        await row.value
        try? await Task.sleep(for: .milliseconds(100))
        #expect(WindowsProtocol.requests.isEmpty && list.item(at: 500) == nil)
    }
    @Test func aRefreshClearsAFailure() async {
        model.serverFeatures = ServerFeatures(["library.windows"])
        let list = LibraryList<Track>(), source = LibrarySource.server(client, revision: 0)
        await list.show(query, from: source, model: model)
        WindowsProtocol.set { $0.status = 500 }
        await list.need(500, model: model)
        await wait { list.windowFailure != nil }
        WindowsProtocol.set { $0.status = 200 }
        await list.show(query, from: source, reload: true, model: model)
        #expect(list.windowFailure == nil)
    }
    @Test func aTapPlaysTheRowThatIsShown() async throws {
        model.serverFeatures = ServerFeatures(["library.windows"])
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        await list.need(500, model: model)
        await wait { list.item(at: 500) != nil }
        // One title more above: what was in row 510 is in row 511 now.
        WindowsProtocol.set { $0.total = 2_346; $0.first = -1 }
        await list.show(query, from: .server(client, revision: 1), model: model)
        #expect(list.item(at: 510)?.title == "510")
        let queue = try await list.stretch(around: 510)
        #expect(queue.items[queue.start].title == "510" && queue.items.count == 500)
    }
    @Test func aDamagedCopyIsNotReadAnyMore() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        model.serverFeatures = ServerFeatures(["library.windows"])
        let writer = LibraryCopyWriter(directory: root)
        try await writer.open(); try await writer.startOver(); try await writer.finish()
        var whole = try Data(contentsOf: #require(await writer.completeFile))
        whole[18] = 1; whole[19] = 1 // a file on its own, without a log beside it
        // The first page says what the file is; everything behind it is lost.
        let file = root.appendingPathComponent("damaged.sqlite")
        try (whole.prefix(4_096) + Data(repeating: 7, count: whole.count - 4_096)).write(to: file)
        let reader = try LibraryReader(url: file)
        #expect(throws: SQLiteError.self) { try reader.listing(query) }
        let list = LibraryList<Track>()
        await list.show(query, from: .copy(rows: reader, lists: reader, revision: 1), model: model)
        #expect(list.filled && list.count == 2_345, "The server answers instead.")
    }
    @Test func aQueueHoldsTheRowsAroundTheTap() async throws {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client, revision: 0), model: model)
        let near = try await list.stretch(around: 120)
        #expect(near.items.count == 500 && near.start == 120 && near.items[near.start].title == "120")
        let far = try await list.stretch(around: 2_100)
        #expect(far.items.map(\.title) == (2_100..<2_345).map(String.init) && far.start == 0)
        let odd = try await list.stretch(around: 1_234)
        #expect(odd.items.map(\.title) == (1_234..<1_734).map(String.init) && odd.start == 0)
        let mixed = try await list.sample()
        #expect(mixed.count > 400 && Set(mixed.map(\.id)).count == mixed.count)
    }
    @Test func theCopyAnswersWithoutTheServer() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let writer = LibraryCopyWriter(directory: root)
        try await writer.open(); try await writer.startOver()
        let rows = (0..<700).map { #"{"id":"t\#($0)","title":"\#($0)","duration_ms":1,"title_key":"\#(String(format: "%010d", $0))","created_at":"2026-01-01T00:00:00Z"}"# }
        let page = #"{"data":{"artists":[],"releases":[],"tracks":[\#(rows.joined(separator: ","))],"deleted":{"artists":[],"releases":[],"tracks":[]}},"meta":{"cursor":"c","has_more":false,"full":true}}"#
        try await writer.store(JSONDecoder().decode(LibraryChangesPage.self, from: Data(page.utf8)))
        try await writer.finish()
        let file = try #require(await writer.completeFile)
        func source(_ revision: Int) throws -> LibrarySource { .copy(rows: try LibraryReader(url: file), lists: try LibraryReader(url: file), revision: revision) }
        let list = LibraryList<Track>()
        await list.show(query, from: try source(1), model: model)
        #expect(list.count == 700 && list.item(at: 699)?.title == "699" && list.letters.map(\.letter) == ["#"])
        let version = list.version
        await list.show(query, from: try source(1), model: model)
        #expect(list.version == version)
        await list.show(query, from: try source(2), model: model)
        #expect(list.version > version)
        let stretch = try await list.stretch(around: 600)
        #expect(stretch.items.map(\.title) == (600..<700).map(String.init))
        #expect(try await Set(list.sample().map(\.id)).count == 500)
        #expect(WindowsProtocol.requests.isEmpty)
    }
    @Test func theSourceFollowsWhatTheServerOffers() {
        #expect(model.librarySource == nil)
        model.serverFeatures = ServerFeatures(["library.windows"])
        guard case .server = model.librarySource else { Issue.record("no source"); return }
        model.offlineMode = true
        #expect(model.librarySource == nil)
    }
}
