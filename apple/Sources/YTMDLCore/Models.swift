import Foundation

public struct Envelope<T: Decodable & Sendable>: Decodable, Sendable {
    public let data: T
    public let meta: ListMeta?
}
public struct ListMeta: Decodable, Sendable { public let total: Int? }
public struct User: Codable, Sendable {
    public let id: String
    public let username: String
    public let displayName: String
    public let role: String
}
public struct AuthStatus: Decodable, Sendable {
    public let authenticated: Bool
    public let setupRequired: Bool
    public let user: User?
}
public struct Artist: Decodable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let genres: [String]?
    public let trackCount: Int?
    /// Albums with titles in the library; nil from older servers.
    public let releaseCount: Int?
    /// Changes with the picture; nil while the server does not know it.
    public let coverHash: String?
    public init(id: String, name: String, genres: [String]? = nil, trackCount: Int? = nil, releaseCount: Int? = nil, coverHash: String? = nil) {
        self.coverHash = coverHash
        self.id = id; self.name = name; self.genres = genres; self.trackCount = trackCount; self.releaseCount = releaseCount
    }
}
extension Artist {
    private enum CodingKeys: String, CodingKey { case id, name, genres, trackCount, releaseCount, coverHash }
    // Genres and counts are display details: an artist without genres (the
    // server leaves the key out) or an odd count must not drop the whole page.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = (try? c.decodeIfPresent(String.self, forKey: .name)) ?? ""
        genres = (try? c.decodeIfPresent([String].self, forKey: .genres)) ?? nil
        trackCount = (try? c.decodeIfPresent(Int.self, forKey: .trackCount)) ?? nil
        releaseCount = (try? c.decodeIfPresent(Int.self, forKey: .releaseCount)) ?? nil
        coverHash = (try? c.decodeIfPresent(String.self, forKey: .coverHash)) ?? nil
    }
}
public struct Release: Decodable, Identifiable, Sendable {
    public let id: String
    public let title: String
    public let artists: [String]
    public let year: Int
    public let trackCountInLibrary: Int?
    /// "album", "single", "ep", "live", "compilation" or "remix"; nil when unknown.
    public let releaseType: String?
    public let albumArtist: String?
    /// Changes with the cover; nil while the server does not know it.
    public let coverHash: String?
    public init(id: String, title: String, artists: [String], year: Int = 0, trackCountInLibrary: Int? = nil,
                releaseType: String? = nil, albumArtist: String? = nil, coverHash: String? = nil) {
        self.coverHash = coverHash
        self.id = id; self.title = title; self.artists = artists; self.year = year
        self.trackCountInLibrary = trackCountInLibrary; self.releaseType = releaseType; self.albumArtist = albumArtist
    }
}
extension Release {
    private enum CodingKeys: String, CodingKey { case id, title, artists, year, trackCountInLibrary, releaseType, albumArtist, coverHash }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        artists = (try? c.decodeIfPresent([String].self, forKey: .artists)) ?? []
        // A release without a known year is 0 on the server; null or a missing
        // key reads the same, so one such album cannot empty the library page.
        year = (try? c.decodeIfPresent(Int.self, forKey: .year)) ?? 0
        trackCountInLibrary = (try? c.decodeIfPresent(Int.self, forKey: .trackCountInLibrary)) ?? nil
        let type = (try? c.decodeIfPresent(String.self, forKey: .releaseType)) ?? nil
        releaseType = type?.isEmpty == false ? type : nil
        let albumArtist = (try? c.decodeIfPresent(String.self, forKey: .albumArtist)) ?? nil
        self.albumArtist = albumArtist?.isEmpty == false ? albumArtist : nil
        coverHash = (try? c.decodeIfPresent(String.self, forKey: .coverHash)) ?? nil
    }
}
public struct Track: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let artists: [String]
    public let album: String
    public let durationMs: Int
    public let codec: String?
    /// Optional library details; only sorting uses them. Older saved queues lack both.
    public let albumArtist: String?
    public let trackNumber: Int?
    /// The disc of a multi-disc album; nil or 1 for most tracks.
    public let discNumber: Int?
    /// The library's artist and album of the title (`artist_id`, `release_id`);
    /// nil from older servers and in queues saved by older app versions.
    public let artistId: String?
    public let releaseId: String?
    /// The `cover_hash` of the album; nil while the server does not know it.
    public let coverHash: String?
    public var artistText: String { artists.joined(separator: " · ") }
    public var duration: Double { Double(durationMs) / 1000 }
    public init(id: String, title: String, artists: [String], album: String, durationMs: Int, codec: String? = nil,
                albumArtist: String? = nil, trackNumber: Int? = nil, discNumber: Int? = nil,
                artistId: String? = nil, releaseId: String? = nil, coverHash: String? = nil) {
        self.coverHash = coverHash
        self.id = id; self.title = title; self.artists = artists
        self.album = album; self.durationMs = durationMs; self.codec = codec
        self.albumArtist = albumArtist; self.trackNumber = trackNumber; self.discNumber = discNumber
        self.artistId = artistId?.isEmpty == false ? artistId : nil
        self.releaseId = releaseId?.isEmpty == false ? releaseId : nil
    }
    enum CodingKeys: String, CodingKey { case id, title, artists, album, durationMs, codec, albumArtist, trackNumber, discNumber, artistId, releaseId, coverHash }
    // The server serializes a track without artist tags as `"artists": null`.
    // One such row must not make a whole page of tracks undecodable.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        artists = try c.decodeIfPresent([String].self, forKey: .artists) ?? []
        album = try c.decodeIfPresent(String.self, forKey: .album) ?? ""
        durationMs = try c.decode(Int.self, forKey: .durationMs)
        codec = try c.decodeIfPresent(String.self, forKey: .codec)
        // Details only used for sorting: a value the app cannot read never drops the track.
        albumArtist = (try? c.decodeIfPresent(String.self, forKey: .albumArtist)) ?? nil
        trackNumber = (try? c.decodeIfPresent(Int.self, forKey: .trackNumber)) ?? nil
        discNumber = (try? c.decodeIfPresent(Int.self, forKey: .discNumber)) ?? nil
        let artistId = (try? c.decodeIfPresent(String.self, forKey: .artistId)) ?? nil
        self.artistId = artistId?.isEmpty == false ? artistId : nil
        let releaseId = (try? c.decodeIfPresent(String.self, forKey: .releaseId)) ?? nil
        self.releaseId = releaseId?.isEmpty == false ? releaseId : nil
        coverHash = (try? c.decodeIfPresent(String.self, forKey: .coverHash)) ?? nil
    }
    /// Without the hash of the cover: in a saved queue it would outlive the cover.
    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id); try c.encode(title, forKey: .title); try c.encode(artists, forKey: .artists)
        try c.encode(album, forKey: .album); try c.encode(durationMs, forKey: .durationMs)
        try c.encodeIfPresent(codec, forKey: .codec); try c.encodeIfPresent(albumArtist, forKey: .albumArtist)
        try c.encodeIfPresent(trackNumber, forKey: .trackNumber); try c.encodeIfPresent(discNumber, forKey: .discNumber)
        try c.encodeIfPresent(artistId, forKey: .artistId); try c.encodeIfPresent(releaseId, forKey: .releaseId)
    }
    /// A track inside a newer answer (statistics, lyrics hits, stations):
    /// read like any track, but a missing duration or title never drops the
    /// row; only the id is required.
    public static func lenient(from decoder: any Decoder) throws -> Track {
        if let track = try? Track(from: decoder) { return track }
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let id = try c.decode(String.self, forKey: .id)
        let title = (try? c.decodeIfPresent(String.self, forKey: .title)) ?? nil
        let artists = (try? c.decodeIfPresent([String].self, forKey: .artists)) ?? nil
        let album = (try? c.decodeIfPresent(String.self, forKey: .album)) ?? nil
        let duration = (try? c.decodeIfPresent(Int.self, forKey: .durationMs)) ?? nil
        let artistId = (try? c.decodeIfPresent(String.self, forKey: .artistId)) ?? nil
        let releaseId = (try? c.decodeIfPresent(String.self, forKey: .releaseId)) ?? nil
        return Track(id: id, title: title ?? "", artists: artists ?? [], album: album ?? "", durationMs: duration ?? 0,
                     artistId: artistId, releaseId: releaseId)
    }
}
/// One element of a track list that is read with `Track.lenient`.
struct LenientTrack: Decodable, Sendable {
    let track: Track
    init(from decoder: any Decoder) throws { track = try Track.lenient(from: decoder) }
}
public struct SmartPlaylistRules: Codable, Equatable, Sendable {
    public var genre: String?
    public var artistId: String?
    public var favorites: Bool
    public var addedDays: Int
    public var sort: String
    public var limit: Int
    public init(genre: String? = nil, artistId: String? = nil, favorites: Bool = false,
                addedDays: Int = 0, sort: String = "recent", limit: Int = 50) {
        self.genre = genre; self.artistId = artistId; self.favorites = favorites
        self.addedDays = addedDays; self.sort = sort; self.limit = limit
    }
    enum CodingKeys: String, CodingKey { case genre, artistId, favorites, addedDays, sort, limit }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        genre = try c.decodeIfPresent(String.self, forKey: .genre)
        artistId = try c.decodeIfPresent(String.self, forKey: .artistId)
        favorites = try c.decodeIfPresent(Bool.self, forKey: .favorites) ?? false
        addedDays = try c.decodeIfPresent(Int.self, forKey: .addedDays) ?? 0
        // Rules saved by an older server can lack sort or limit; the server
        // then resolves them with its defaults, so the app shows those.
        let storedSort = (try? c.decodeIfPresent(String.self, forKey: .sort)) ?? nil
        sort = storedSort.flatMap { $0.isEmpty ? nil : $0 } ?? "recent"
        let storedLimit = (try? c.decodeIfPresent(Int.self, forKey: .limit)) ?? nil
        limit = storedLimit.flatMap { $0 > 0 ? $0 : nil } ?? 50
    }
}
public struct Playlist: Decodable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let trackCount: Int
    public let durationMs: Int
    public let description: String?
    public let smartRules: SmartPlaylistRules?
    public init(id: String, name: String, trackCount: Int, durationMs: Int,
                description: String? = nil, smartRules: SmartPlaylistRules? = nil) {
        self.id = id; self.name = name; self.trackCount = trackCount; self.durationMs = durationMs
        self.description = description; self.smartRules = smartRules
    }
    private enum CodingKeys: String, CodingKey { case id, name, trackCount, durationMs, description, smartRules }
    // Counts and description are display details: a playlist without them
    // (empty, or from an older server) still lists with zero and no text.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = (try? c.decodeIfPresent(String.self, forKey: .name)) ?? ""
        trackCount = (try? c.decodeIfPresent(Int.self, forKey: .trackCount)) ?? 0
        durationMs = (try? c.decodeIfPresent(Int.self, forKey: .durationMs)) ?? 0
        description = (try? c.decodeIfPresent(String.self, forKey: .description)) ?? nil
        smartRules = try c.decodeIfPresent(SmartPlaylistRules.self, forKey: .smartRules)
    }
}
public struct PlaylistDetail: Decodable, Sendable {
    public let tracks: [Track]
    public let id: String?
    public let name: String?
    public let description: String?
    public let smartRules: SmartPlaylistRules?
    public func playlist(fallback: Playlist) -> Playlist {
        Playlist(id: id ?? fallback.id, name: name ?? fallback.name, trackCount: tracks.count,
                 durationMs: tracks.reduce(0) { $0 + $1.durationMs }, description: description ?? fallback.description,
                 smartRules: id == nil ? fallback.smartRules : smartRules)
    }
}
public struct SearchResults: Decodable, Sendable {
    public let artists: [Artist]
    public let releases: [Release]
    public let tracks: [Track]
    /// Hits in stored lyrics (server 1.11, `search.lyrics`); empty from older servers.
    public let lyrics: [LyricsHit]
    /// Groups with further hits; nil from servers without `search.more`.
    public let hasMore: More?
    public struct More: Decodable, Equatable, Sendable {
        public let artists: Bool, releases: Bool, tracks: Bool
        public init(artists: Bool, releases: Bool, tracks: Bool) { self.artists = artists; self.releases = releases; self.tracks = tracks }
    }
    public init(artists: [Artist], releases: [Release], tracks: [Track], lyrics: [LyricsHit] = [], hasMore: More? = nil) {
        self.artists = artists; self.releases = releases; self.tracks = tracks; self.lyrics = lyrics; self.hasMore = hasMore
    }
    /// No name contains the text. It may still be in lyrics.
    public var namesNothing: Bool { artists.isEmpty && releases.isEmpty && tracks.isEmpty }
    /// Hits of the copy on the device, completed by what only the server knows:
    /// lyrics, and where the copy has nothing at all, whatever the server found,
    /// such as a track by its ISRC. Other groups stay as they are: the two
    /// do not look for short texts in the same way.
    public func completed(by server: SearchResults) -> SearchResults {
        namesNothing ? server : SearchResults(artists: artists, releases: releases, tracks: tracks, lyrics: server.lyrics, hasMore: hasMore)
    }
    /// The same hits with lyrics found for a shorter text, as far as they also
    /// contain the longer one: they stay on screen until the server has answered.
    public func keeping(_ earlier: [LyricsHit], for text: String) -> SearchResults {
        let folded = LibraryText.fold(text)
        return SearchResults(artists: artists, releases: releases, tracks: tracks,
                             lyrics: folded.isEmpty ? [] : earlier.filter { LibraryText.fold($0.snippet).contains(folded) }, hasMore: hasMore)
    }
    enum CodingKeys: String, CodingKey { case artists, releases, tracks, lyrics, hasMore }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        // Go writes an empty group as null.
        artists = try c.decodeIfPresent([Artist].self, forKey: .artists) ?? []
        releases = try c.decodeIfPresent([Release].self, forKey: .releases) ?? []
        tracks = try c.decodeIfPresent([Track].self, forKey: .tracks) ?? []
        // Optional and new: an unreadable lyrics group only hides those hits.
        let lyrics = (try? c.decodeIfPresent([LyricsHit].self, forKey: .lyrics)) ?? nil
        self.lyrics = lyrics ?? []
        hasMore = (try? c.decodeIfPresent(More.self, forKey: .hasMore)) ?? nil
    }
}
public struct Lyrics: Decodable, Sendable { public let state: String; public let content: String? }
public struct DeviceStart: Decodable, Sendable {
    public let deviceCode: String
    public let userCode: String
    public let expiresIn: Int
    public let interval: Int
}
public struct DevicePoll: Decodable, Sendable { public let status: String }
public struct DevicePreview: Decodable, Sendable { public let deviceName: String; public let expiresAt: String }

