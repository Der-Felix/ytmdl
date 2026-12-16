import Foundation
import Testing
@testable import YTMDLAppleSupport
@testable import YTMDLCore

/// The copy against the real server with the large library
/// (`Scripts/library-server.py`): every order, the letters and the filters of the
/// lists, by the 100 rows behind every 1,000th position. Runs only when asked for, because CI has no such server:
///
///     YTMDL_LIBRARY_SERVER=http://127.0.0.1:59590 swift test --filter LibraryServerTests
@MainActor struct LibraryServerTests {
    nonisolated private static let server: URL? = ProcessInfo.processInfo.environment["YTMDL_LIBRARY_SERVER"].flatMap(URL.init(string:))
        .flatMap { ["127.0.0.1", "localhost"].contains($0.host ?? "") ? $0 : nil }
    private struct Row: Decodable, Sendable { let id: String }
    private struct Index: Decodable, Sendable {
        struct Letter: Decodable, Sendable { let letter: String, start: Int, count: Int }
        let total: Int, step: Int, positions: [String], letters: [Letter]
    }

    private static func directory() -> URL { FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Copy-" + UUID().uuidString) }

    @Test(.enabled(if: server != nil)) func matchesTheServerInEveryOrder() async throws {
        let client = try APIClient(server: ServerAddress(#require(Self.server).absoluteString, allowLocalHTTP: true), persist: false)
        // The account of library-server.py, which exists in its database only.
        _ = try await client.login(username: "fixture", password: "fixture-library-only")
        let directory = Self.directory(); defer { try? FileManager.default.removeItem(at: directory) }
        let writer = LibraryCopyWriter(directory: directory)
        let sync = LibrarySync(writer: writer) { try await client.libraryChanges(cursor: $0, limit: $1) }
        var started = ContinuousClock.now
        try await sync.run()
        let info = try await writer.info()
        print("copied \(info.tracks) tracks, \(info.releases) releases, \(info.artists) artists in \(ContinuousClock.now - started), "
            + "\(info.bytes / 1_000_000) MB on disk")
        started = .now
        try await sync.run()
        print("nothing new: \(ContinuousClock.now - started)")

        let reader = try LibraryReader(url: #require(await writer.completeFile))
        var queries: [LibraryQuery] = []
        for descending in [false, true] {
            queries += [LibrarySort.name, .recent, .releaseCount].map { .init(.artists, sort: $0, descending: descending) }
            queries += [LibrarySort.title, .artist, .year, .recent].map { .init(.releases, sort: $0, descending: descending) }
            queries += [LibrarySort.title, .artist, .album, .year, .recent, .duration, .trackNumber].map { .init(.tracks, sort: $0, descending: descending) }
        }
        let genres: [String] = try await client.get("/library/genres")
        for genre in genres.filter({ $0 != "__none__" }).prefix(2).map(LibraryQuery.Genre.named) + [.missing] {
            queries += [.init(.artists, sort: .name, genre: genre), .init(.releases, sort: .recent, genre: genre), .init(.tracks, sort: .title, genre: genre)]
        }
        var other = LibraryQuery(.releases, sort: .title); other.inLibrary = true; other.releaseType = "album"; queries.append(other)
        other = LibraryQuery(.tracks, sort: .album); other.year = 1999; queries.append(other)
        let artists = try reader.listing(.init(.artists, sort: .releaseCount)).rows
        let busiest = try #require(reader.artists(artists.prefix(1)).values.first)
        other = LibraryQuery(.tracks, sort: .title); other.artistID = busiest.id; queries.append(other)

        for query in queries {
            started = .now
            let listing = try reader.listing(query)
            let took = ContinuousClock.now - started
            let items = Self.items(query)
            let index: Index = try await client.get("/library/index/" + query.list.rawValue, query: items)
            #expect(listing.rows.count == index.total, "\(query)")
            #expect(listing.letters == index.letters.map { LibraryLetter(letter: $0.letter, start: $0.start, count: $0.count) }, "\(query)")
            var compared = 0
            for (number, position) in ([""] + index.positions).enumerated() {
                let start = number * index.step
                let page: [Row] = try await client.get("/library/" + query.list.rawValue, query: items + [.init(name: "limit", value: "100"), .init(name: "after", value: position)])
                let rows = listing.rows.dropFirst(start).prefix(page.count)
                let ids = try Self.ids(reader, query.list, Array(rows))
                #expect(ids == page.map(\.id), "\(query) from row \(start)")
                guard ids == page.map(\.id) else { break }
                compared += page.count
            }
            print("\(query.list) \(query.sort) \(query.descending ? "desc" : "asc") \(query.genre.map { "\($0)" } ?? ""): "
                + "\(listing.rows.count) rows in \(took), \(compared) compared")
        }
    }
    private static func ids(_ reader: LibraryReader, _ list: LibraryQuery.List, _ rows: [Int64]) throws -> [String] {
        switch list {
        case .artists: let found = try reader.artists(rows); return rows.map { found[$0]?.id ?? "" }
        case .releases: let found = try reader.releases(rows); return rows.map { found[$0]?.id ?? "" }
        case .tracks: let found = try reader.tracks(rows); return rows.map { found[$0]?.id ?? "" }
        }
    }
    private static func items(_ query: LibraryQuery) -> [URLQueryItem] {
        var items = [URLQueryItem(name: "sort", value: query.sort.rawValue), .init(name: "order", value: query.descending ? "desc" : "asc")]
        switch query.genre {
        case .named(let name): items.append(.init(name: "genre", value: name))
        case .missing: items.append(.init(name: "genre_missing", value: "true"))
        case nil: break
        }
        if let id = query.artistID { items.append(.init(name: "artist_id", value: id)) }
        if let year = query.year { items.append(.init(name: "year", value: String(year))) }
        if let type = query.releaseType { items.append(.init(name: "release_type", value: type)) }
        if query.inLibrary { items.append(.init(name: "in_library", value: "true")) }
        return items
    }
}
