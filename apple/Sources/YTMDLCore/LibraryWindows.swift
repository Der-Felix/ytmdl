import Foundation

// Lists by position (`library.windows`, docs/api.md, "Lists"): the index of a
// list says how long it is and where to begin reading for any of its rows.

/// `GET /library/index/{list}`.
public struct LibraryListIndex: Decodable, Equatable, Sendable {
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
        if !text.isEmpty { items.append(.init(name: "q", value: text)) }
        if inLibrary { items.append(.init(name: "in_library", value: "true")) }
        return items
    }
    /// The albums as the library page shows them. `genre` is the app's value:
    /// empty for all, "__none__" for albums without one.
    public static func albums(sort: LibraryAlbumSort, genre: String, text: String = "") -> LibraryQuery {
        var query = LibraryQuery(.releases, sort: LibrarySort(rawValue: sort.rawValue) ?? .recent, descending: sort.order == "desc",
                     genre: genre.isEmpty ? nil : genre == "__none__" ? .missing : .named(genre))
        query.text = text
        return query
    }
    public static func artists(text: String = "") -> LibraryQuery {
        var query = LibraryQuery(.artists, sort: .name)
        query.text = text
        return query
    }
}

/// The part of a long list of equal lines that is there, for Apple TV: some
/// hundred lines around the position, whatever the length of the list.
public struct LineWindow: Equatable, Sendable {
    /// Lines that are added at once, and that stay on each side.
    public static let span = 240
    /// With more lines than this, those above the position go again.
    public static let most = 4 * span
    private static let margin = 80
    public private(set) var lower = 0
    public private(set) var upper = span
    public init() {}

    public mutating func reset() { self = LineWindow() }
    /// Puts `line` on screen; it lies `line - lower` lines below the first one.
    public mutating func jump(to line: Int) {
        lower = max(0, line - Self.span); upper = line + Self.span
    }
    /// `line` is at the top of the screen. Answers by how many lines what is on
    /// screen has to move down because lines came or went above it.
    public mutating func moved(to line: Int) -> Int {
        let before = lower
        if line > upper - Self.margin { upper += Self.span }
        if lower > 0 && line < lower + Self.margin {
            lower -= min(Self.span, lower)
            upper = min(upper, lower + Self.most)
        } else if upper - lower > Self.most {
            lower = max(lower, line - Self.span)
        }
        return before - lower
    }
}
