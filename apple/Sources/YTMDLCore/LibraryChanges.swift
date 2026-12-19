import Foundation

// One page of `GET /library/changes` (docs/api.md, "Keeping a copy"). The keys
// are spelled out: converting the names of 250,000 rows costs more than
// reading them.

public struct LibraryChangesPage: Decodable, Sendable {
    public struct Artist: Decodable, Sendable {
        let id: String, name: String, sortKey: String
        let genres: [String]?, coverHash: String?, createdAt: String?
        enum CodingKeys: String, CodingKey { case id, name, sortKey = "sort_key", genres, coverHash = "cover_hash", createdAt = "created_at" }
    }
    public struct Release: Decodable, Sendable {
        let id: String, artistID: String?, title: String, albumArtist: String?, releaseType: String?, year: Int?
        let titleKey: String, artistKey: String, coverHash: String?, createdAt: String?
        enum CodingKeys: String, CodingKey {
            case id, artistID = "artist_id", title, albumArtist = "album_artist", releaseType = "release_type", year
            case titleKey = "title_key", artistKey = "artist_key", coverHash = "cover_hash", createdAt = "created_at"
        }
    }
    public struct Track: Decodable, Sendable {
        let id: String, releaseID: String?, artistID: String?, title: String
        /// Missing when the album artist is the only one; empty when none is known.
        let artists: [String]?
        let album: String?, albumArtist: String?, discNumber: Int?, trackNumber: Int?, durationMs: Int?, year: Int?
        let lyricsState: String?, codec: String?
        let titleKey: String, albumKey: String?, artistKey: String?, createdAt: String?
        enum CodingKeys: String, CodingKey {
            case id, releaseID = "release_id", artistID = "artist_id", title, artists, album, albumArtist = "album_artist"
            case discNumber = "disc_number", trackNumber = "track_number", durationMs = "duration_ms", year
            case lyricsState = "lyrics_state", codec, titleKey = "title_key", albumKey = "album_key", artistKey = "artist_key"
            case createdAt = "created_at"
        }
    }
    public struct Deleted: Decodable, Sendable { let artists: [String]?, releases: [String]?, tracks: [String]? }

    public let artists: [Artist], releases: [Release], tracks: [Track], deleted: Deleted?
    /// Where the next request goes on.
    public let cursor: String
    public let hasMore: Bool
    /// The page belongs to a complete copy, not to the changes after it.
    public let full: Bool

    public var rowCount: Int { artists.count + releases.count + tracks.count }
    var isEmpty: Bool { rowCount == 0 && deleted.map { ($0.artists ?? []).isEmpty && ($0.releases ?? []).isEmpty && ($0.tracks ?? []).isEmpty } ?? true }

    private enum Outer: String, CodingKey { case data, meta }
    private enum Data: String, CodingKey { case artists, releases, tracks, deleted }
    private enum Meta: String, CodingKey { case cursor, hasMore = "has_more", full }
    public init(from decoder: any Decoder) throws {
        let outer = try decoder.container(keyedBy: Outer.self)
        let data = try outer.nestedContainer(keyedBy: Data.self, forKey: .data)
        artists = try data.decodeIfPresent([Artist].self, forKey: .artists) ?? []
        releases = try data.decodeIfPresent([Release].self, forKey: .releases) ?? []
        tracks = try data.decodeIfPresent([Track].self, forKey: .tracks) ?? []
        deleted = try data.decodeIfPresent(Deleted.self, forKey: .deleted)
        // A page without them cannot be continued, so it must not be stored.
        let meta = try outer.nestedContainer(keyedBy: Meta.self, forKey: .meta)
        cursor = try meta.decode(String.self, forKey: .cursor)
        hasMore = try meta.decode(Bool.self, forKey: .hasMore)
        full = try meta.decodeIfPresent(Bool.self, forKey: .full) ?? false
    }
}

/// "2026-12-16T21:00:34.123456Z" as microseconds since 1970. The server leaves
/// out trailing zeros, so the text itself does not sort; `Date` would round.
enum LibraryTime {
    static func microseconds(_ text: String?) -> Int64 {
        guard let text else { return 0 }
        let bytes = Array(text.utf8)
        guard bytes.count >= 20, bytes.last == UInt8(ascii: "Z") else { return 0 }
        func number(_ range: Range<Int>) -> Int64? {
            var value: Int64 = 0
            for byte in bytes[range] {
                guard byte >= 48, byte <= 57 else { return nil }
                value = value * 10 + Int64(byte - 48)
            }
            return value
        }
        guard let year = number(0..<4), let month = number(5..<7), let day = number(8..<10),
              let hour = number(11..<13), let minute = number(14..<16), let second = number(17..<19),
              (1...12).contains(month) else { return 0 }
        var fraction: Int64 = 0
        if bytes[19] == UInt8(ascii: ".") {
            let digits = bytes[20..<(bytes.count - 1)].prefix(6)
            guard let value = number(digits.startIndex..<digits.endIndex) else { return 0 }
            fraction = value
            for _ in digits.count..<6 { fraction *= 10 }
        }
        // Days since 1970 in the Gregorian calendar, with years that begin in March.
        let shifted = month <= 2 ? year - 1 : year
        let era = shifted / 400, yearOfEra = shifted - era * 400
        let dayOfYear = (153 * (month + (month > 2 ? -3 : 9)) + 2) / 5 + day - 1
        let days = era * 146_097 + yearOfEra * 365 + yearOfEra / 4 - yearOfEra / 100 + dayOfYear - 719_468
        return (((days * 24 + hour) * 60 + minute) * 60 + second) * 1_000_000 + fraction
    }
}
