import Foundation

// Lists from the copy of the library in exactly the server's order
// (docs/api.md, "Sorting like the server").

public enum LibrarySort: String, CaseIterable, Sendable {
    case name, recent, title, artist, album, year, duration
    case trackNumber = "track_number", releaseCount = "release_count"
    /// The server's direction without an explicit one.
    public var descendsByDefault: Bool { [.recent, .year, .duration, .releaseCount].contains(self) }
}

public struct LibraryQuery: Hashable, Sendable {
    public enum List: String, Sendable { case artists, releases, tracks }
    public enum Genre: Hashable, Sendable { case named(String), missing }
    public var list: List
    public var sort: LibrarySort
    public var descending: Bool
    public var genre: Genre?
    public var artistID: String?
    public var releaseID: String?
    public var year: Int?
    public var releaseType: String?
    public var lyricsState: String?
    /// Only releases that have titles.
    public var inLibrary = false
    /// Only rows with this text in their names, as the server's `q`.
    public var text = ""
    public init(_ list: List, sort: LibrarySort, descending: Bool? = nil, genre: Genre? = nil) {
        self.list = list; self.sort = sort; self.genre = genre
        self.descending = descending ?? sort.descendsByDefault
    }
}

/// A group of names in a list that is sorted by them: "#", "A" to "Z", "…".
public struct LibraryLetter: Hashable, Decodable, Sendable {
    public let letter: String
    /// The number of rows before the group.
    public let start: Int
    public let count: Int
    public init(letter: String, start: Int, count: Int) { self.letter = letter; self.start = start; self.count = count }
}

/// The order of a whole list: a number for each row, eight bytes each. What a
/// row shows is read when it comes on screen.
public struct LibraryListing: Sendable {
    public let rows: [Int64]
    public let letters: [LibraryLetter]
    public init(rows: [Int64], letters: [LibraryLetter]) { self.rows = rows; self.letters = letters }
}

/// Reads one complete copy. Calls wait for each other, so the main thread and a
/// background task use a reader of their own.
public final class LibraryReader: @unchecked Sendable {
    // `database` and its statements are only touched while `lock` is held.
    let lock = NSLock()
    let database: SQLiteDatabase
    public let url: URL

    /// `cache` is in KB. A search reads everything once, so it gains nothing from more.
    public init(url: URL, cache: Int = 4_000) throws {
        self.url = url
        database = try SQLiteDatabase(url: url, readOnly: true)
        try database.execute("PRAGMA cache_size = -\(cache); PRAGMA query_only = 1")
    }