public enum PlayerError: LocalizedError, Equatable {
    case invalidServer, insecureServer, insecureConsent, invalidID, badResponse
    case csrfUnavailable, secureCookieRequiresHTTPS, invalidCredentials, responseTooLarge
    case server(status: Int, code: String, message: String)
    public var errorDescription: String? {
        switch self {
        case .invalidServer: "Bitte eine Server-Adresse ohne Zugangsdaten, Pfad oder Suchparameter eingeben."
        case .insecureServer: "Bitte eine HTTPS-Adresse verwenden. HTTP ist nur im Entwicklungsbuild für lokale Adressen möglich."
        case .insecureConsent: "Für diesen lokalen HTTP-Test bitte die unverschlüsselte Verbindung ausdrücklich erlauben."
        case .invalidID: "Dieser Bibliothekseintrag hat keine gültige ID."
        case .badResponse: "Die Antwort des Servers ist ungültig. Bitte Server-Adresse und Server-Version prüfen."
        case .csrfUnavailable: "Das Sicherheitscookie für die Anmeldung fehlt. Bitte den Server erneut verbinden und die Anmeldung wiederholen."
        case .secureCookieRequiresHTTPS: "Der Server verlangt eine verschlüsselte Anmeldung. Bitte seine HTTPS-Adresse verwenden."
        case .invalidCredentials: "Benutzername oder Passwort ist falsch. Bitte die Eingaben prüfen."
        case .responseTooLarge: "Die Server-Antwort ist zu groß für die App. Bitte Server-Version und Seitengröße prüfen."
        case let .server(status, code, message):
            status == 401 ? "Deine Sitzung ist abgelaufen. Bitte erneut anmelden." : "\(message) (\(code))"
        }
    }
}

