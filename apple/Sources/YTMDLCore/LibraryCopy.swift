import Foundation

// The copy of the library: one SQLite file per account and server with every
// artist, release and track. It holds what a list shows and sorts by, nothing
// that belongs to an account, and can be fetched again at any time.

/// A server id. Ids of the server are 32 hexadecimal digits and take 16 bytes
/// here, which keeps their order; any other text is stored as it is.
enum LibraryID {
    static func value(_ id: String?) -> SQLiteValue {
        guard let id, !id.isEmpty else { return .null }
        let text = Array(id.utf8)
        guard text.count == 32 else { return .text(id) }
        var bytes: [UInt8] = []
        bytes.reserveCapacity(16)
        for index in stride(from: 0, to: 32, by: 2) {
            guard let high = digit(text[index]), let low = digit(text[index + 1]) else { return .text(id) }
            bytes.append(high << 4 | low)
        }
        return .blob(bytes[...])
    }
    private static func digit(_ byte: UInt8) -> UInt8? {
        switch byte {
        case 48...57: byte - 48
        case 97...102: byte - 87
        default: nil
        }
    }
    private static let digits = Array("0123456789abcdef".utf8)
    static func text(_ statement: SQLiteStatement, _ column: Int32) -> String {
        guard statement.isBlob(column) else { return statement.text(column) }
        return statement.bytes(column) { bytes in
            String(unsafeUninitializedCapacity: bytes.count * 2) { target in
                for (index, byte) in bytes.enumerated() {
                    target[index * 2] = digits[Int(byte >> 4)]
                    target[index * 2 + 1] = digits[Int(byte & 15)]
                }
                return bytes.count * 2
            }
        }
    }
    /// An id as SQLite sorts it: texts before bytes, each byte by byte.
    struct Order: Comparable {
        private let packed: Bool, bytes: [UInt8]
        init(_ statement: SQLiteStatement, _ column: Int32) { packed = statement.isBlob(column); bytes = statement.bytes(column) { Array($0) } }
        static func < (a: Order, b: Order) -> Bool { a.packed != b.packed ? b.packed : a.bytes.lexicographicallyPrecedes(b.bytes) }
    }
}

/// What a copy holds and how it came about, for the settings.
public struct LibraryCopyInfo: Equatable, Sendable {
    public var artists = 0, releases = 0, tracks = 0
    /// The last time the server said that nothing is missing.
    public var checked: Date?
    /// Seconds spent fetching and storing the complete copy.
    public var seconds = 0.0
    /// Bytes on disk.
    public var bytes: Int64 = 0
    public init() {}
}

