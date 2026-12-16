import Foundation
import Observation
import YTMDLCore

// Lists of the whole library: their length and letters are known at once,
// and a row is read when it comes on screen. The rows come from the copy on
// this device or, without one, in windows from the server.

protocol LibraryItem: Decodable, Sendable, Identifiable where ID == String {
    nonisolated static func read(_ reader: LibraryReader, _ rows: ArraySlice<Int64>) throws -> [Int64: Self]
}
extension Artist: LibraryItem {
    nonisolated static func read(_ reader: LibraryReader, _ rows: ArraySlice<Int64>) throws -> [Int64: Artist] { try reader.artists(rows) }
}
extension Release: LibraryItem {
    nonisolated static func read(_ reader: LibraryReader, _ rows: ArraySlice<Int64>) throws -> [Int64: Release] { try reader.releases(rows) }
}
extension Track: LibraryItem {
    nonisolated static func read(_ reader: LibraryReader, _ rows: ArraySlice<Int64>) throws -> [Int64: Track] { try reader.tracks(rows) }
}

/// Where whole lists come from. An older server has neither; the app then
/// loads pages as before.
enum LibrarySource {
    /// `rows` is for the main thread, `lists` for the background.
    case copy(rows: LibraryReader, lists: LibraryReader, revision: Int)
    case server(APIClient)
    /// Differs when a list has to be read again.
    enum Key: Hashable { case copy(URL, Int), server(ObjectIdentifier) }
    var key: Key {
        switch self {
        case .copy(let rows, _, let revision): .copy(rows.url, revision)
        case .server(let client): .server(ObjectIdentifier(client))
        }
    }
}

extension AppModel {
    var librarySource: LibrarySource? {
        guard !offlineMode, let client else { return nil }
        if let rows = localLibrary.rows, let lists = localLibrary.lists { return .copy(rows: rows, lists: lists, revision: localLibrary.revision) }
        return serverFeatures.windows ? .server(client) : nil
    }
}

@MainActor @Observable final class LibraryList<Item: LibraryItem> {
    enum Phase: Equatable { case idle, loading, ready, failed(String) }
    private(set) var phase = Phase.idle
    private(set) var count = 0
    private(set) var letters: [LibraryLetter] = []
    /// What the rows belong to; another one begins at its top.
    private(set) var query: LibraryQuery?
    /// Grows when the rows may be others than before.
    private(set) var version = 0
    /// The last window that did not arrive, until another try.
    private(set) var windowFailure: String?
    private var windows: [Int: [Item]] = [:]

    @ObservationIgnored private var shown: LibrarySource.Key?
    @ObservationIgnored private var source: LibrarySource?
    @ObservationIgnored private var rows: [Int64] = []
    @ObservationIgnored private var index: LibraryListIndex?
    @ObservationIgnored private var read: [Int: Item] = [:]
    @ObservationIgnored private var requests: [Int: Task<Void, Never>] = [:]
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var indexRefreshed = ContinuousClock.now
    private let size = LibraryQuery.windowSize
    /// Windows that stay in memory: 6,000 rows around the last one shown.
    private static var windowLimit: Int { 60 }

    /// There is something to show.
    var filled: Bool { phase == .ready && count > 0 && item(at: 0) != nil }

    func reset() {
        generation += 1; version += 1
        requests.values.forEach { $0.cancel() }
        phase = .idle; count = 0; letters = []; query = nil; windows = [:]; windowFailure = nil
        shown = nil; source = nil; rows = []; index = nil; read = [:]; requests = [:]
    }

    /// Shows a list. Rows that are there already stay until the new ones are
    /// known; nothing happens when they are up to date.
    func show(_ query: LibraryQuery, from source: LibrarySource, reload: Bool = false, model: AppModel) async {
        if !reload, phase == .ready, self.query == query, shown == source.key { return }
        generation += 1
        let generation = generation
        if phase != .ready { phase = .loading }
        do {
            switch source {
            case .copy(_, let lists, _):
                let listing = try await Task.detached(priority: .userInitiated) { try lists.listing(query) }.value
                guard self.generation == generation else { return }
                take(query, source, count: listing.rows.count, letters: listing.letters)
                rows = listing.rows
            case .server(let client):
                async let index: LibraryListIndex = client.get(query.indexPath, query: query.queryItems)
                async let first = Self.window(0, query, nil, client)
                let (known, items) = try await (index, first)
                guard self.generation == generation, model.client === client else { return }
                take(query, source, count: known.total, letters: known.letters)
                self.index = known; windows = [0: items]; indexRefreshed = .now
            }
        } catch {
            guard self.generation == generation else { return }
            if Task.isCancelled || AppModel.isCancellation(error) { if phase == .loading { phase = .idle }; return }
            if case PlayerError.server(status: 401, _, _) = error { model.report(error); return }
            // A copy that cannot be read: the server knows the same list.
            if case .copy = source, model.serverFeatures.windows, let client = model.client {
                await show(query, from: .server(client), model: model); return
            }
            // Rows that are there stay; a list that never came says why.
            if phase == .ready && self.query == query { windowFailure = model.describe(error) } else { phase = .failed(model.describe(error)) }
        }
    }
    private func take(_ query: LibraryQuery, _ source: LibrarySource, count: Int, letters: [LibraryLetter]) {
        requests.values.forEach { $0.cancel() }
        requests = [:]; read = [:]; rows = []; index = nil; windows = [:]; windowFailure = nil
        self.query = query; self.source = source; shown = source.key
        self.count = count; self.letters = letters
        phase = .ready; version += 1
    }