/// Why a connection to the server failed, told apart by the transport error,
/// so the app says what is actually wrong: no network, a wrong address, a
/// server that does not answer, a certificate this device does not trust, or
/// an answer that is not from a compatible YTMDL server. Nil for every other
/// error. The app never overrides certificate trust; it only explains it.
public enum ConnectionProblem: Equatable, Sendable {
    case offline, hostNotFound, unreachable, certificateUntrusted, certificateExpired, secureTransportRequired, incompatible
    public init?(_ error: any Error) {
        if error is DecodingError { self = .incompatible; return }
        guard let transport = error as? URLError else { return nil }
        switch transport.code {
        case .notConnectedToInternet, .dataNotAllowed, .internationalRoamingOff: self = .offline
        case .cannotFindHost, .dnsLookupFailed: self = .hostNotFound
        case .cannotConnectToHost, .timedOut, .networkConnectionLost, .resourceUnavailable: self = .unreachable
        case .serverCertificateUntrusted, .serverCertificateHasUnknownRoot, .secureConnectionFailed,
             .clientCertificateRejected, .clientCertificateRequired: self = .certificateUntrusted
        case .serverCertificateHasBadDate, .serverCertificateNotYetValid: self = .certificateExpired
        case .appTransportSecurityRequiresSecureConnection: self = .secureTransportRequired
        case .badServerResponse, .cannotParseResponse, .cannotDecodeContentData, .cannotDecodeRawData, .zeroByteResource: self = .incompatible
        default: return nil
        }
    }
    public var message: String {
        switch self {
        case .offline:
            "Dieses Gerät ist nicht mit dem Netzwerk verbunden. Bitte WLAN oder Ethernet prüfen."
        case .hostNotFound:
            "Unter dieser Adresse wurde kein Server gefunden. Bitte die Server-Adresse prüfen."
        case .unreachable:
            "Der Server antwortet nicht. Bitte prüfen, ob er läuft und von diesem Gerät aus im Netzwerk erreichbar ist."
        case .certificateUntrusted:
            "Dieses Gerät vertraut dem Zertifikat des Servers nicht. Nutzt dein Server eine eigene Zertifizierungsstelle, muss deren Root-Zertifikat auf diesem Gerät installiert und unter Einstellungen › Allgemein › Info › Zertifikatsvertrauenseinstellungen als vertrauenswürdig aktiviert sein."
        case .certificateExpired:
            "Das Zertifikat des Servers ist abgelaufen oder noch nicht gültig. Bitte das Zertifikat erneuern und Datum und Uhrzeit dieses Geräts prüfen."
        case .secureTransportRequired:
            "Dieses Gerät verlangt eine verschlüsselte Verbindung. Bitte die HTTPS-Adresse des Servers verwenden."
        case .incompatible:
            "Die Antwort des Servers passt nicht zur App. Bitte prüfen, ob die Adresse auf deinen YTMDL-Server zeigt und seine Version aktuell ist."
        }
    }
}