    private struct Order { let keys: [String]; var named = false }
    private static func order(_ query: LibraryQuery) throws -> Order {
        switch (query.list, query.sort) {
        case (.artists, .name): Order(keys: ["sort_key"], named: true)
        case (.artists, .releaseCount): Order(keys: ["(SELECT COUNT(*) FROM releases r WHERE r.artist_id = artists.id)", "sort_key"])
        case (.artists, .recent), (.releases, .recent), (.tracks, .recent): Order(keys: ["created_at"])
        case (.releases, .title), (.tracks, .title): Order(keys: ["title_key"], named: true)
        case (.releases, .artist), (.tracks, .artist): Order(keys: ["artist_key", "title_key"], named: true)
        case (.releases, .year), (.tracks, .year): Order(keys: ["year", "title_key"])
        case (.tracks, .album): Order(keys: ["album_key", "artist_key", "release_id", "disc_number", "track_number"], named: true)
        case (.tracks, .duration): Order(keys: ["duration_ms", "title_key"])
        case (.tracks, .trackNumber): Order(keys: ["disc_number", "track_number", "title_key"])
        default: throw LibraryQueryError.unsupported
        }
    }
    public func listing(_ query: LibraryQuery) throws -> LibraryListing {
        let order = try Self.order(query)
        let (conditions, values) = filter(query)
        let direction = query.descending ? " DESC" : ""
        let sql = "SELECT n FROM \(query.list.rawValue)"
            + (conditions.isEmpty ? "" : " WHERE " + conditions.joined(separator: " AND "))
            + " ORDER BY " + (order.keys + ["id"]).map { $0 + direction }.joined(separator: ", ")
        return try lock.withLock {
            // One moment for both steps, whatever is stored meanwhile.
            try database.execute("BEGIN")
            defer { try? database.execute("COMMIT") }
            let statement = try database.statement(sql)
            defer { statement.reset() }
            try statement.bind(values)
            var rows: [Int64] = []
            if query.text.isEmpty {
                while try statement.step() { rows.append(statement.int(0)) }
            } else {
                let folded = LibraryText.fold(query.text)
                let matches = folded.isEmpty ? [] : try matches(query.list, folded)
                while try statement.step() { if matches.contains(statement.int(0)) { rows.append(statement.int(0)) } }
            }
            let letters = order.named ? try letters(rows, query, key: order.keys[0]) : []
            return LibraryListing(rows: rows, letters: letters)
        }
    }
    private func filter(_ query: LibraryQuery) -> ([String], [SQLiteValue]) {
        var conditions: [String] = [], values: [SQLiteValue] = []
        func add(_ condition: String, _ value: SQLiteValue? = nil) { conditions.append(condition); if let value { values.append(value) } }
        let owner = query.list == .artists ? "id" : "artist_id"
        switch query.genre {
        case .named(let name): add("\(owner) IN (SELECT artist_id FROM artist_genres WHERE genre = ?)", .text(name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()))
        case .missing where query.list == .artists: add("genres IS NULL")
        case .missing: add("(artist_id IN (SELECT id FROM artists WHERE genres IS NULL) OR artist_id IS NULL)")
        case nil: break
        }
        if let id = query.artistID { add("artist_id = ?", LibraryID.value(id)) }
        if let id = query.releaseID { add("release_id = ?", LibraryID.value(id)) }
        if let year = query.year { add("year = ?", .int(Int64(year))) }
        if let type = query.releaseType { add("release_type = ?", .text(type)) }
        if let state = query.lyricsState { add("lyrics_state = ?", .text(state)) }
        if query.inLibrary { add("EXISTS (SELECT 1 FROM tracks t WHERE t.release_id = releases.id)") }
        return (conditions, values)
    }

    // MARK: Letters

    /// The rows are sorted, so the start of each group is found by bisection.
    private func letters(_ rows: [Int64], _ query: LibraryQuery, key: String) throws -> [LibraryLetter] {
        guard !rows.isEmpty else { return [] }
        let statement = try database.statement("SELECT \(key) FROM \(query.list.rawValue) WHERE n = ?")
        func group(_ index: Int) throws -> Int {
            statement.reset()
            try statement.bind([.int(rows[index])])
            guard try statement.step() else { return 0 }
            defer { statement.reset() }
            return Self.group(statement.bytes(0) { $0.first })
        }
        var result: [LibraryLetter] = []
        var start = 0
        while start < rows.count {
            let current = try group(start)
            var low = start + 1, high = rows.count
            while low < high {
                let middle = (low + high) / 2
                if try group(middle) == current { low = middle + 1 } else { high = middle }
            }
            result.append(LibraryLetter(letter: Self.names[current], start: start, count: low - start))
            start = low
        }
        return result
    }
    static let names = ["#"] + (65...90).map { String(UnicodeScalar(UInt8($0))) } + ["…"]
    /// As the server groups: before "a", "a" to "z", everything behind.
    private static func group(_ byte: UInt8?) -> Int {
        guard let byte, byte >= UInt8(ascii: "a") else { return 0 }
        return byte <= UInt8(ascii: "z") ? Int(byte) - 96 : 27
    }

    // MARK: Rows