/// Writes the copy. A complete copy stays in use until its successor is
/// complete: every copy is a file of its own with a higher number.
public actor LibraryCopyWriter {
    /// Raised when a table changes; a copy of another version is fetched anew.
    static let schemaVersion: Int64 = 2

    private let directory: URL
    private struct File { let url: URL, number: Int, database: SQLiteDatabase, complete: Bool }
    /// The complete copy that lists are read from.
    private var current: File?
    /// The copy being fetched.
    private var next: File?
    /// The copy before `current`. The system's SQLite ends every connection to a
    /// removed file, so it stays until the following sync or the next
    /// start of the app, when nobody reads it any more.
    private var retired: [URL] = []
    private var opened = false
    /// Grows with every page that changed the complete copy, also when the
    /// rest of a sync fails.
    public private(set) var changes = 0

    public init(directory: URL) { self.directory = directory }

    /// Opens what is there. Damaged files and files of another version go.
    public func open() throws {
        guard !opened else { return }
        try prepareDirectory()
        var files: [File] = []
        for (url, number) in Self.files(in: directory) {
            do {
                let database = try SQLiteDatabase(url: url)
                guard try database.number("PRAGMA user_version") == Self.schemaVersion,
                      let complete = try Self.state(database, "complete") else { Self.remove(url); continue }
                try Self.configure(database)
                files.append(File(url: url, number: number, database: database, complete: complete == 1))
            } catch let error as SQLiteError where error.isDamage {
                Self.remove(url)
            }
            // A full disk or a locked device says nothing about the copy: it stays.
        }
        files.sort { $0.number > $1.number }
        current = files.first(where: \.complete)
        next = files.first { !$0.complete && $0.number > (current?.number ?? 0) }
        for file in files where file.number != current?.number && file.number != next?.number { Self.remove(file.url) }
        opened = true
    }
    /// The file lists are read from; nil until a copy is complete.
    public var completeFile: URL? { current?.url }
    /// A complete copy is being fetched.
    public var isCopying: Bool { next != nil }
    public var cursor: String? { get throws { try (next ?? current).flatMap { try Self.cursor($0.database) } } }

    /// Begins a new complete copy and throws away an unfinished one. The
    /// complete one stays.
    public func startOver() throws {
        if let next { self.next = nil; Self.remove(next.url) }
        let number = (current?.number ?? 0) + 1
        // Never the name of a file a reader may still have open.
        var free = number
        while FileManager.default.fileExists(atPath: Self.url(directory, free).path) { free += 1 }
        let url = Self.url(directory, free)
        do {
            let database = try SQLiteDatabase(url: url)
            try Self.configure(database)
            try database.execute(LibrarySchema.tables)
            try database.run("INSERT INTO state (key, value) VALUES ('complete', 0), ('milliseconds', 0)")
            try database.execute("PRAGMA user_version = \(Self.schemaVersion)")
            next = File(url: url, number: free, database: database, complete: false)
        } catch { Self.remove(url); throw error }
        protect(url)
    }

    /// Stores a page and its cursor in one step. `elapsed` is what fetching it took.
    public func store(_ page: LibraryChangesPage, elapsed: Duration = .zero) throws {
        guard let file = next ?? current else { throw SQLiteError(21 /* SQLITE_MISUSE */) }
        let started = ContinuousClock.now
        let database = file.database
        try database.transaction {
            try LibraryRows.store(page, in: database)
            try database.run("INSERT OR REPLACE INTO state (key, value) VALUES ('cursor', ?)", [.text(page.cursor)])
            if !file.complete {
                let spent = Int64((elapsed + (ContinuousClock.now - started)) / .milliseconds(1))
                try database.run("UPDATE state SET value = value + ? WHERE key = 'milliseconds'", [.int(spent)])
            }
        }
        if file.complete && !page.isEmpty { changes += 1 }
    }
    /// The server has nothing more: the copy is complete or up to date.
    public func finish(at date: Date = .now) throws {
        let checked = SQLiteValue.int(Int64(date.timeIntervalSince1970 * 1000))
        if let next {
            let started = ContinuousClock.now
            try next.database.transaction {
                // Only now: an index that grows with every row costs far more.
                try next.database.execute(LibrarySchema.indexes)
                let spent = Int64((ContinuousClock.now - started) / .milliseconds(1))
                try next.database.run("UPDATE state SET value = value + ? WHERE key = 'milliseconds'", [.int(spent)])
                try next.database.run("INSERT OR REPLACE INTO state (key, value) VALUES ('complete', 1), ('checked', ?)", [checked])
            }
            // Stored as complete, so it is the current one whatever follows.
            if let current { retired.append(current.url) }
            current = File(url: next.url, number: next.number, database: next.database, complete: true)
            self.next = nil
            // Only tidying up; a full disk may refuse it.
            try? next.database.execute("PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE)")
        } else if let current {
            for url in retired { Self.remove(url) }
            retired = []
            try current.database.run("INSERT OR REPLACE INTO state (key, value) VALUES ('checked', ?)", [checked])
        }
    }
    /// The complete copy, or with none what has arrived so far.
    public func info() throws -> LibraryCopyInfo {
        var info = LibraryCopyInfo()
        guard let file = current ?? next else { return info }
        info = try counts(file)
        info.checked = try Self.state(file.database, "checked").map { Date(timeIntervalSince1970: Double($0) / 1000) }
        info.seconds = Double(try Self.state(file.database, "milliseconds") ?? 0) / 1000
        info.bytes = Self.size(directory)
        return info
    }
    /// Rows of the copy that is being fetched, for its progress.
    public func progress() throws -> LibraryCopyInfo { try next.map(counts) ?? LibraryCopyInfo() }
    private func counts(_ file: File) throws -> LibraryCopyInfo {
        var info = LibraryCopyInfo()
        info.artists = Int(try file.database.number("SELECT COUNT(*) FROM artists") ?? 0)
        info.releases = Int(try file.database.number("SELECT COUNT(*) FROM releases") ?? 0)
        info.tracks = Int(try file.database.number("SELECT COUNT(*) FROM tracks") ?? 0)
        return info
    }
    /// Closes and deletes everything.
    public func removeAll() {
        current = nil; next = nil; retired = []; opened = false
        try? FileManager.default.removeItem(at: directory)
    }

    // MARK: Files

    private static func configure(_ database: SQLiteDatabase) throws {
        // Readers go on while a page is stored; a crash loses the last pages
        // together with their cursor, never one without the other.
        _ = try database.number("PRAGMA journal_mode = WAL")
        try database.execute("PRAGMA synchronous = NORMAL; PRAGMA cache_size = -8000; PRAGMA journal_size_limit = 4194304")
    }
    private static func url(_ directory: URL, _ number: Int) -> URL { directory.appendingPathComponent("copy-\(number).sqlite") }
    private static func files(in directory: URL) -> [(URL, Int)] {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
        return names.compactMap { name in
            guard name.hasPrefix("copy-"), name.hasSuffix(".sqlite"), let number = Int(name.dropFirst(5).dropLast(7)) else { return nil }
            return (url(directory, number), number)
        }
    }
    private static func remove(_ url: URL) {
        for suffix in ["-wal", "-shm", ""] { try? FileManager.default.removeItem(atPath: url.path + suffix) }
    }
    private static func size(_ directory: URL) -> Int64 {
        let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.totalFileAllocatedSizeKey])) ?? []
        return files.reduce(0) { $0 + Int64((try? $1.resourceValues(forKeys: [.totalFileAllocatedSizeKey]).totalFileAllocatedSize) ?? 0) }
    }
    private static func state(_ database: SQLiteDatabase, _ key: String) throws -> Int64? {
        try database.number("SELECT value FROM state WHERE key = ?", [.text(key)])
    }
    private static func cursor(_ database: SQLiteDatabase) throws -> String? {
        let statement = try database.statement("SELECT value FROM state WHERE key = 'cursor'")
        defer { statement.reset() }
        return try statement.step() ? statement.text(0) : nil
    }
    private func prepareDirectory() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        var directory = directory
        var values = URLResourceValues(); values.isExcludedFromBackup = true
        try directory.setResourceValues(values)
        protect(directory)
    }
    /// Readable while the device is locked once it was unlocked, so that music
    /// and a sync go on. SQLite gives its side files the same protection.
    private func protect(_ url: URL) {
        #if os(iOS)
        try? FileManager.default.setAttributes([.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: url.path)
        #endif
    }
}

