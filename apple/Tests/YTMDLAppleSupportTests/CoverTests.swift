import CoreGraphics
import Foundation
import ImageIO
import Testing
@testable import YTMDLAppleSupport
@testable import YTMDLCore

/// Answers covers and notes the addresses it was asked for.
private final class CoverProtocol: URLProtocol, @unchecked Sendable {
    struct Script: Sendable { var immutable = true; var status = 200; var body = CoverProtocol.picture; var requests: [String] = [] }
    // Tests of this suite run one after the other.
    nonisolated(unsafe) private static var script = Script()
    private static let lock = NSLock()
    static func set(_ change: (inout Script) -> Void) { lock.withLock { change(&script) } }
    static var requests: [String] { lock.withLock { script.requests } }
    static let picture: Data = {
        let context = CGContext(data: nil, width: 8, height: 8, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        let data = NSMutableData(), target = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)!
        CGImageDestinationAddImage(target, context.makeImage()!, nil); CGImageDestinationFinalize(target)
        return data as Data
    }()
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let url = request.url!
        let script = Self.lock.withLock {
            Self.script.requests.append(url.path.replacing("/api/v1/library/", with: "") + (url.query().map { "?" + $0 } ?? ""))
            return Self.script
        }
        let cache = script.immutable && url.query() != nil ? "private, max-age=31536000, immutable" : "private, no-cache"
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: url, statusCode: script.status, httpVersion: nil, headerFields: ["Content-Type": "image/png", "Cache-Control": cache])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: script.body); client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@Suite(.serialized) @MainActor struct CoverTests {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Cover-" + UUID().uuidString)
    private let client: APIClient
    private let hash = String(repeating: "a", count: 32)
    init() throws {
        CoverProtocol.set { $0 = .init() }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [CoverProtocol.self]
        client = try APIClient(server: ServerAddress("https://fixture.example"), persist: false, configuration: configuration)
    }

    @Test func anOlderServerIsAskedForOriginals() async {
        defer { try? FileManager.default.removeItem(at: root) }
        let cache = ArtworkImageCache(root: root); cache.open("one")
        #expect(ArtworkImageCache.bucket(forPixels: 168, small: false) == 400 && ArtworkImageCache.bucket(forPixels: 168, small: true) == 128)
        #expect(await cache.image(Cover(kind: "tracks", id: "t", release: "r", hash: hash), size: 800, small: false, client: client) != nil)
        #expect(await cache.image(Cover(kind: "releases", id: "r"), size: 400, small: false, client: client) != nil)
        #expect(CoverProtocol.requests == ["tracks/t/artwork", "releases/r/artwork"])
    }
    @Test func titlesOfAnAlbumShareItsCoverAlsoAfterARestart() async {
        defer { try? FileManager.default.removeItem(at: root) }
        let cache = ArtworkImageCache(root: root); cache.open("one")
        for id in ["t1", "t2"] { #expect(await cache.image(Cover(kind: "tracks", id: id, release: "r", hash: hash), size: 128, small: true, client: client) != nil) }
        #expect(CoverProtocol.requests == ["releases/r/cover/128?v=" + hash])
        // A new start reads the file. Nothing is asked.
        let next = ArtworkImageCache(root: root); next.open("one")
        #expect(await next.image(Cover(kind: "releases", id: "r", hash: hash), size: 128, small: true, client: client) != nil)
        #expect(CoverProtocol.requests.count == 1)
        // A file that is no picture is fetched again.
        let file = root.appendingPathComponent("one/" + hash + "-128")
        try? Data("no".utf8).write(to: file)
        let third = ArtworkImageCache(root: root); third.open("one")
        #expect(await third.image(Cover(kind: "releases", id: "r", hash: hash), size: 128, small: true, client: client) != nil)
        #expect(CoverProtocol.requests.count == 2 && (try? Data(contentsOf: file)) == CoverProtocol.picture)
        // Signed out: the files are gone, and the next account asks the server.
        third.removeFiles(); third.reset()
        #expect(!FileManager.default.fileExists(atPath: file.path))
        third.open("two")
        #expect(await third.image(Cover(kind: "releases", id: "r", hash: hash), size: 128, small: true, client: client) != nil)
        #expect(CoverProtocol.requests.count == 3)
    }
    @Test func onlyImmutableAnswersAreKept() async {
        defer { try? FileManager.default.removeItem(at: root) }
        let cache = ArtworkImageCache(root: root); cache.open("one")
        // The hash is outdated: the picture belongs under another one.
        CoverProtocol.set { $0.immutable = false }
        #expect(await cache.image(Cover(kind: "releases", id: "r", hash: hash), size: 384, small: true, client: client) != nil)
        // Not known yet, and a text that is none.
        #expect(await cache.image(Cover(kind: "artists", id: "a"), size: 384, small: true, client: client) != nil)
        #expect(await cache.image(Cover(kind: "artists", id: "b", hash: "x/../y"), size: 384, small: true, client: client) != nil)
        #expect(CoverProtocol.requests == ["releases/r/cover/384?v=" + hash, "artists/a/cover/384", "artists/b/cover/384"])
        #expect(!FileManager.default.fileExists(atPath: root.appendingPathComponent("one").path))
        // A title without an album, and a view larger than the largest size, take the original.
        #expect(await cache.image(Cover(kind: "tracks", id: "t"), size: 128, small: true, client: client) != nil)
        #expect(await cache.image(Cover(kind: "releases", id: "r", hash: hash), size: 1_400, small: true, client: client) != nil)
        #expect(CoverProtocol.requests.suffix(2) == ["tracks/t/artwork", "releases/r/artwork"])
        CoverProtocol.set { $0.status = 404 }
        let none = Cover(kind: "releases", id: "none")
        #expect(await cache.image(none, size: 128, small: true, client: client) == nil)
        guard case .some(.none) = cache.cached(none, size: 128, small: true) else { Issue.record("asked again"); return }
    }
    @Test func theCopyKnowsWhatAViewDoesNot() async throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let writer = LibraryCopyWriter(directory: root.appendingPathComponent("copy"))
        try await writer.open(); try await writer.startOver()
        let page = #"{"data":{"artists":[{"id":"a","name":"A","sort_key":"a","created_at":""}],"releases":[{"id":"r","title":"R","title_key":"r","artist_key":"a","cover_hash":"\#(hash)","created_at":""}],"tracks":[{"id":"t","release_id":"r","title":"T","duration_ms":1,"title_key":"t","created_at":""}],"deleted":{}},"meta":{"cursor":"c","has_more":false,"full":true}}"#
        try await writer.store(JSONDecoder().decode(LibraryChangesPage.self, from: Data(page.utf8))); try await writer.finish()
        let reader = try LibraryReader(url: #require(await writer.completeFile))
        #expect(try reader.tracks(reader.listing(.init(.tracks, sort: .title)).rows).values.first?.coverHash == hash)
        #expect(try reader.releases(reader.listing(.init(.releases, sort: .title)).rows).values.first?.coverHash == hash)
        #expect(try reader.cover("artists", "a")?.hash == nil && reader.cover("tracks", "missing") == nil)
        let cache = ArtworkImageCache(root: root.appendingPathComponent("covers")); cache.open("one")
        cache.lookUp = { (try? reader.cover($0, $1)) ?? nil }
        #expect(await cache.image(Cover(kind: "tracks", id: "t"), size: 128, small: true, client: client) != nil)
        #expect(CoverProtocol.requests == ["releases/r/cover/128?v=" + hash])
    }
    @Test func savedQueuesForgetTheHashAndOldOnesStillOpen() throws {
        let track = Track(id: "t", title: "T", artists: [], album: "", durationMs: 1, releaseId: "r", coverHash: hash)
        #expect(try JSONDecoder().decode(Track.self, from: JSONEncoder().encode(track)) == Track(id: "t", title: "T", artists: [], album: "", durationMs: 1, releaseId: "r"))
        let whole = Track(id: "t", title: "T", artists: ["A"], album: "B", durationMs: 1, codec: "c", albumArtist: "D", trackNumber: 2, discNumber: 3, artistId: "e", releaseId: "r")
        #expect(try JSONDecoder().decode(Track.self, from: JSONEncoder().encode(whole)) == whole)
        #expect(try JSONDecoder().decode(Track.self, from: Data(#"{"id":"t","title":"T","durationMs":1}"#.utf8)).coverHash == nil)
        let decoder = JSONDecoder(); decoder.keyDecodingStrategy = .convertFromSnakeCase
        let mix = try decoder.decode(PersonalMix.self, from: Data(#"{"id":"m","title":"M","cover_track_ids":["t"],"cover_release_ids":["r"],"cover_hashes":[""]}"#.utf8))
        #expect(mix.coverHashes == [""])
    }
}