public struct ServerAddress: Equatable, Sendable {
    public let url: URL
    public var isSecure: Bool { url.scheme == "https" }
    public init(_ text: String, allowLocalHTTP: Bool = false) throws {
        guard let components = URLComponents(string: text.trimmingCharacters(in: .whitespacesAndNewlines)),
              let host = components.host, !host.isEmpty, components.user == nil, components.password == nil,
              components.query == nil, components.fragment == nil,
              components.path.isEmpty || components.path == "/",
              components.scheme == "https" || components.scheme == "http", let url = components.url,
              components.port == nil || (1...65535).contains(components.port!) else { throw PlayerError.invalidServer }
        if components.scheme == "http" {
            guard allowLocalHTTP, Self.isLocalHost(host) else { throw PlayerError.insecureServer }
        }
        self.url = url
    }
    public static func isLocalHost(_ host: String) -> Bool {
        let host = host.lowercased()
        if host == "localhost" || host == "[::1]" || host == "::1" { return true }
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4, parts.allSatisfy({ !$0.isEmpty && $0.allSatisfy({ $0 >= "0" && $0 <= "9" }) && ($0.count == 1 || !$0.hasPrefix("0")) }) else { return false }
        let octets = parts.compactMap { Int($0) }
        guard octets.count == 4, octets.allSatisfy({ (0...255).contains($0) }) else { return false }
        return octets[0] == 10 || octets[0] == 127 || (octets[0] == 192 && octets[1] == 168) || (octets[0] == 172 && (16...31).contains(octets[1]))
    }
    public func endpoint(_ path: String, query: [URLQueryItem] = []) throws -> URL {
        guard path.hasPrefix("/"), !path.contains(".."), !path.contains("?"), !path.contains("#"), !path.contains("%"), !path.contains("\\") else { throw PlayerError.invalidID }
        var components = URLComponents(url: url, resolvingAgainstBaseURL: false)!
        components.path = "/api/v1" + path
        components.queryItems = query.isEmpty ? nil : query
        guard let result = components.url else { throw PlayerError.invalidID }
        return result
    }
    public func itemPath(_ kind: String, id: String, suffix: String = "") throws -> String {
        guard !id.isEmpty, id.count <= 200, id.unicodeScalars.allSatisfy({ CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "_-" )).contains($0) }) else { throw PlayerError.invalidID }
        return "/library/\(kind)/\(id)\(suffix)"
    }
}