// MARK: - Tables

enum LibrarySchema {
    /// Text is compared byte by byte as UTF-8, which is the server's order of
    /// the sort keys. Unknown numbers are 0 as on the server. `n` is a row's
    /// own number here; lists are made of it. An id is `ANY`: see `LibraryID`.
    /// Searches read the `_search` tables from front to back, so those hold
    /// nothing but what decides over a hit: its folded names, date and id.
    static let tables = """
        CREATE TABLE state (key TEXT PRIMARY KEY, value ANY) STRICT, WITHOUT ROWID;
        CREATE TABLE artists (
            n INTEGER PRIMARY KEY, id ANY NOT NULL UNIQUE, name TEXT NOT NULL, sort_key TEXT NOT NULL,
            genres TEXT, cover_hash TEXT, created_at INTEGER NOT NULL
        ) STRICT;
        CREATE TABLE artist_genres (genre TEXT NOT NULL, artist_id ANY NOT NULL, PRIMARY KEY (genre, artist_id)) STRICT, WITHOUT ROWID;
        CREATE TABLE releases (
            n INTEGER PRIMARY KEY, id ANY NOT NULL UNIQUE, artist_id ANY, title TEXT NOT NULL, album_artist TEXT NOT NULL,
            release_type TEXT, year INTEGER NOT NULL, title_key TEXT NOT NULL, artist_key TEXT NOT NULL,
            cover_hash TEXT, created_at INTEGER NOT NULL
        ) STRICT;
        CREATE TABLE tracks (
            n INTEGER PRIMARY KEY, id ANY NOT NULL UNIQUE, release_id ANY, artist_id ANY, title TEXT NOT NULL,
            artists TEXT, album TEXT NOT NULL, album_artist TEXT NOT NULL, disc_number INTEGER NOT NULL,
            track_number INTEGER NOT NULL, duration_ms INTEGER NOT NULL, year INTEGER NOT NULL, lyrics_state TEXT,
            codec TEXT, title_key TEXT NOT NULL, album_key TEXT NOT NULL, artist_key TEXT NOT NULL, created_at INTEGER NOT NULL
        ) STRICT;
        """ + [LibraryQuery.List.artists, .releases, .tracks].map { list in """

        CREATE TABLE \(list.rawValue)_search (
            n INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, id ANY NOT NULL, search TEXT NOT NULL
        ) STRICT;
        CREATE TRIGGER \(list.rawValue)_gone AFTER DELETE ON \(list.rawValue) BEGIN DELETE FROM \(list.rawValue)_search WHERE n = OLD.n; END;
        """ }.joined()
    /// One for every order the app offers, and those the filters need.
    static let indexes = """
        CREATE INDEX artists_name ON artists (sort_key, id);
        CREATE INDEX artist_genres_artist ON artist_genres (artist_id);
        CREATE INDEX releases_recent ON releases (created_at, id);
        CREATE INDEX releases_title ON releases (title_key, id);
        CREATE INDEX releases_by_artist ON releases (artist_key, title_key, id);
        CREATE INDEX releases_year ON releases (year, title_key, id);
        CREATE INDEX releases_artist ON releases (artist_id);
        CREATE INDEX tracks_recent ON tracks (created_at, id);
        CREATE INDEX tracks_title ON tracks (title_key, id);
        CREATE INDEX tracks_by_artist ON tracks (artist_key, title_key, id);
        CREATE INDEX tracks_album ON tracks (album_key, artist_key, release_id, disc_number, track_number, id);
        CREATE INDEX tracks_artist ON tracks (artist_id);
        CREATE INDEX tracks_release ON tracks (release_id);
        """
}