    // MARK: Rows

    /// The row, or nil while it is on its way.
    func item(at row: Int) -> Item? {
        _ = version
        guard row >= 0, row < count else { return nil }
        guard case .copy(let reader, _, _) = source else {
            guard let window = windows[row / size], row % size < window.count else { return nil }
            return window[row % size]
        }
        if let known = read[row] { return known }
        guard rows.indices.contains(row), let found = try? Item.read(reader, rows[row...row])[rows[row]] else { return nil }
        if read.count >= 2_000 { read = [:] }
        read[row] = found
        return found
    }
    /// Called by every row on screen. Rows that fly by ask for nothing.
    func need(_ row: Int, model: AppModel) async {
        guard case .server(let client) = source, let query, let index, row < count else { return }
        let number = row / size
        guard windows[number] == nil, requests[number] == nil else { return }
        if count > size { try? await Task.sleep(for: .milliseconds(60)) }
        guard !Task.isCancelled, windows[number] == nil, requests[number] == nil, self.index != nil else { return }
        let generation = generation
        requests[number] = Task {
            do {
                let items = try await Self.window(number, query, index, client)
                guard self.generation == generation, !Task.isCancelled else { return }
                requests[number] = nil; windowFailure = nil
                if windows.count >= Self.windowLimit, let far = windows.keys.max(by: { abs($0 - number) < abs($1 - number) }) { windows[far] = nil }
                windows[number] = items
                // Fewer rows than the index promised: the library changed.
                if items.count < min(size, count - number * size), indexRefreshed.duration(to: .now) > .seconds(10) {
                    await show(query, from: .server(client), reload: true, model: model)
                }
            } catch {
                guard self.generation == generation, !Task.isCancelled else { return }
                requests[number] = nil
                if AppModel.isCancellation(error) { return }
                if case PlayerError.server(status: 401, _, _) = error { model.report(error) } else { windowFailure = model.describe(error) }
            }
        }
    }
    /// Asks again for the rows on screen after a failure.
    func retry() { windowFailure = nil; version += 1 }
    nonisolated private static func window(_ number: Int, _ query: LibraryQuery, _ index: LibraryListIndex?, _ client: APIClient) async throws -> [Item] {
        let size = LibraryQuery.windowSize
        let place = index?.place(of: number * size) ?? [URLQueryItem(name: "after", value: "")]
        return try await client.get(query.path, query: query.queryItems + [.init(name: "limit", value: String(size))] + place)
    }

    /// What a tap on a row plays: the list around it, as much as a queue holds.
    /// The first rows keep the beginning of the list before them.
    func stretch(around row: Int) async throws -> (items: [Item], start: Int) {
        let lower = row < PlaybackQueue.limit ? 0 : row
        let found = try await items(Array(lower..<max(lower, min(count, lower + PlaybackQueue.limit))))
        return (found.map(\.1), found.firstIndex { $0.0 == row } ?? 0)
    }
    /// Rows from everywhere in the list, in any order.
    func sample() async throws -> [Item] {
        if case .copy = source { return try await items(Array((0..<count).shuffled().prefix(PlaybackQueue.limit))).map(\.1) }
        // Whole windows: 500 single rows would be 500 requests.
        let numbers = (0..<(count + size - 1) / size).shuffled().prefix(PlaybackQueue.limit / size)
        return try await items(numbers.flatMap { Array($0 * size..<min(count, ($0 + 1) * size)) }).map(\.1).shuffled()
    }
    private func items(_ wanted: [Int]) async throws -> [(Int, Item)] {
        switch source {
        case .copy(_, let lists, _):
            let numbers = wanted.filter(rows.indices.contains).map { ($0, rows[$0]) }
            return try await Task.detached(priority: .userInitiated) {
                let found = try Item.read(lists, numbers.map(\.1)[...])
                return numbers.compactMap { row, number in found[number].map { (row, $0) } }
            }.value
        case .server(let client):
            guard let query, let index else { return [] }
            var known: [Int: [Item]] = [:]
            var missing: [Int] = []
            for number in Set(wanted.map { $0 / size }) { if let window = windows[number] { known[number] = window } else { missing.append(number) } }
            try await withThrowingTaskGroup(of: (Int, [Item]).self) { group in
                for number in missing { group.addTask { (number, try await Self.window(number, query, index, client)) } }
                for try await (number, items) in group { known[number] = items }
            }
            return wanted.compactMap { row in
                guard let window = known[row / size], row % size < window.count else { return nil }
                return (row, window[row % size])
            }
        case nil: return []
        }
    }
}
