import Foundation

// Searching the copy of the library while somebody types. The hits and their
// order are the server's (docs/api.md, `GET /library/search`) from three letters
// on. One or two letters are the beginning of a name, by its sort key. Digits are
// padded there and other scripts say much with two characters, so "U2" and "19"
// are looked for like longer texts.
//
// There is no word index: reading the folded names of 250,000 titles from front
// to back takes some 25 ms whatever is looked for, needs nothing to be kept up
// to date, and finds parts of words as the server does.

extension LibraryReader {
    /// `text` is found at the beginning of names only.
    public static func isShort(_ text: String) -> Bool {
        let text = LibraryText.fold(text)
        return text.utf8.count <= 2 && text.utf8.allSatisfy { (UInt8(ascii: "a")...UInt8(ascii: "z")).contains($0) }
    }
    /// Artists, albums and titles with `text` in their name, album artist or
    /// album, the best ones first. Stops when the task is cancelled.
    public func search(_ text: String, limit: Int) throws -> SearchResults {
        let text = LibraryText.fold(text)
        guard !text.isEmpty else { return SearchResults(artists: [], releases: [], tracks: []) }
        let short = Self.isShort(text)
        func find(_ list: LibraryQuery.List) throws -> (rows: [Int64], more: Bool) {
            // One more tells whether there are more.
            let rows = try lock.withLock { try short ? beginning(list, with: text, limit: limit + 1) : best(list, text, limit: limit + 1) }
            return (Array(rows.prefix(limit)), rows.count > limit)
        }
        let artists = try find(.artists), releases = try find(.releases), tracks = try find(.tracks)
        let names = try self.artists(artists.rows), albums = try self.releases(releases.rows), titles = try self.tracks(tracks.rows)
        return SearchResults(artists: artists.rows.compactMap { names[$0] }, releases: releases.rows.compactMap { albums[$0] },
                             tracks: tracks.rows.compactMap { titles[$0] },
                             hasMore: .init(artists: artists.more, releases: releases.more, tracks: tracks.more))
    }

    /// Names that begin with `text`, in their order.
    private func beginning(_ list: LibraryQuery.List, with text: String, limit: Int) throws -> [Int64] {
        let key = list == .artists ? LibraryText.artistKey(text) : LibraryText.titleKey(text)
        let column = list == .artists ? "sort_key" : "title_key"
        // Nothing sorts behind the last character there is.
        let statement = try database.statement("SELECT n FROM \(list.rawValue) WHERE \(column) >= ? AND \(column) < ? ORDER BY \(column), id LIMIT ?")
        defer { statement.reset() }
        try statement.bind([.text(key), .text(key + "\u{10FFFF}"), .int(Int64(limit))])
        var rows: [Int64] = []
        while try statement.step() { rows.append(statement.int(0)) }
        return rows
    }

    private struct Hit {
        /// 1 and 2: the name is or begins with the text; 3 and 4 the same for the
        /// album artist, 5 and 6 for the album; 7 the text is anywhere else.
        var rank: Int, created: Int64, id: LibraryID.Order, n: Int64
        func precedes(_ other: Hit) -> Bool {
            if rank != other.rank { return rank < other.rank }
            if created != other.created { return created > other.created }
            return other.id < id
        }
    }
    private func best(_ list: LibraryQuery.List, _ text: String, limit: Int) throws -> [Int64] {
        // Equal artists follow their order, which is the one they are read in;
        // albums and titles the date, newest first.
        let statement = try database.statement(list == .artists
            ? "SELECT s.search, s.n, 0, NULL FROM artists a CROSS JOIN artists_search s ON s.n = a.n ORDER BY a.sort_key, a.id"
            : "SELECT search, n, created_at, id FROM \(list.rawValue)_search")
        defer { statement.reset() }
        var best: [Hit] = []
        try read(statement, containing: text) { names, place, needle in
            let rank = Self.rank(names, place, needle), created = statement.int(2)
            if best.count == limit, let last = best.last, (rank, -created) > (last.rank, -last.created) { return }
            let hit = Hit(rank: rank, created: created, id: LibraryID.Order(statement, 3), n: statement.int(1))
            if best.count == limit, let last = best.last {
                guard hit.precedes(last) else { return }
                best.removeLast()
            }
            best.insert(hit, at: best.firstIndex { hit.precedes($0) } ?? best.count)
        }
        return best.map(\.n)
    }
    /// The rows of a list with `text` in their names, for its filter.
    func matches(_ list: LibraryQuery.List, _ text: String) throws -> Set<Int64> {
        let statement = try database.statement("SELECT search, n FROM \(list.rawValue)_search")
        defer { statement.reset() }
        var rows: Set<Int64> = []
        try read(statement, containing: text) { _, _, _ in rows.insert(statement.int(1)) }
        return rows
    }
    /// Reads every row and calls `found` for those whose first column contains
    /// the folded text, with its first place.
    private func read(_ statement: SQLiteStatement, containing text: String,
                      found: (UnsafeRawBufferPointer, UnsafeRawPointer, UnsafeRawBufferPointer) -> Void) throws {
        try Array(text.utf8).withUnsafeBytes { needle in
            var count = 0
            while try statement.step() {
                count += 1
                if count % 4_096 == 0 { try Task.checkCancellation() }
                statement.bytes(0) { names in
                    if let place = Self.place(of: needle, in: names, from: names.baseAddress) { found(names, place, needle) }
                }
            }
        }
    }
    private static func place(of needle: UnsafeRawBufferPointer, in names: UnsafeRawBufferPointer, from start: UnsafeRawPointer?) -> UnsafeRawPointer? {
        guard let start, let base = names.baseAddress, let text = needle.baseAddress else { return nil }
        return memmem(start, names.count - (start - base), text, needle.count).map { UnsafeRawPointer($0) }
    }
    /// Every name stands between a mark of its own and a line break (`LibraryRows.names`),
    /// so there is a byte on both sides of each place.
    private static func rank(_ names: UnsafeRawBufferPointer, _ first: UnsafeRawPointer, _ needle: UnsafeRawBufferPointer) -> Int {
        var rank = 7
        var place: UnsafeRawPointer? = first
        while let here = place, rank > 1 {
            let begins = switch (here - 1).load(as: UInt8.self) { case LibraryRows.title: 1; case LibraryRows.artist: 3; case LibraryRows.album: 5; default: 7 }
            if begins < 7 { rank = min(rank, (here + needle.count).load(as: UInt8.self) == LibraryRows.end ? begins : begins + 1) }
            place = Self.place(of: needle, in: names, from: here + 1)
        }
        return rank
    }
}

/// The last searches in whole milliseconds, rounded up.
public struct SearchTimes: Equatable, Sendable {
    public static let most = 50
    private var times: [Int] = []
    public init() {}
    /// A search that was cut short says only that it takes longer, which counts
    /// when it was not among the quick ones already.
    public mutating func add(_ duration: Duration, complete: Bool = true) {
        let time = Int((duration / .milliseconds(1)).rounded(.up))
        guard complete || time > median ?? 0 else { return }
        times.append(time)
        if times.count > Self.most { times.removeFirst() }
    }
    public var median: Int? { times.isEmpty ? nil : times.sorted()[times.count / 2] }
    public var longest: Int? { times.max() }
}