enum LibraryRows {
    /// The folded names of a row, each between a mark of its own and an end, as
    /// in the server's search columns. Folded text contains neither.
    static let title = UInt8(ascii: "\t"), artist: UInt8 = 0x0b, album: UInt8 = 0x0c, end = UInt8(ascii: "\n")
    static func store(_ page: LibraryChangesPage, in database: SQLiteDatabase) throws {
        // Albums and artists repeat from title to title.
        var known: [String: [UInt8]] = [:]
        func names(_ title: String, _ others: (UInt8, String?)...) -> SQLiteValue {
            var bytes = [Self.title] + LibraryText.fold(title).utf8 + [end]
            for (mark, name) in others {
                let name = name ?? ""
                let folded = known[name] ?? Array(LibraryText.fold(name).utf8)
                known[name] = folded
                bytes += [mark] + folded + [end]
            }
            return .text(String(decoding: bytes, as: UTF8.self))
        }
        func search(_ list: LibraryQuery.List) throws -> SQLiteStatement {
            try database.statement("INSERT OR REPLACE INTO \(list.rawValue)_search (n, created_at, id, search) VALUES (?, ?, ?, ?)")
        }
        /// Stores a row and answers with its number.
        func insert(_ statement: SQLiteStatement, _ values: [SQLiteValue]) throws -> SQLiteValue {
            try statement.bind(values)
            defer { statement.reset() }
            guard try statement.step() else { throw SQLiteError(21 /* SQLITE_MISUSE */) }
            return .int(statement.int(0))
        }
        func run(_ statement: SQLiteStatement, _ values: [SQLiteValue]) throws {
            try statement.bind(values)
            while try statement.step() {}
            statement.reset()
        }
        func text(_ value: String?) -> SQLiteValue { value.map { $0.isEmpty ? .null : .text($0) } ?? .null }
        func number(_ value: Int?) -> SQLiteValue { .int(Int64(value ?? 0)) }

        if !page.artists.isEmpty {
            let main = try upsert(database, "artists", ["id", "name", "sort_key", "genres", "cover_hash", "created_at"])
            let index = try search(.artists)
            let forget = try database.statement("DELETE FROM artist_genres WHERE artist_id = ?")
            let genre = try database.statement("INSERT OR IGNORE INTO artist_genres (genre, artist_id) VALUES (?, ?)")
            for artist in page.artists {
                let id = LibraryID.value(artist.id)
                let genres = artist.genres ?? []
                let created = SQLiteValue.int(LibraryTime.microseconds(artist.createdAt))
                let row = try insert(main, [id, .text(artist.name), .text(artist.sortKey), genres.isEmpty ? .null : .text(strings(genres)),
                                              text(artist.coverHash), created])
                try run(index, [row, created, id, names(artist.name)])
                try run(forget, [id])
                for name in genres { try run(genre, [.text(name.lowercased()), id]) }
            }
        }
        if !page.releases.isEmpty {
            let index = try search(.releases)
            let main = try upsert(database, "releases", ["id", "artist_id", "title", "album_artist", "release_type", "year",
                                                           "title_key", "artist_key", "cover_hash", "created_at"])
            for release in page.releases {
                let id = LibraryID.value(release.id), created = SQLiteValue.int(LibraryTime.microseconds(release.createdAt))
                let row = try insert(main, [id, LibraryID.value(release.artistID), .text(release.title), .text(release.albumArtist ?? ""),
                                              text(release.releaseType), number(release.year), .text(release.titleKey), .text(release.artistKey),
                                              text(release.coverHash), created])
                try run(index, [row, created, id, names(release.title, (Self.artist, release.albumArtist))])
            }
        }
        if !page.tracks.isEmpty {
            let index = try search(.tracks)
            let main = try upsert(database, "tracks", ["id", "release_id", "artist_id", "title", "artists", "album", "album_artist",
                                                         "disc_number", "track_number", "duration_ms", "year", "lyrics_state", "codec",
                                                         "title_key", "album_key", "artist_key", "created_at"])
            for track in page.tracks {
                let id = LibraryID.value(track.id), created = SQLiteValue.int(LibraryTime.microseconds(track.createdAt))
                let row = try insert(main, [id, LibraryID.value(track.releaseID), LibraryID.value(track.artistID), .text(track.title),
                                 track.artists.map { .text(strings($0)) } ?? .null, .text(track.album ?? ""), .text(track.albumArtist ?? ""),
                                 number(track.discNumber), number(track.trackNumber), number(track.durationMs), number(track.year),
                                 text(track.lyricsState), text(track.codec), .text(track.titleKey), .text(track.albumKey ?? ""),
                                 .text(track.artistKey ?? ""), created])
                try run(index, [row, created, id, names(track.title, (Self.artist, track.albumArtist), (Self.album, track.album))])
            }
        }
        for (table, ids) in [("artists", page.deleted?.artists), ("releases", page.deleted?.releases), ("tracks", page.deleted?.tracks)] {
            for id in ids ?? [] {
                try run(try database.statement("DELETE FROM \(table) WHERE id = ?"), [LibraryID.value(id)])
                if table == "artists" { try run(try database.statement("DELETE FROM artist_genres WHERE artist_id = ?"), [LibraryID.value(id)]) }
            }
        }
    }
    private static func upsert(_ database: SQLiteDatabase, _ table: String, _ columns: [String]) throws -> SQLiteStatement {
        try database.statement("INSERT INTO \(table) (\(columns.joined(separator: ", "))) VALUES (\(columns.map { _ in "?" }.joined(separator: ", "))) "
            + "ON CONFLICT (id) DO UPDATE SET " + columns.dropFirst().map { "\($0) = excluded.\($0)" }.joined(separator: ", ") + " RETURNING n")
    }
    static func strings(_ values: [String]) -> String {
        (try? JSONEncoder().encode(values)).map { String(decoding: $0, as: UTF8.self) } ?? "[]"
    }
    static func strings(_ json: String) -> [String] { (try? JSONDecoder().decode([String].self, from: Data(json.utf8))) ?? [] }
}
