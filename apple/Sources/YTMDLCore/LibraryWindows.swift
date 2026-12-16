import Foundation

// Lists by position (`library.windows`, docs/api.md, "Lists"): the index of a
// list says how long it is and where to begin reading for any of its rows.

/// `GET /library/index/{list}`.
public struct LibraryListIndex: Decodable, Sendable {
    public let total: Int
    public let step: Int
    public let positions: [String]
    public let letters: [LibraryLetter]
    public init(total: Int, step: Int, positions: [String], letters: [LibraryLetter]) {
        self.total = total; self.step = step; self.positions = positions; self.letters = letters
    }
    /// What to ask for so that the answer begins with `row`, counted from zero.
    public func place(of row: Int) -> [URLQueryItem] {
        let block = step > 0 ? min(row / step, positions.count) : 0
        return [.init(name: "after", value: block > 0 ? positions[block - 1] : ""), .init(name: "offset", value: String(row - block * max(step, 0)))]
    }
}

extension LibraryQuery {
    /// Every list in pages that fit the server's limit and divide the index's step.
    public static let windowSize = 100
    public var path: String { "/library/" + list.rawValue }
    public var indexPath: String { "/library/index/" + list.rawValue }
    /// Sorting and filters in the server's words.
    public var queryItems: [URLQueryItem] {
        var items = [URLQueryItem(name: "sort", value: sort.rawValue), URLQueryItem(name: "order", value: descending ? "desc" : "asc")]
        switch genre {
        case .named(let name): items.append(.init(name: "genre", value: name))
        case .missing: items.append(.init(name: "genre_missing", value: "true"))
        case nil: break
        }
        if let artistID { items.append(.init(name: "artist_id", value: artistID)) }
        if let releaseID { items.append(.init(name: "release_id", value: releaseID)) }
        if let year { items.append(.init(name: "year", value: String(year))) }
        if let releaseType { items.append(.init(name: "release_type", value: releaseType)) }
        if let lyricsState { items.append(.init(name: "lyrics_state", value: lyricsState)) }
        if inLibrary { items.append(.init(name: "in_library", value: "true")) }
        return items
    }
    /// The albums as the library page shows them. `genre` is the app's value:
    /// empty for all, "__none__" for albums without one.
    public static func albums(sort: LibraryAlbumSort, genre: String) -> LibraryQuery {
        LibraryQuery(.releases, sort: LibrarySort(rawValue: sort.rawValue) ?? .recent, descending: sort.order == "desc",
                     genre: genre.isEmpty ? nil : genre == "__none__" ? .missing : .named(genre))
    }
}
