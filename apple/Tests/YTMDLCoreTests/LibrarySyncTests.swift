import Foundation
import Testing
@testable import YTMDLCore

/// The copy of the library against answers as docs/api.md describes them.
struct LibrarySyncTests {
    // MARK: Helpers

    private func directory() -> URL { FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Copy-" + UUID().uuidString) }
    private static func page(artists: [[String: Any]] = [], releases: [[String: Any]] = [], tracks: [[String: Any]] = [],
                             deleted: [String: [String]] = [:], cursor: String, more: Bool, full: Bool = true) -> LibraryChangesPage {
        let answer: [String: Any] = [
            "data": ["artists": artists, "releases": releases, "tracks": tracks,
                     "deleted": ["artists": deleted["artists"] ?? [], "releases": deleted["releases"] ?? [], "tracks": deleted["tracks"] ?? []]],
            "meta": ["cursor": cursor, "has_more": more, "full": full]]
        return try! JSONDecoder().decode(LibraryChangesPage.self, from: JSONSerialization.data(withJSONObject: answer))
    }
    private static func artist(_ id: String, _ key: String, genres: [String]? = nil) -> [String: Any] {
        var row: [String: Any] = ["id": id, "name": key.capitalized, "sort_key": key, "created_at": "2026-01-01T00:00:00Z"]
        if let genres { row["genres"] = genres }
        return row
    }
    private static func release(_ id: String, _ key: String, artist: String? = nil, year: Int? = nil, created: String = "2026-01-01T00:00:00Z") -> [String: Any] {
        var row: [String: Any] = ["id": id, "title": key.capitalized, "album_artist": "Alpha", "release_type": "album",
                                  "title_key": key, "artist_key": "alpha", "created_at": created]
        row["artist_id"] = artist; row["year"] = year
        return row
    }
    private static func track(_ id: String, _ key: String, _ more: [String: Any] = [:]) -> [String: Any] {
        ["id": id, "title": key.capitalized, "album": "Album", "album_artist": "Alpha", "duration_ms": 1000, "lyrics_state": "unknown",
         "title_key": key, "album_key": "album", "artist_key": "alpha", "created_at": "2026-01-01T00:00:00Z"].merging(more) { $1 }
    }
    /// Answers requests from a list and remembers their cursors.
    private actor Server {
        enum Answer { case page(LibraryChangesPage), failure(any Error) }
        private var answers: [Answer]
        private(set) var cursors: [String?] = []
        private(set) var limits: [Int] = []
        init(_ answers: [Answer]) { self.answers = answers }
        func answer(_ cursor: String?, _ limit: Int) throws -> LibraryChangesPage {
            cursors.append(cursor); limits.append(limit)
            guard !answers.isEmpty else { throw URLError(.notConnectedToInternet) }
            switch answers.removeFirst() { case .page(let page): return page; case .failure(let error): throw error }
        }
    }
    private func sync(_ writer: LibraryCopyWriter, _ server: Server) -> LibrarySync {
        LibrarySync(writer: writer) { try await server.answer($0, $1) }
    }
    private func titles(_ writer: LibraryCopyWriter, _ query: LibraryQuery = .init(.tracks, sort: .title)) async throws -> [String] {
        let reader = try LibraryReader(url: #require(await writer.completeFile))
        let listing = try reader.listing(query)
        let rows = try reader.tracks(listing.rows)
        return listing.rows.map { rows[$0]?.title ?? "?" }
    }

    // MARK: Sync

    @Test func copiesThenFetchesOnlyChanges() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        let first = Server([
            .page(Self.page(artists: [Self.artist("a1", "alpha")], tracks: [Self.track("t1", "beta")], cursor: "1", more: true)),
            .page(Self.page(tracks: [Self.track("t2", "anton")], cursor: "2", more: true)),
            .page(Self.page(cursor: "3", more: false, full: false))])
        try await sync(writer, first).run()
        #expect(await first.cursors == [nil, "1", "2"])
        #expect(try await titles(writer) == ["Anton", "Beta"])
        #expect(try await !LibrarySync.needsFullCopy(writer))

        // A row replaces the one with its id, an unknown id to delete is no error.
        let second = Server([.page(Self.page(tracks: [Self.track("t1", "gamma"), Self.track("t3", "delta")],
                                             deleted: ["tracks": ["t2", "never-seen"]], cursor: "4", more: false, full: false))])
        try await sync(writer, second).run()
        #expect(await second.cursors == ["3"])
        #expect(try await titles(writer) == ["Delta", "Gamma"])
        let info = try await writer.info()
        #expect(info.tracks == 2 && info.artists == 1 && info.checked != nil && info.bytes > 0)
    }

    @Test func anInterruptedCopyGoesOnBehindTheLastPage() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let first = Server([.page(Self.page(tracks: [Self.track("t1", "beta")], cursor: "1", more: true)), .failure(URLError(.networkConnectionLost))])
        await #expect(throws: URLError.self) { try await sync(LibraryCopyWriter(directory: directory), first).run() }
        // The app was started again: nothing is usable yet, but nothing is fetched twice.
        let writer = LibraryCopyWriter(directory: directory)
        #expect(try await LibrarySync.needsFullCopy(writer))
        #expect(await writer.completeFile == nil)
        let second = Server([.page(Self.page(tracks: [Self.track("t2", "anton")], cursor: "2", more: false, full: false))])
        try await sync(writer, second).run()
        #expect(await second.cursors == ["1"])
        #expect(try await titles(writer) == ["Anton", "Beta"])
    }

