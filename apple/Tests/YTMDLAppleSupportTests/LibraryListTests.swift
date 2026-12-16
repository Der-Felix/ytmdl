import Foundation
import Testing
@testable import YTMDLAppleSupport
@testable import YTMDLCore

/// A server with 2,345 titles "0" to "2344" that answers by position.
private final class WindowsProtocol: URLProtocol, @unchecked Sendable {
    static let total = 2_345
    struct Script: Sendable { var status = 200; var total = WindowsProtocol.total; var requests: [String] = [] }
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
        let body: String
        if script.status != 200 { body = #"{"error":{"code":"INTERNAL","message":"no"}}"# }
        else if index {
            body = #"{"data":{"total":\#(script.total),"step":1000,"positions":["p1000","p2000"],"letters":[{"letter":"\u0023","start":0,"count":1500},{"letter":"A","start":1500,"count":845}]}}"#
        } else {
            let first = (Int((query["after"] ?? "").dropFirst()) ?? 0) + (Int(query["offset"] ?? "0") ?? 0), limit = Int(query["limit"] ?? "") ?? 0
            let rows = (first..<max(first, min(script.total, first + limit))).map { #"{"id":"t\#($0)","title":"\#($0)","artists":[],"album":"","duration_ms":1}"# }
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
        await list.show(query, from: .server(client), model: model)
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
        await list.show(query, from: .server(client), model: model)
        #expect(WindowsProtocol.requests.count == 3)
        // The last window is shorter, and nothing lies behind it.
        await list.need(2_344, model: model)
        await wait { list.item(at: 2_344) != nil }
        #expect(list.item(at: 2_345) == nil && list.item(at: -1) == nil)
    }
    @Test func aRowThatFliesByAsksForNothing() async {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client), model: model)
        let flying = Task { await list.need(1_000, model: model) }
        await Task.yield(); flying.cancel(); await flying.value
        #expect(WindowsProtocol.requests.count == 2)
    }
    @Test func aFailureKeepsTheRowsAndCanBeTriedAgain() async {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client), model: model)
        WindowsProtocol.set { $0.status = 500 }
        await list.need(500, model: model)
        await wait { list.windowFailure != nil }
        #expect(list.item(at: 0) != nil && list.phase == .ready)
        await list.show(query, from: .server(client), reload: true, model: model)
        #expect(list.item(at: 0) != nil && list.phase == .ready && list.windowFailure != nil)
        WindowsProtocol.set { $0.status = 200 }
        let version = list.version
        list.retry()
        #expect(list.windowFailure == nil && list.version > version)
        await list.need(500, model: model)
        await wait { list.item(at: 500) != nil }
        // Without any rows, the reason takes their place.
        WindowsProtocol.set { $0.status = 500 }
        let other = LibraryList<Track>()
        await other.show(query, from: .server(client), model: model)
        guard case .failed = other.phase else { Issue.record("\(other.phase)"); return }
    }
    @Test func aQueueHoldsTheRowsAroundTheTap() async throws {
        let list = LibraryList<Track>()
        await list.show(query, from: .server(client), model: model)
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
