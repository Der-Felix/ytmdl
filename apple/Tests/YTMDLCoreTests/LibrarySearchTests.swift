import Foundation
import Testing
@testable import YTMDLCore

/// Searching the copy against what the server's search promises.
struct LibrarySearchTests {
    private struct Case: Decodable { let name: String, fold: String, artistKey: String, titleKey: String }

    /// The Go tests check the same file against the functions of the database.
    @Test func foldsLikeTheServer() throws {
        let file = URL(filePath: #filePath).deletingLastPathComponent()
            .appending(path: "../../../backend/internal/database/repository/testdata/library_fold.json")
        let decoder = JSONDecoder(); decoder.keyDecodingStrategy = .convertFromSnakeCase
        let cases = try decoder.decode([Case].self, from: Data(contentsOf: file))
        #expect(cases.count >= 100)
        for one in cases {
            let folded = LibraryText.fold(one.name)
            // Scalars, because Swift calls texts equal that differ in their bytes.
            #expect(Array(folded.utf8) == Array(one.fold.utf8), "\(one.name.debugDescription)")
            #expect(Array(LibraryText.artistKey(one.fold).utf8) == Array(one.artistKey.utf8), "\(one.name.debugDescription)")
            #expect(Array(LibraryText.titleKey(one.fold).utf8) == Array(one.titleKey.utf8), "\(one.name.debugDescription)")
        }
    }

    // MARK: Hits

    private typealias Title = (id: String, title: String, artist: String, album: String, day: Int)
    private static func page(artists: [(String, String)] = [], releases: [Title] = [], tracks: [Title] = [], deleted: [String] = [], cursor: String = "1") throws -> LibraryChangesPage {
        func row(_ one: Title) -> [String: Any] {
            ["id": one.id, "title": one.title, "album": one.album, "album_artist": one.artist, "title_key": LibraryText.titleKey(LibraryText.fold(one.title)),
             "artist_key": LibraryText.artistKey(LibraryText.fold(one.artist)), "album_key": LibraryText.titleKey(LibraryText.fold(one.album)),
             "duration_ms": 1, "created_at": String(format: "2026-01-%02dT00:00:00Z", one.day)]
        }
        let answer: [String: Any] = [
            "data": ["artists": artists.map { ["id": $0.0, "name": $0.1, "sort_key": LibraryText.artistKey(LibraryText.fold($0.1)), "created_at": "2026-01-01T00:00:00Z"] },
                     "releases": releases.map(row), "tracks": tracks.map(row), "deleted": ["artists": [], "releases": [], "tracks": deleted]],
            "meta": ["cursor": cursor, "has_more": false, "full": true]]
        return try JSONDecoder().decode(LibraryChangesPage.self, from: JSONSerialization.data(withJSONObject: answer))
    }
    private func copy(_ page: LibraryChangesPage, then more: LibraryChangesPage? = nil, _ body: (LibraryReader) throws -> Void) async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Search-" + UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        try await writer.open(); try await writer.startOver(); try await writer.store(page); try await writer.finish()
        if let more { try await writer.store(more) }
        try body(LibraryReader(url: #require(await writer.completeFile), cache: 500))
    }
    private static let titles: [Title] = [
        ("rest", "Das große Echo", "X", "Y", 9), ("album2", "a", "X", "Echoes", 9), ("album1", "b", "X", "Echo", 1),
        ("artist2", "c", "Echo & Co", "Y", 9), ("artist1", "d", "ECHO", "Y", 1), ("title2", "Échoes", "X", "Y", 9),
        ("title1", "Écho", "X", "Y", 1), ("title1b", "Echo", "X", "Y", 2), ("none", "Nichts", "X", "Y", 9)]

    @Test func ranksNamesBeforeArtistsBeforeAlbums() async throws {
        try await copy(Self.page(releases: Self.titles, tracks: Self.titles)) { reader in
            let found = try reader.search(" ECHO ", limit: 25)
            #expect(found.tracks.map(\.id) == ["title1b", "title1", "title2", "artist1", "artist2", "album1", "album2", "rest"])
            // An album has no other album in its names.
            #expect(found.releases.map(\.id) == ["title1b", "title1", "title2", "artist1", "artist2", "rest"])
            #expect(found.hasMore == .init(artists: false, releases: false, tracks: false))
            let few = try reader.search("echo", limit: 3)
            #expect(few.tracks.map(\.id) == ["title1b", "title1", "title2"] && few.hasMore == .init(artists: false, releases: true, tracks: true))
            do { let found = try reader.search("e_h", limit: 5).namesNothing; #expect(found) }
            do { let found = try reader.search("%", limit: 5).namesNothing; #expect(found) }
            do { let found = try reader.search("", limit: 5).namesNothing; #expect(found) }
            do { let found = try reader.search(" \u{301} ", limit: 5).namesNothing; #expect(found) }
        }
    }
    @Test func equalDatesFollowTheIdDownwards() async throws {
        let ids = ["00", "0f", "a0", "ff"].map { $0 + String(repeating: "0", count: 30) } + ["t1", "zz"]
        try await copy(Self.page(tracks: ids.map { ($0, "Echo", "X", "Y", 1) })) { reader in
            // The same order as in a list by date.
            let listing = try reader.listing(.init(.tracks, sort: .recent)).rows
            let rows = try reader.tracks(listing)
            do { let found = try reader.search("echo", limit: 25).tracks.map(\.id); #expect(found == listing.compactMap { rows[$0]?.id }) }
            do { let found = try reader.search("echo", limit: 2).tracks.map(\.id); #expect(found == listing.prefix(2).compactMap { rows[$0]?.id }) }
        }
    }
    @Test func artistsFollowTheirNames() async throws {
        try await copy(Self.page(artists: [("1", "Zed Alpha"), ("2", "Alpha Zwei"), ("3", "The Alpha"), ("4", "Alpha"), ("5", "Alpha Eins")])) { reader in
            do { let found = try reader.search("alpha", limit: 25).artists.map(\.id); #expect(found == ["4", "5", "2", "3", "1"]) }
        }
    }
    @Test func oneOrTwoLettersBeginAName() async throws {
        try await copy(Self.page(artists: [("1", "Die Ärzte"), ("2", "Bär"), ("3", "Arcade"), ("4", "U2"), ("5", "10cc")],
                                 tracks: [("a", "The Arrow", "Ar", "Ar", 1), ("b", "Star", "Ar", "Ar", 2), ("c", "År", "Ar", "Ar", 3)])) { reader in
            let found = try reader.search("ar", limit: 25)
            #expect(found.artists.map(\.name) == ["Arcade", "Die Ärzte"])
            #expect(found.tracks.map(\.title) == ["År", "The Arrow"])
            do { let found = try reader.search("u2", limit: 5).artists.map(\.name); #expect(found == ["U2"]) }
            do { let found = try reader.search("10", limit: 5).artists.map(\.name); #expect(found == ["10cc"]) }
            // Digits are padded in the sort key, so they are looked for everywhere.
            do { let found = try reader.search("0c", limit: 5).artists.map(\.name); #expect(found == ["10cc"]) }
            do { let found = try reader.search("1", limit: 5).artists.map(\.name); #expect(found == ["10cc"]) }
            #expect(LibraryReader.isShort("Ä") && LibraryReader.isShort(" ab ") && !LibraryReader.isShort("U2") && !LibraryReader.isShort("坂本") && !LibraryReader.isShort("abc"))
            let first = try reader.search("a", limit: 1)
            #expect(first.artists.map(\.name) == ["Arcade"] && first.hasMore == .init(artists: true, releases: false, tracks: true))
        }
    }
    @Test func changesReachTheSearch() async throws {
        let first = try Self.page(tracks: [("a", "Alter Name", "X", "Y", 1), ("b", "Alter Hut", "X", "Y", 1)])
        try await copy(first, then: Self.page(tracks: [("a", "Neuer Name", "X", "Y", 1)], deleted: ["b"], cursor: "2")) { reader in
            do { let found = try reader.search("alter", limit: 5).namesNothing; #expect(found) }
            do { let found = try reader.search("neuer", limit: 5).tracks.map(\.id); #expect(found == ["a"]) }
        }
    }
    @Test func aFilterKeepsTheOrderOfItsList() async throws {
        try await copy(Self.page(artists: [("1", "Zed Alpha"), ("2", "Alpha")], releases: Self.titles)) { reader in
            func albums(_ text: String, _ sort: LibrarySort) throws -> [String] {
                var query = LibraryQuery(.releases, sort: sort); query.text = text
                let listing = try reader.listing(query), rows = try reader.releases(listing.rows)
                #expect(listing.letters.reduce(0) { $0 + $1.count } == (sort == .recent ? 0 : listing.rows.count))
                return listing.rows.compactMap { rows[$0]?.id }
            }
            do { let found = try albums("echo", .title); #expect(found == ["artist2", "artist1", "rest", "title1", "title1b", "title2"]) }
            // One letter too is anywhere in the name, as on the server.
            do { let found = try Set(albums("g", .recent)); #expect(found == ["rest"]) }
            do { let found = try albums("\u{301}", .title).isEmpty; #expect(found) }
            do { let found = try reader.listing(.artists(text: "ALPHA")).rows.count; #expect(found == 2) }
        }
        #expect(LibraryQuery.artists(text: "ä").queryItems.contains(.init(name: "q", value: "ä")))
        #expect(!LibraryQuery.artists().queryItems.contains { $0.name == "q" })
    }
    @Test func aCancelledSearchStops() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Search-" + UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        try await writer.open(); try await writer.startOver()
        try await writer.store(Self.page(tracks: (0..<5_000).map { ("t\($0)", "Echo \($0)", "X", "Y", 1) })); try await writer.finish()
        let reader = try LibraryReader(url: #require(await writer.completeFile))
        let search = Task { while !Task.isCancelled { await Task.yield() }; return try reader.search("echo", limit: 5) }
        search.cancel()
        await #expect(throws: CancellationError.self) { try await search.value }
        // The reader goes on.
        do { let found = try reader.search("echo 77", limit: 1).tracks.map(\.title); #expect(found == ["Echo 77"]) }
    }

    // MARK: What the server adds

    @Test func theServerCompletesTheCopy() throws {
        func track(_ id: String) -> Track { Track(id: id, title: id, artists: [], album: "", durationMs: 1) }
        let lyrics = LyricsHit(track: track("l"), snippet: "Über sieben Brücken", match: "sieben")
        let server = SearchResults(artists: [], releases: [], tracks: [track("s")], lyrics: [lyrics], hasMore: .init(artists: false, releases: false, tracks: true))
        let local = SearchResults(artists: [], releases: [], tracks: [track("c")], hasMore: .init(artists: false, releases: false, tracks: false))
        let both = local.completed(by: server)
        #expect(both.tracks.map(\.id) == ["c"] && both.lyrics.count == 1 && both.hasMore?.tracks == false)
        // A track found by its ISRC is in no name.
        let none = SearchResults(artists: [], releases: [], tracks: []).completed(by: server)
        #expect(none.tracks.map(\.id) == ["s"] && none.hasMore?.tracks == true)
        #expect(local.keeping([lyrics], for: "uber sieb").lyrics.count == 1 && local.keeping([lyrics], for: "uber acht").lyrics.isEmpty)
        let decoder = JSONDecoder(); decoder.keyDecodingStrategy = .convertFromSnakeCase
        let new = try decoder.decode(SearchResults.self, from: Data(#"{"artists":null,"releases":[],"tracks":[],"has_more":{"artists":true,"releases":false,"tracks":false}}"#.utf8))
        #expect(new.hasMore?.artists == true)
        do { let found = try decoder.decode(SearchResults.self, from: Data(#"{"artists":[]}"#.utf8)).hasMore; #expect(found == nil) }
    }
    @Test func timesAreSummedUp() {
        var times = SearchTimes()
        #expect(times.median == nil && times.longest == nil)
        for time in [20.2, 90, 30] { times.add(.milliseconds(time)) }
        #expect(times.median == 30 && times.longest == 90)
        times.add(.milliseconds(10), complete: false)
        #expect(times.median == 30)
        times.add(.milliseconds(40), complete: false)
        #expect(times.median == 40)
        for _ in 0..<50 { times.add(.milliseconds(5)) }
        #expect(times.longest == 5)
    }
}