/// The bounded play queue. Each entry carries its origin (see `QueueOrigin`);
/// the upcoming part is kept in three runs like the web player: first what the
/// user queued, then the rest of the started context, then autoplay tracks.
public struct PlaybackQueue: Equatable, Sendable {
    public static let limit = 500
    /// How many tracks may be left before autoplay looks for similar ones.
    public static let autoplayLookahead = 2
    /// How many similar tracks autoplay appends at a time (web: `AUTOPLAY_BATCH`).
    /// A small batch keeps the queue readable; the next one follows when the
    /// lookahead is reached again. A radio the user starts keeps its full list.
    public static let autoplayBatch = 12
    public private(set) var tracks: [Track] = []
    public private(set) var origins: [QueueOrigin] = []
    /// What the context entries were started from; nil when unknown.
    public private(set) var context: QueueContext?
    public private(set) var index: Int = 0
    /// Shuffle is on: the upcoming entries of the started context were
    /// shuffled and `unshuffledOrder` keeps their order to return to.
    public private(set) var isShuffled = false
    private var unshuffledOrder: [String] = []
    public var current: Track? { tracks.indices.contains(index) ? tracks[index] : nil }
    /// Tracks after the current one.
    public var remaining: Int { max(0, tracks.count - 1 - index) }
    public init() {}
    public func origin(at position: Int) -> QueueOrigin { origins.indices.contains(position) ? origins[position] : .context }
    /// One origin per track, as saved with the queue for the next launch.
    public var entryOrigins: [QueueOrigin] { tracks.indices.map { origin(at: $0) } }
    public func section(at position: Int) -> QueueSection {
        if position < index { return .played }
        if position == index { return .current }
        switch origin(at: position) { case .user: return .user; case .context: return .context; case .autoplay: return .autoplay }
    }
    /// Autoplay seeds with the last track the user chose (context or queued).
    public var autoplaySeed: Track? {
        tracks.indices.reversed().first { origin(at: $0) != .autoplay }.map { tracks[$0] } ?? tracks.last
    }
    /// Replaces the queue. `origins` restores a saved queue's sections; it is
    /// used only when it has one entry per track, otherwise all are context.
    public mutating func replace(_ tracks: [Track], start: Int = 0, context: QueueContext? = nil, origins: [QueueOrigin]? = nil) {
        let selected = tracks.indices.contains(start) ? start : 0
        // Large artist/favorites lists must still play the selected track.
        // Begin a new bounded window when selection falls beyond the first 500.
        let lowerBound = selected >= Self.limit ? selected : 0
        self.tracks = Array(tracks.dropFirst(lowerBound).prefix(Self.limit))
        if let origins, origins.count == tracks.count {
            self.origins = Array(origins.dropFirst(lowerBound).prefix(Self.limit))
        } else {
            self.origins = Array(repeating: .context, count: self.tracks.count)
        }
        self.context = self.tracks.isEmpty ? nil : context
        index = selected - lowerBound
        isShuffled = false; unshuffledOrder = []
    }
    /// Where "Zur Warteschlange" inserts: after the user entries that directly
    /// follow the current track, so queued tracks play before the rest of the
    /// album or playlist, in the order they were queued.
    public var userInsertIndex: Int {
        var position = min(tracks.count, index + 1)
        while position < tracks.count && origin(at: position) == .user { position += 1 }
        return position
    }
    /// "Zur Warteschlange". On an empty queue the track becomes the current one.
    public mutating func append(_ track: Track) { append([track]) }
    @discardableResult public mutating func append(_ list: [Track]) -> Int {
        let added = Array(list.prefix(Self.limit - tracks.count))
        guard !added.isEmpty else { return 0 }
        if tracks.isEmpty { replace(added); return added.count }
        let position = userInsertIndex
        tracks.insert(contentsOf: added, at: position)
        origins.insert(contentsOf: Array(repeating: .user, count: added.count), at: position)
        return added.count
    }
    /// "Als Nächstes": directly after the current track, ahead of anything queued before.
    @discardableResult public mutating func insertNext(_ track: Track) -> Bool { insertNext([track]) > 0 }
    @discardableResult public mutating func insertNext(_ list: [Track]) -> Int {
        let added = Array(list.prefix(Self.limit - tracks.count))
        guard !added.isEmpty else { return 0 }
        if tracks.isEmpty { replace(added); return added.count }
        tracks.insert(contentsOf: added, at: index + 1)
        origins.insert(contentsOf: Array(repeating: .user, count: added.count), at: index + 1)
        return added.count
    }
    /// Similar tracks at the end of a queue that would otherwise run out, at
    /// most `batch` at a time. Tracks already in the queue and the IDs in
    /// `exclude` (tracks played earlier in this session) are left out.
    @discardableResult public mutating func appendAutoplay(_ list: [Track], excluding exclude: [String] = [], batch: Int = PlaybackQueue.autoplayBatch) -> Int {
        guard current != nil else { return 0 }
        alignOrigins()
        var known = Set(tracks.map(\.id)).union(exclude)
        let room = max(0, min(batch, Self.limit - tracks.count))
        let added = Array(list.filter { known.insert($0.id).inserted }.prefix(room))
        tracks += added; origins += Array(repeating: .autoplay, count: added.count)
        return added.count
    }
    /// Address queue occurrences by position, so duplicate IDs remain independent.
    @discardableResult public mutating func remove(at position: Int) -> Bool {
        guard tracks.indices.contains(position), position != index else { return false }
        alignOrigins()
        tracks.remove(at: position); origins.remove(at: position)
        if position < index { index -= 1 }
        return true
    }
    @discardableResult public mutating func playNext(at position: Int) -> Bool {
        guard position > index + 1, tracks.indices.contains(position) else { return false }
        alignOrigins()
        tracks.insert(tracks.remove(at: position), at: index + 1)
        origins.remove(at: position); origins.insert(.user, at: index + 1)
        return true
    }
    /// Move an occurrence while preserving the currently playing occurrence,
    /// including when another queue entry has the same track ID. An entry
    /// dropped into the upcoming part takes the origin of the entry it now
    /// follows; directly after the current track that is "Als Nächstes".
    @discardableResult public mutating func move(from source: Int, to destination: Int) -> Bool {
        guard tracks.indices.contains(source), tracks.indices.contains(destination), source != destination else { return false }
        alignOrigins()
        let movedCurrent = source == index
        tracks.insert(tracks.remove(at: source), at: destination)
        origins.insert(origins.remove(at: source), at: destination)
        if movedCurrent { index = destination }
        else if source < index && destination >= index { index -= 1 }
        else if source > index && destination <= index { index += 1 }
        if !movedCurrent, destination > index {
            origins[destination] = destination - 1 == index ? .user : origins[destination - 1]
        }
        return true
    }
    /// Entries after the current one. Only these are edited from the Apple TV
    /// queue: the playing entry and those already played stay where they are.
    public func isUpcoming(_ position: Int) -> Bool { position > index && position < tracks.count }
    public func canMoveUp(_ position: Int) -> Bool { isUpcoming(position) && position - 1 > index }
    public func canMoveDown(_ position: Int) -> Bool { isUpcoming(position) && position + 1 < tracks.count }
    public func canPlayNext(_ position: Int) -> Bool { isUpcoming(position) && position > index + 1 }
    /// The row to keep focused after `position` was removed: the entry that
    /// moved up into its place, else the one before it.
    public func focusAfterRemoving(_ position: Int) -> Int? {
        tracks.isEmpty ? nil : min(max(0, position), tracks.count - 1)
    }
    @discardableResult public mutating func clearUpcoming() -> Bool {
        guard index + 1 < tracks.count else { return false }
        alignOrigins()
        tracks.removeSubrange((index + 1)...); origins.removeSubrange((index + 1)...)
        return true
    }
    /// Whether the started context was chosen by the server for the listener
    /// (a mix or a radio) rather than by the listener (an album, a playlist …).
    public var playsSuggestions: Bool { ["mix", "radio"].contains(context?.kind ?? "") }
    /// "Weniger davon" and the exclusions of artists and genres: removes the
    /// upcoming entries that `matches` from what was suggested, that is the
    /// similar titles autoplay appended and, in a mix or radio, the rest of
    /// the started context. Titles the listener queued, the current one and
    /// those already played stay. Returns how many entries were removed.
    @discardableResult public mutating func removeUpcomingSuggestions(where matches: (Track) -> Bool) -> Int {
        guard index + 1 < tracks.count else { return 0 }
        alignOrigins()
        let suggestions = playsSuggestions
        var removed = 0
        for position in stride(from: tracks.count - 1, to: index, by: -1) {
            let origin = origins[position]
            guard origin == .autoplay || (origin == .context && suggestions), matches(tracks[position]) else { continue }
            tracks.remove(at: position); origins.remove(at: position)
            removed += 1
        }
        if removed > 0, isShuffled {
            let kept = Set(tracks.map(\.id))
            unshuffledOrder = unshuffledOrder.filter { kept.contains($0) }
        }
        return removed
    }
    public mutating func next(repeatAll: Bool) -> Bool {
        if index + 1 < tracks.count { index += 1; return true }
        if repeatAll && !tracks.isEmpty { index = 0; return true }
        return false
    }
    public mutating func previous() { index = max(0, index - 1) }
    public mutating func select(_ index: Int) { if tracks.indices.contains(index) { self.index = index } }
    /// Shuffles only the upcoming tracks of the started context, like the web
    /// player: queued tracks stay next in their order, autoplay stays at the end.
    public mutating func shuffleUpcoming() {
        guard index + 1 < tracks.count else { return }
        alignOrigins()
        let upcoming = (index + 1..<tracks.count).map { (tracks[$0], origins[$0]) }
        let ordered = [QueueOrigin.user, .context, .autoplay].flatMap { origin -> [(Track, QueueOrigin)] in
            let group = upcoming.filter { $0.1 == origin }
            return origin == .context ? group.shuffled() : group
        }
        tracks.replaceSubrange((index + 1)..., with: ordered.map { $0.0 })
        origins.replaceSubrange((index + 1)..., with: ordered.map { $0.1 })
    }
    /// Shuffle as a mode ("Zufall" in the iPhone player and queue). On: the
    /// upcoming context entries are shuffled like `shuffleUpcoming` and their
    /// order before is kept. Off: those entries go back to that order, in the
    /// places context entries hold now; entries the order does not know (added
    /// since) follow them in their current order. Queued and autoplay entries
    /// keep their places either way. A new queue starts with shuffle off.
    public mutating func setShuffle(_ enabled: Bool) {
        guard enabled != isShuffled else { return }
        if enabled {
            unshuffledOrder = upcomingContextPositions.map { tracks[$0].id }
            isShuffled = true
            shuffleUpcoming()
        } else {
            restoreContextOrder()
            isShuffled = false; unshuffledOrder = []
        }
    }
    private var upcomingContextPositions: [Int] {
        guard index + 1 < tracks.count else { return [] }
        return (index + 1..<tracks.count).filter { origin(at: $0) == .context }
    }
    private mutating func restoreContextOrder() {
        alignOrigins()
        let positions = upcomingContextPositions
        guard positions.count > 1 else { return }
        // Duplicate IDs take the earliest free rank, so each occurrence keeps one place.
        var ranks: [String: [Int]] = [:]
        for (rank, id) in unshuffledOrder.enumerated() { ranks[id, default: []].append(rank) }
        var keyed: [(rank: Int, offset: Int, track: Track)] = []
        for (offset, position) in positions.enumerated() {
            let track = tracks[position]
            if var free = ranks[track.id], !free.isEmpty {
                keyed.append((free.removeFirst(), offset, track)); ranks[track.id] = free
            } else {
                keyed.append((Int.max, offset, track))
            }
        }
        keyed.sort { $0.rank != $1.rank ? $0.rank < $1.rank : $0.offset < $1.offset }
        for (slot, position) in positions.enumerated() { tracks[position] = keyed[slot].track }
    }
    private mutating func alignOrigins() {
        if origins.count < tracks.count { origins += Array(repeating: .context, count: tracks.count - origins.count) }
        else if origins.count > tracks.count { origins.removeLast(origins.count - tracks.count) }
    }
}