    @Test(arguments: [(410, "SYNC_CURSOR_EXPIRED"), (400, "INVALID_REQUEST")])
    func aRefusedCursorStartsOverAndKeepsTheOldCopyUntilTheEnd(status: Int, code: String) async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        try await sync(writer, Server([.page(Self.page(tracks: [Self.track("t1", "old")], cursor: "1", more: false))])).run()
        let old = try #require(await writer.completeFile)
        let reader = try LibraryReader(url: old)

        let refusal = PlayerError.server(status: status, code: code, message: "")
        let interrupted = Server([.failure(refusal), .page(Self.page(tracks: [Self.track("t2", "new")], cursor: "a", more: true)),
                                  .failure(URLError(.networkConnectionLost))])
        await #expect(throws: URLError.self) { try await sync(writer, interrupted).run() }
        #expect(await interrupted.cursors == ["1", nil, "a"])
        // The old copy is still the one that is read, also after a new start of the app.
        #expect(await writer.completeFile == old)
        #expect(try await titles(writer) == ["Old"])
        let restarted = LibraryCopyWriter(directory: directory)
        #expect(try await LibrarySync.needsFullCopy(restarted))
        #expect(await restarted.completeFile?.lastPathComponent == old.lastPathComponent)

        try await sync(restarted, Server([.page(Self.page(cursor: "b", more: false, full: false))])).run()
        #expect(await restarted.completeFile?.lastPathComponent != old.lastPathComponent)
        #expect(try await titles(restarted) == ["New"])
        // Whoever still reads the old copy may finish; the following sync removes it.
        #expect(try reader.listing(.init(.tracks, sort: .title)).rows.count == 1)
        try await sync(restarted, Server([.page(Self.page(cursor: "c", more: false, full: false))])).run()
        #expect(!FileManager.default.fileExists(atPath: old.path))
    }

    @Test func aFailureAfterAPageStillTellsOfTheChange() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        try await sync(writer, Server([.page(Self.page(tracks: [Self.track("t1", "old")], cursor: "1", more: false))])).run()
        #expect(await writer.changes == 0)
        let interrupted = Server([.page(Self.page(tracks: [Self.track("t1", "new")], cursor: "2", more: true, full: false)), .failure(URLError(.networkConnectionLost))])
        await #expect(throws: URLError.self) { try await sync(writer, interrupted).run() }
        #expect(await writer.changes == 1)
        try await sync(writer, Server([.page(Self.page(cursor: "3", more: false, full: false))])).run()
        #expect(await writer.changes == 1)
    }
    @Test func anExpiredSessionKeepsTheCursor() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        try await sync(writer, Server([.page(Self.page(tracks: [Self.track("t1", "one")], cursor: "1", more: false))])).run()
        let refusal = PlayerError.server(status: 401, code: "UNAUTHORIZED", message: "")
        await #expect(throws: refusal) { try await sync(writer, Server([.failure(refusal)])).run() }
        #expect(try await writer.cursor == "1")
        #expect(try await titles(writer) == ["One"])
        #expect(try await !LibrarySync.needsFullCopy(writer))
    }

    @Test func answersThatLeadNowhereEnd() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        let same = Server([.page(Self.page(cursor: "1", more: true)), .page(Self.page(cursor: "1", more: true))])
        await #expect(throws: LibrarySync.Failure.unusableAnswer) { try await sync(writer, same).run() }
        // A server that refuses every cursor must not send the library for ever.
        let refusal = PlayerError.server(status: 400, code: "INVALID_REQUEST", message: "")
        let refusing = Server([.failure(refusal), .page(Self.page(cursor: "x", more: true)), .failure(refusal), .page(Self.page(cursor: "y", more: true))])
        await #expect(throws: LibrarySync.Failure.unusableAnswer) { try await sync(writer, refusing).run() }
        #expect(await refusing.cursors == ["1", nil, "x"])
    }

    @Test func aFullCopyWaitsForPermissionButChangesDoNot() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        let server = Server([])
        await #expect(throws: LibrarySync.Failure.fullCopyNeeded) { try await sync(writer, server).run(allowsFullCopy: { false }) }
        #expect(await server.cursors.isEmpty)
        try await sync(writer, Server([.page(Self.page(cursor: "1", more: false))])).run()
        try await sync(writer, Server([.page(Self.page(cursor: "2", more: false, full: false))])).run(allowsFullCopy: { false })
        #expect(try await writer.cursor == "2")
    }

    @Test func aSlowConnectionGetsSmallerPages() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let server = Server([.failure(URLError(.timedOut)), .page(Self.page(cursor: "1", more: false))])
        try await sync(LibraryCopyWriter(directory: directory), server).run()
        #expect(await server.limits == [LibrarySync.pageSize, LibrarySync.smallPageSize])
    }

    @Test func damagedFilesAndOtherVersionsAreFetchedAnew() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        try await sync(writer, Server([.page(Self.page(cursor: "1", more: false))])).run()
        let file = try #require(await writer.completeFile)
        for suffix in ["-wal", "-shm"] { try? FileManager.default.removeItem(atPath: file.path + suffix) }
        try Data("no database".utf8).write(to: file)
        let again = LibraryCopyWriter(directory: directory)
        #expect(try await LibrarySync.needsFullCopy(again))
        #expect(!FileManager.default.fileExists(atPath: file.path))
        await again.removeAll()
        #expect(!FileManager.default.fileExists(atPath: directory.path))
    }

    @Test func aFileThatCannotBeOpenedNowIsNoDamagedFile() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        do {
            let writer = LibraryCopyWriter(directory: directory)
            try await sync(writer, Server([.page(Self.page(cursor: "1", more: false))])).run()
        }
        let file = directory.appendingPathComponent("copy-1.sqlite")
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: file.path)
        let again = LibraryCopyWriter(directory: directory)
        await #expect(throws: SQLiteError.self) { try await again.open() }
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        try await again.open()
        #expect(try await again.cursor == "1")
    }
    @Test func replacedCopiesAllGo() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        // Two new copies in a row, without a sync in between that tidies up.
        for cursor in ["1", "2", "3"] {
            try await writer.open(); try await writer.startOver()
            try await writer.store(Self.page(cursor: cursor, more: false)); try await writer.finish()
        }
        try await writer.finish()
        let files = try FileManager.default.contentsOfDirectory(atPath: directory.path).filter { $0.hasSuffix(".sqlite") }
        #expect(files == ["copy-3.sqlite"])
    }

    // MARK: Order and filters

    @Test func ordersLikeTheServer() async throws {
        let directory = directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        // Bytes decide, not a language: " " before digits before letters before
        // other scripts, and "z" before "ä" if the server ever sent one.
        let low = String(repeating: "0", count: 31) + "1", high = String(repeating: "f", count: 32)
        try await sync(writer, Server([.page(Self.page(
            artists: [Self.artist("a1", "alpha", genres: ["Hip-Hop", "Ärzte-Rock"]), Self.artist("a2", "beta"), Self.artist("a3", "0000000002 unlimited"),
                      Self.artist("a4", "я"), Self.artist("a5", " !!!")],
            releases: [Self.release("r1", "one", artist: "a1", year: 1999, created: "2026-01-01T00:00:00.1Z"),
                       Self.release("r2", "two", artist: "a2", created: "2026-01-01T00:00:00.12Z"),
                       Self.release("r3", "two", artist: "a1", year: 2020, created: "2026-01-01T00:00:00Z")],
            tracks: [Self.track(high, "same", ["artist_id": "a1", "release_id": "r1", "disc_number": 2, "track_number": 1]),
                     Self.track(low, "same", ["artist_id": "a2", "release_id": "r1", "disc_number": 1, "track_number": 10]),
                     Self.track("t3", "zz", ["release_id": "r1", "disc_number": 1, "track_number": 9, "artists": ["One", "Two"]]),
                     Self.track("t4", "ä", ["artists": [String]()])],
            cursor: "1", more: false))])).run()
        let reader = try LibraryReader(url: #require(await writer.completeFile))
        func artists(_ query: LibraryQuery) throws -> [String] {
            let rows = try reader.listing(query).rows, found = try reader.artists(rows)
            return rows.map { found[$0]!.id }
        }
        func releases(_ query: LibraryQuery) throws -> [String] {
            let rows = try reader.listing(query).rows, found = try reader.releases(rows)
            return rows.map { found[$0]!.id }
        }
        func tracks(_ query: LibraryQuery) throws -> [String] {
            let rows = try reader.listing(query).rows, found = try reader.tracks(rows)
            return rows.map { found[$0]!.id }
        }
        #expect(try artists(.init(.artists, sort: .name)) == ["a5", "a3", "a1", "a2", "a4"])
        #expect(try artists(.init(.artists, sort: .name, descending: true)) == ["a4", "a2", "a1", "a3", "a5"])
        #expect(try artists(.init(.artists, sort: .releaseCount)) == ["a1", "a2", "a4", "a3", "a5"])
        #expect(try reader.listing(.init(.artists, sort: .name)).letters == [
            .init(letter: "#", start: 0, count: 2), .init(letter: "A", start: 2, count: 1), .init(letter: "B", start: 3, count: 1), .init(letter: "…", start: 4, count: 1)])
        // Fractions of a second have different lengths; equal keys go by id.
        #expect(try releases(.init(.releases, sort: .recent)) == ["r2", "r1", "r3"])
        #expect(try releases(.init(.releases, sort: .title)) == ["r1", "r2", "r3"])
        #expect(try releases(.init(.releases, sort: .year)) == ["r3", "r1", "r2"])
        #expect(try reader.listing(.init(.releases, sort: .year)).letters.isEmpty)
        #expect(try tracks(.init(.tracks, sort: .title)) == [low, high, "t3", "t4"])
        // Without a release first, then disc and track number by value.
        #expect(try tracks(.init(.tracks, sort: .album)) == ["t4", "t3", low, high])

        #expect(try releases(.init(.releases, sort: .title, genre: .named("HIP-HOP"))) == ["r1", "r3"])
        #expect(try artists(.init(.artists, sort: .name, genre: .named("ärzte-rock"))) == ["a1"])
        #expect(try artists(.init(.artists, sort: .name, genre: .missing)) == ["a5", "a3", "a2", "a4"])
        #expect(try tracks(.init(.tracks, sort: .title, genre: .missing)) == [low, "t3", "t4"])
        var withTracks = LibraryQuery(.releases, sort: .title); withTracks.inLibrary = true
        #expect(try releases(withTracks) == ["r1"])
        #expect(throws: LibraryQueryError.self) { try reader.listing(.init(.artists, sort: .duration)) }

        let all = try reader.tracks(reader.listing(.init(.tracks, sort: .title)).rows).values
        let artistsOf = Dictionary(uniqueKeysWithValues: all.map { ($0.id, $0.artists) })
        #expect(artistsOf == [low: ["Alpha"], high: ["Alpha"], "t3": ["One", "Two"], "t4": []])
        let counted = try #require(reader.releases(reader.listing(withTracks).rows).values.first)
        #expect(counted.trackCountInLibrary == 3 && counted.albumArtist == "Alpha" && counted.year == 1999)
        // A row that is gone is missing, not an error.
        #expect(try reader.tracks([9_999]).isEmpty)
    }

    @Test func positionsOfRows() throws {
        let index = LibraryListIndex(total: 2_345, step: 1_000, positions: ["a", "b"], letters: [])
        func place(_ row: Int) -> [String?] { index.place(of: row).map(\.value) }
        #expect(place(0) == ["", "0"] && place(999) == ["", "999"])
        #expect(place(1_000) == ["a", "0"] && place(1_999) == ["a", "999"] && place(2_300) == ["b", "300"])
        #expect(LibraryListIndex(total: 3, step: 0, positions: [], letters: []).place(of: 2).map(\.value) == ["", "2"])
        func items(_ query: LibraryQuery) -> [String] { query.queryItems.map { $0.name + "=" + ($0.value ?? "") } }
        #expect(items(.albums(sort: .artist, genre: "")) == ["sort=artist", "order=asc"])
        #expect(items(.albums(sort: .year, genre: "__none__")) == ["sort=year", "order=desc", "genre_missing=true"])
        #expect(items(.albums(sort: .recent, genre: "Hip-Hop & Rap")) == ["sort=recent", "order=desc", "genre=Hip-Hop & Rap"])
        #expect(LibraryQuery(.tracks, sort: .title).indexPath == "/library/index/tracks")
        #expect(CollectionSummary.tracks(250_000) == "250.000 Titel" && CollectionSummary.tracks(6) == "6 Titel")
    }
    @Test func timesKeepMicroseconds() {
        #expect(LibraryTime.microseconds("1970-01-01T00:00:00Z") == 0)
        #expect(LibraryTime.microseconds("2024-02-29T12:34:56.123456Z") == 1_709_210_096_123_456)
        #expect(LibraryTime.microseconds("2026-12-16T21:00:34.1Z") == 1_797_454_834_100_000)
        for text in [nil, "", "gestern", "2026-13-01T00:00:00Z"] { #expect(LibraryTime.microseconds(text) == 0) }
    }
    @Test func idsKeepTheirTextAndOrder() throws {
        guard case .blob(let bytes) = LibraryID.value("00ff" + String(repeating: "a", count: 28)) else { Issue.record("not packed"); return }
        #expect(bytes.count == 16)
        #expect(LibraryID.value("A" + String(repeating: "a", count: 31)) == .text("A" + String(repeating: "a", count: 31)))
        #expect(LibraryID.value("") == .null && LibraryID.value(nil) == .null && LibraryID.value("r1") == .text("r1"))
    }
}