    /// The rows with these numbers. One that is gone meanwhile is missing.
    private func read<T>(_ rows: some Sequence<Int64>, _ sql: String, _ make: (SQLiteStatement) -> T) throws -> [Int64: T] {
        try lock.withLock {
            let statement = try database.statement(sql)
            defer { statement.reset() }
            var found: [Int64: T] = [:]
            for row in rows {
                statement.reset()
                try statement.bind([.int(row)])
                if try statement.step() { found[row] = make(statement) }
            }
            return found
        }
    }
    public func artists(_ rows: some Sequence<Int64>) throws -> [Int64: Artist] {
        try read(rows, """
            SELECT id, name, genres, (SELECT COUNT(*) FROM tracks t WHERE t.artist_id = artists.id),
                (SELECT COUNT(*) FROM releases r WHERE r.artist_id = artists.id), cover_hash FROM artists WHERE n = ?
            """) { row in
            Artist(id: LibraryID.text(row, 0), name: row.text(1), genres: row.isNull(2) ? nil : LibraryRows.strings(row.text(2)),
                   trackCount: Int(row.int(3)), releaseCount: Int(row.int(4)),
                   coverHash: row.isNull(5) ? nil : row.text(5))
        }
    }
    public func releases(_ rows: some Sequence<Int64>) throws -> [Int64: Release] {
        try read(rows, """
            SELECT id, title, album_artist, year, release_type, (SELECT COUNT(*) FROM tracks t WHERE t.release_id = releases.id), cover_hash
            FROM releases WHERE n = ?
            """) { row in
            let artist = row.text(2)
            return Release(id: LibraryID.text(row, 0), title: row.text(1), artists: artist.isEmpty ? [] : [artist], year: Int(row.int(3)),
                           trackCountInLibrary: Int(row.int(5)), releaseType: row.isNull(4) ? nil : row.text(4), albumArtist: artist.isEmpty ? nil : artist,
                           coverHash: row.isNull(6) ? nil : row.text(6))
        }
    }
    public func tracks(_ rows: some Sequence<Int64>) throws -> [Int64: Track] {
        try read(rows, """
            SELECT id, title, artists, album, album_artist, duration_ms, codec, track_number, disc_number, artist_id, release_id,
                (SELECT cover_hash FROM releases r WHERE r.id = tracks.release_id) FROM tracks WHERE n = ?
            """) { row in
            let albumArtist = row.text(4)
            let artists = row.isNull(2) ? (albumArtist.isEmpty ? [] : [albumArtist]) : LibraryRows.strings(row.text(2))
            return Track(id: LibraryID.text(row, 0), title: row.text(1), artists: artists, album: row.text(3), durationMs: Int(row.int(5)),
                         codec: row.isNull(6) ? nil : row.text(6), albumArtist: albumArtist.isEmpty ? nil : albumArtist,
                         trackNumber: Int(row.int(7)), discNumber: Int(row.int(8)),
                         artistId: row.isNull(9) ? nil : LibraryID.text(row, 9), releaseId: row.isNull(10) ? nil : LibraryID.text(row, 10),
                         coverHash: row.isNull(11) ? nil : row.text(11))
        }
    }
    /// The cover of an artist, an album or a title, which is that of its album.
    /// Nil for what the copy does not have.
    public func cover(_ kind: String, _ id: String) throws -> (kind: String, id: String, hash: String?)? {
        let sql: String
        switch kind {
        case "artists": sql = "SELECT id, cover_hash FROM artists WHERE id = ?"
        case "releases": sql = "SELECT id, cover_hash FROM releases WHERE id = ?"
        case "tracks": sql = "SELECT r.id, r.cover_hash FROM tracks t JOIN releases r ON r.id = t.release_id WHERE t.id = ?"
        default: return nil
        }
        return try lock.withLock {
            let statement = try database.statement(sql)
            defer { statement.reset() }
            try statement.bind([LibraryID.value(id)])
            guard try statement.step() else { return nil }
            return (kind == "tracks" ? "releases" : kind, LibraryID.text(statement, 0), statement.isNull(1) ? nil : statement.text(1))
        }
    }
}

public enum LibraryQueryError: Error { case unsupported }