/// What clearing the queue removed, so "Rückgängig" can bring it back with
/// each entry's origin and the started context (web: `RESTORE_QUEUE`).
public struct QueueClearUndo: Equatable, Sendable {
    /// The queue before it was cleared.
    public let before: PlaybackQueue
    /// The queue right after it was cleared.
    public let after: PlaybackQueue
    public init(before: PlaybackQueue, after: PlaybackQueue) { self.before = before; self.after = after }
    public var removedCount: Int { max(0, before.tracks.count - after.tracks.count) }
    /// The whole queue was cleared and playback stopped, not only the upcoming part.
    public var clearedAll: Bool { after.current == nil }
    /// The queue to go back to, or nil once the queue changed since it was
    /// cleared. Similar tracks that autoplay appended in the meantime do not
    /// count as a change: they are dropped, the removed entries return instead.
    public func restore(from queue: PlaybackQueue) -> PlaybackQueue? {
        let kept = after.tracks.count
        guard removedCount > 0, queue.index == after.index, queue.context == after.context,
              queue.tracks.count >= kept,
              Array(queue.tracks.prefix(kept)) == after.tracks,
              Array(queue.entryOrigins.prefix(kept)) == after.entryOrigins,
              queue.entryOrigins.dropFirst(kept).allSatisfy({ $0 == .autoplay }) else { return nil }
        return before
    }
}
