import Foundation
import SQLite3
import Testing
@testable import YTMDLAppleSupport
@testable import YTMDLCore

/// A server with `library.changes` and two tracks.
private final class ChangesProtocol: URLProtocol, @unchecked Sendable {
    struct Script: Sendable { var status = 200; var logout = 204; var failsAfterAPage = false; var delay = 0.0; var requests: [String] = []
        /// Sign-outs the server was asked for, and how long it takes to answer.
        var logouts = 0, logoutDelay = 0.0 }
    // Tests of this suite run one after the other.
    nonisolated(unsafe) private static var script = Script()
    private static let lock = NSLock()
    static func set(_ change: (inout Script) -> Void) { lock.withLock { change(&script) } }
    static var requests: [String] { lock.withLock { script.requests } }
    static var logouts: Int { lock.withLock { script.logouts } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let url = request.url!
        let script = Self.lock.withLock {
            if url.path.hasSuffix("/library/changes") { Self.script.requests.append(URLComponents(url: url, resolvingAgainstBaseURL: false)!.queryItems!.first { $0.name == "cursor" }?.value ?? "") }
            if url.path.hasSuffix("/auth/logout") { Self.script.logouts += 1 }
            return Self.script
        }
        if url.path.hasSuffix("/auth/logout") { Thread.sleep(forTimeInterval: script.logoutDelay) }
        if script.delay > 0 && url.path.hasSuffix("/library/changes") { Thread.sleep(forTimeInterval: script.delay) }
        var status = 200
        let body: String
        if url.path.hasSuffix("/library/changes") {
            let first = !url.query()!.contains("cursor=")
            // One page with a change, then an error.
            let half = script.failsAfterAPage && url.query()!.contains("cursor=c1")
            status = script.failsAfterAPage && !half ? 503 : script.status
            let row = { (id: String, title: String) in #"{"id":"\#(id)","title":"\#(title)","duration_ms":1,"title_key":"\#(title.lowercased())","created_at":"2026-01-01T00:00:00Z"}"# }
            let tracks = first ? row("t1", "Beta") + "," + row("t2", "Anton") : half ? row("t3", "Cäsar") : ""
            body = status == 200
                ? #"{"data":{"artists":[],"releases":[],"tracks":[\#(tracks)],"deleted":{"artists":[],"releases":[],"tracks":[]}},"meta":{"cursor":"c\#(first ? 1 : 2)","has_more":\#(half),"full":\#(first)}}"#
                : #"{"error":{"code":"UNAUTHORIZED","message":"Session expired"}}"#
        } else if url.path.hasSuffix("/library/stats") {
            body = #"{"data":{"total_artists":0,"total_releases":0,"total_tracks":2}}"#
        } else if url.path.hasSuffix("/auth/logout") { status = script.logout; body = "{}"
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
        let address = try ServerAddress(server)
        configuration.httpCookieStorage!.setCookie(HTTPCookie(properties: [.domain: address.url.host()!, .path: "/", .name: "ytmdl_csrf", .value: "fixture-only", .secure: "TRUE"])!)
        return try APIClient(server: address, persist: false, configuration: configuration)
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
        // With a copy on the device, an error leaves it in use.
        ChangesProtocol.set { $0.status = 503 }
        await wait(library) { if case .failed = library.phase { true } else { false } }
        #expect(library.info?.tracks == 2 && library.rows != nil)
        ChangesProtocol.set { $0.status = 200 }
        await wait(library) { library.phase == .ready }
    }
    @Test func aDamagedCopyIsReplacedAlsoDuringASync() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false })
        library.update(client: try client(), userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        let old = try #require(library.rows)
        ChangesProtocol.set { $0.delay = 0.1; $0.requests = [] }
        library.sync()
        await wait(library) { !ChangesProtocol.requests.isEmpty }
        library.readingFailed(SQLiteError(SQLITE_CORRUPT), of: old)
        #expect(library.rows == nil)
        // The run on its way ends, and does not bring the damaged file back.
        await wait(library) { library.rows != nil }
        #expect(ChangesProtocol.requests == ["c1", ""] && library.rows !== old)
        #expect(try library.rows?.listing(.init(.tracks, sort: .title)).rows.count == 2)
        await wait(library) { library.phase == .ready }
        // Late news about the old file does not touch the new one.
        library.readingFailed(SQLiteError(SQLITE_CORRUPT), of: old)
        #expect(library.rows != nil)
    }
    @Test func aChangeBeforeAFailureReachesTheLists() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false })
        library.update(client: try client(), userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        var told = 0
        library.onNewContent = { told += 1 }
        let revision = library.revision
        ChangesProtocol.set { $0.failsAfterAPage = true }
        library.sync()
        await wait(library) { if case .failed = library.phase { true } else { false } }
        #expect(library.revision == revision + 1 && told == 1 && library.info?.tracks == 3)
    }
    @Test func aServerWithoutTheFeatureLeavesNoCopyOfAnotherAccount() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false })
        library.update(client: try client(), userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        library.update(client: try client("https://old.example"), userID: "u", available: false)
        await wait(library) { stored.isEmpty }
    }
    @Test func signingInAgainDuringTheRemovalBeginsAfterIt() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false }), client = try client()
        ChangesProtocol.set { $0.delay = 0.1 }
        library.update(client: client, userID: "u", available: true)
        await wait(library) { !ChangesProtocol.requests.isEmpty }
        let removal = Task { await library.remove(server: client.server, userID: "u") }
        while library.phase != .off { await Task.yield() }
        // Nothing was deleted yet: the removal still waits for the run.
        #expect(stored.count == 1)
        library.update(client: client, userID: "u", available: true)
        await removal.value
        await wait(library) { library.phase == .ready }
        // The page on its way belonged to the copy that was removed.
        #expect(ChangesProtocol.requests == ["", ""] && library.info?.tracks == 2 && stored.count == 1)
    }

    // MARK: The app's sign-out

    private func signedIn(waits: Bool = true) async throws -> AppModel {
        let offline = OfflineLibrary(root: root.appendingPathExtension("offline"), startTransfers: false)
        let model = AppModel(offlineLibrary: offline, localLibrary: LocalLibrary(root: root, constrained: { false })), client = try client()
        model.client = client; model.user = User(id: "u", username: "u", displayName: "u", role: "user")
        model.localLibrary.update(client: client, userID: "u", available: true)
        if waits { await wait(model.localLibrary) { model.localLibrary.phase == .ready } }
        return model
    }
    @Test func signingOutOfTheAppDeletesTheCopy() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let model = try await signedIn()
        await model.logout()
        #expect(model.client == nil && stored.isEmpty && ChangesProtocol.logouts == 1 && model.error == nil)
    }
    @Test func nothingIsFetchedWhileTheServerIsAskedToSignOut() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        ChangesProtocol.set { $0.delay = 0.1; $0.logoutDelay = 0.3 }
        let model = try await signedIn(waits: false)
        await wait(model.localLibrary) { ChangesProtocol.requests.count == 1 }
        let leaving = Task { await model.logout() }
        await wait(model.localLibrary) { ChangesProtocol.logouts == 1 }
        #expect(model.localLibrary.phase == .removing)
        // The app came back to the foreground meanwhile.
        model.applyServerHealth(ServerHealth(version: "1.15.0", features: ["library.changes"]))
        #expect(model.localLibrary.phase == .removing)
        await leaving.value
        #expect(model.client == nil && stored.isEmpty && ChangesProtocol.requests == [""])
    }
    @Test func anExpiredSessionWhileSigningOutStillDeletesTheCopy() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        ChangesProtocol.set { $0.logoutDelay = 0.3 }
        let model = try await signedIn()
        let leaving = Task { await model.logout() }
        await wait(model.localLibrary) { ChangesProtocol.logouts == 1 }
        model.report(PlayerError.server(status: 401, code: "UNAUTHORIZED", message: "Session expired"))
        // The page for signing in opens a connection by itself.
        model.client = try client()
        await leaving.value
        #expect(model.user == nil && stored.isEmpty)
    }
    @Test func theNextStartRemovesACopyWhoseSignOutWasCutShort() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let library = LocalLibrary(root: root, constrained: { false }), client = try client()
        library.update(client: client, userID: "u", available: true)
        await wait(library) { library.phase == .ready }
        library.signOut(server: client.server, userID: "u")
        #expect(stored.count == 1)
        let next = LocalLibrary(root: root, constrained: { false })
        await wait(next) { stored.isEmpty }
        // Somebody who signs in again keeps the copy at the next start.
        next.update(client: client, userID: "u", available: true)
        await wait(next) { next.phase == .ready }
        next.signOut(server: client.server, userID: "u")
        next.update(client: client, userID: "u", available: true)
        await wait(next) { next.phase == .ready }
        next.detach()
        let third = LocalLibrary(root: root, constrained: { false })
        try await Task.sleep(for: .milliseconds(100))
        #expect(stored.count == 1 && third.phase == .off)
        await next.remove(server: client.server, userID: "u")
        #expect(stored.isEmpty)
        // A removal that was itself cut short goes on.
        try FileManager.default.createDirectory(at: root.appendingPathComponent("signed-out-1"), withIntermediateDirectories: true)
        let fourth = LocalLibrary(root: root, constrained: { false })
        await wait(fourth) { stored.isEmpty }
        // Without a copy there is nothing to mark.
        next.signOut(server: client.server, userID: "u")
        #expect(stored.isEmpty)
    }
    @Test func signingOutWithoutTheServerDeletesTheCopyToo() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        ChangesProtocol.set { $0.logout = 503 }
        let model = try await signedIn()
        await model.logout()
        #expect(model.client == nil && stored.isEmpty && ChangesProtocol.logouts == 1 && model.error != nil)
    }
    @Test func leavingTheOfflineModeKeepsTheCopy() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let model = try await signedIn()
        model.localLibrary.detach()
        model.offlineMode = true
        await model.logout()
        #expect(model.client == nil && !model.offlineMode && stored.count == 1)
    }
}
