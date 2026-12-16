import Foundation
import Testing
@testable import YTMDLAppleSupport
@testable import YTMDLCore

/// A server with `library.changes` and two tracks.
private final class ChangesProtocol: URLProtocol, @unchecked Sendable {
    struct Script: Sendable { var status = 200; var features = #"["library.changes"]"#; var requests: [String] = [] }
    // Tests of this suite run one after the other.
    nonisolated(unsafe) private static var script = Script()
    private static let lock = NSLock()
    static func set(_ change: (inout Script) -> Void) { lock.withLock { change(&script) } }
    static var requests: [String] { lock.withLock { script.requests } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let url = request.url!
        let script = Self.lock.withLock {
            if url.path.hasSuffix("/library/changes") { Self.script.requests.append(URLComponents(url: url, resolvingAgainstBaseURL: false)!.queryItems!.first { $0.name == "cursor" }?.value ?? "") }
            return Self.script
        }
        var status = 200
        let body: String
        if url.path.hasSuffix("/library/changes") {
            status = script.status
            let first = !url.query()!.contains("cursor=")
            let row = { (id: String, title: String) in #"{"id":"\#(id)","title":"\#(title)","duration_ms":1,"title_key":"\#(title.lowercased())","created_at":"2026-01-01T00:00:00Z"}"# }
            let tracks = first ? row("t1", "Beta") + "," + row("t2", "Anton") : ""
            body = status == 200
                ? #"{"data":{"artists":[],"releases":[],"tracks":[\#(tracks)],"deleted":{"artists":[],"releases":[],"tracks":[]}},"meta":{"cursor":"c\#(first ? 1 : 2)","has_more":false,"full":\#(first)}}"#
                : #"{"error":{"code":"UNAUTHORIZED","message":"Session expired"}}"#
        } else if url.path.hasSuffix("/library/stats") {
            body = #"{"data":{"total_artists":0,"total_releases":0,"total_tracks":2}}"#
        } else { status = 404; body = "{}" }
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8)); client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@Suite(.serialized) @MainActor struct LocalLibraryTests {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Library-" + UUID().uuidString)
    init() { ChangesProtocol.set { $0 = .init() } }

    private func client(_ server: String = "https://fixture.example") throws -> APIClient {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ChangesProtocol.self]
        return try APIClient(server: ServerAddress(server), persist: false, configuration: configuration)
    }
    private func wait(_ library: LocalLibrary, until condition: () -> Bool) async {
        for _ in 0..<500 where !condition() { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(library.phase)")
    }
    private var stored: [String] { (try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? [] }

    @Test func copiesOnceAndKeepsItForTheSameAccount() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false }), client = try client()
        library.update(client: client, userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        #expect(library.info?.tracks == 2 && library.expected == 2)
        let rows = try #require(library.rows?.listing(.init(.tracks, sort: .title)).rows)
        #expect(try rows.map { try library.rows?.tracks([$0])[$0]?.title } == ["Anton", "Beta"])

        // An expired session or another start of the app: only changes follow.
        library.detach()
        #expect(library.phase == .off && library.rows == nil && stored.count == 1)
        let next = LocalLibrary(root: root, constrained: { false })
        next.update(client: client, userID: "u", available: true)
        await wait(next) { next.phase == .ready }
        #expect(ChangesProtocol.requests == ["", "c1"])
        #expect(next.info?.tracks == 2)
    }
    @Test func anOlderServerIsNeverAsked() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false })
        library.update(client: try client(), userID: "u", available: false)
        try await Task.sleep(for: .milliseconds(50))
        #expect(library.phase == .off && ChangesProtocol.requests.isEmpty && stored.isEmpty)
    }
    @Test func anExpiredSessionIsReportedAndKeepsTheCopy() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false }), client = try client()
        var expired = 0
        library.onSessionExpired = { _ in expired += 1; library.detach() }
        library.update(client: client, userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        ChangesProtocol.set { $0.status = 401 }
        library.sync()
        await wait(library) { expired == 1 }
        #expect(stored.count == 1)
        ChangesProtocol.set { $0.status = 200 }
        library.update(client: client, userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        #expect(ChangesProtocol.requests == ["", "c1", "c1"])
    }
    @Test func lowDataModeWaitsForATap() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { true })
        library.update(client: try client(), userID: "u", available: true)
        await wait(library) { library.phase == .waiting }
        #expect(ChangesProtocol.requests.isEmpty)
        library.sync(insist: true)
        await wait(library) { library.phase == .ready }
        // Changes are small and come in Low Data Mode too.
        library.sync()
        await wait(library) { ChangesProtocol.requests.count == 2 && library.phase == .ready }
    }
    @Test func signingOutDeletesTheCopyAndAnotherAccountReplacesIt() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false }), client = try client()
        library.update(client: client, userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        let first = stored
        library.update(client: client, userID: "other", available: true)
        await wait(library) { library.phase == .ready }
        #expect(stored.count == 1 && stored != first)
        await library.remove(server: client.server, userID: "other")
        #expect(stored.isEmpty && library.phase == .off && library.rows == nil)
    }
    @Test func aServerErrorKeepsWhatIsThereAndTriesAgain() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, pause: .milliseconds(50), constrained: { false })
        ChangesProtocol.set { $0.status = 503 }
        library.update(client: try client(), userID: "u", available: true)
        await wait(library) { if case .failed = library.phase { true } else { false } }
        ChangesProtocol.set { $0.status = 200 }
        await wait(library) { library.info?.tracks == 2 }
    }
}
