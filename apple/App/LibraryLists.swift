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
    case server(APIClient, revision: Int)
    /// Differs when a list has to be read again.
    enum Key: Hashable { case copy(URL, Int), server(ObjectIdentifier, Int) }
    var key: Key {
        switch self {
        case .copy(let rows, _, let revision): .copy(rows.url, revision)
        case .server(let client, let revision): .server(ObjectIdentifier(client), revision)
        }
    }
}

extension AppModel {
    var librarySource: LibrarySource? {
        guard !offlineMode, let client else { return nil }
        if let rows = localLibrary.rows, let lists = localLibrary.lists { return .copy(rows: rows, lists: lists, revision: localLibrary.revision) }
        return serverFeatures.windows ? .server(client, revision: libraryRevision) : nil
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
    /// Rows from before a reload, shown until the new ones are there.
    private var stale: [Int: [Item]] = [:]

    /// What the page asked for last, also when it did not come.
    @ObservationIgnored private(set) var wanted: LibraryQuery?
    /// A page shows the list, perhaps with the text of its filter.
    @ObservationIgnored var isOpen = false
    var openText: String { isOpen ? wanted?.text ?? "" : "" }
    /// Counts the calls of `show`: only the last one may change the list.
    @ObservationIgnored private var turn = 0
    /// The windows that did not arrive; nil stands for the list itself.
    @ObservationIgnored private var failed: Set<Int?> = []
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
    /// A list from the server that is opened again after this is checked.
    private static var fresh: Duration { .seconds(60) }

    /// A list that does not fit together is fetched again, but not all the time.
    @ObservationIgnored var repairPause = Duration.seconds(10)
    @ObservationIgnored private var repaired: LibraryListIndex?

    /// There is something to show.
    var filled: Bool { phase == .ready && count > 0 && item(at: 0) != nil }

    func reset() {
        generation += 1; version += 1; turn += 1
        requests.values.forEach { $0.cancel() }
        phase = .idle; count = 0; letters = []; query = nil; windows = [:]; stale = [:]; windowFailure = nil
        wanted = nil; failed = []; shown = nil; source = nil; rows = []; index = nil; read = [:]; requests = [:]
    }

    /// Shows a list. Rows that are there already stay until the new ones are
    /// known; nothing happens when they are up to date.
    func show(_ query: LibraryQuery, from source: LibrarySource, reload: Bool = false, model: AppModel) async {
        turn += 1; wanted = query
        let turn = turn
        if !reload, phase == .ready, self.query == query, shown == source.key {
            guard case .server = source, indexRefreshed.duration(to: .now) > Self.fresh else { return }
        }
        if phase != .ready { phase = .loading }
        do {
            switch source {
            case .copy(_, let lists, _):
                let listing = try await Task.detached(priority: .userInitiated) { try lists.listing(query) }.value
                guard self.turn == turn else { return }
                take(query, source, count: listing.rows.count, letters: listing.letters)
                rows = listing.rows
            case .server(let client, _):
                async let index: LibraryListIndex = client.get(query.indexPath, query: query.queryItems)
                async let first = Self.window(0, query, nil, client)
                let (known, items) = try await (index, first)
                guard self.turn == turn, model.client === client else { return }
                indexRefreshed = .now
                if self.query == query, self.index == known, (windows[0] ?? stale[0])?.map(\.id) == items.map(\.id) {
                    // As far as the index tells, nothing came or went: the rows on
                    // screen stay as they are, and the others are read again when
                    // they appear. Asked for, or in doubt, all of them are.
                    retire()
                    self.source = source; shown = source.key; windows = [0: items]; stale[0] = nil
                    if reload {
                        requests.values.forEach { $0.cancel() }
                        requests = [:]; generation += 1; version += 1
                    }
                    if reload { failed = [] } else { failed.remove(nil) }
                    if failed.isEmpty { windowFailure = nil }
                    return
                }
                retire()
                let before = self.query == query ? stale : [:]
                take(query, source, count: known.total, letters: known.letters)
                self.index = known; windows = [0: items]; stale = before
            }
        } catch {
            guard self.turn == turn else { return }
            if Task.isCancelled || AppModel.isCancellation(error) { if phase == .loading { phase = .idle }; return }
            if case PlayerError.server(status: 401, _, _) = error { model.report(error); return }
            // A copy that cannot be read: the server knows the same list.
            if case .copy(_, let lists, _) = source {
                model.localLibrary.readingFailed(error, of: lists)
                if model.serverFeatures.windows, let client = model.client {
                    await show(query, from: .server(client, revision: model.libraryRevision), model: model); return
                }
            }
            if phase == .ready && self.query == query {
                // The rows that are there stay.
                failed.insert(nil); windowFailure = model.describe(error)
            } else {
                // Never the old list under the new name.
                take(query, source, count: 0, letters: [])
                shown = nil; phase = .failed(model.describe(error))
            }
        }
    }
    /// The windows that are there are shown until new ones have come. Those that
    /// were replaced before go first when there are too many.
    private func retire() {
        var kept = windows
        for (number, window) in stale where kept[number] == nil && kept.count < Self.windowLimit { kept[number] = window }
        stale = kept
    }
    private func take(_ query: LibraryQuery, _ source: LibrarySource, count: Int, letters: [LibraryLetter]) {
        requests.values.forEach { $0.cancel() }
        requests = [:]; read = [:]; rows = []; index = nil; windows = [:]; stale = [:]; windowFailure = nil; failed = []
        self.query = query; self.source = source; shown = source.key
        self.count = count; self.letters = letters
        phase = .ready; version += 1; generation += 1
    }

    // MARK: Rows

    /// The row, or nil while it is on its way.
    func item(at row: Int) -> Item? {
        _ = version
        guard row >= 0, row < count else { return nil }
        guard case .copy(let reader, _, _) = source else {
            guard let window = windows[row / size] ?? stale[row / size], row % size < window.count else { return nil }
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
        if case .copy(let reader, _, _) = source, rows.indices.contains(row), read[row] == nil {
            // The row stayed empty: either it is gone or the copy is damaged.
            do { _ = try Item.read(reader, rows[row...row]) } catch { model.localLibrary.readingFailed(error, of: reader) }
            return
        }
        guard case .server(let client, _) = source, let query, let index, row < count else { return }
        let number = row / size
        guard windows[number] == nil, requests[number] == nil else { return }
        // Another list may take the place of this one during the pause.
        let generation = generation
        if count > size { try? await Task.sleep(for: .milliseconds(60)) }
        guard !Task.isCancelled, self.generation == generation, windows[number] == nil, requests[number] == nil else { return }
        requests[number] = Task {
            do {
                let items = try await Self.window(number, query, index, client)
                guard self.generation == generation, !Task.isCancelled else { return }
                requests[number] = nil; failed.remove(number)
                if failed.isEmpty { windowFailure = nil }
                if windows.count >= Self.windowLimit, let far = windows.keys.max(by: { abs($0 - number) < abs($1 - number) }) { windows[far] = nil }
                windows[number] = items; stale[number] = nil
                // Fewer rows than the index promised, or some that another
                // window has as well: the library changed.
                let ids = Set(items.map(\.id))
                let twice = [number - 1, number + 1].contains { windows[$0]?.contains { ids.contains($0.id) } == true }
                if twice || items.count < min(size, count - number * size), wanted == query, repaired != index, indexRefreshed.duration(to: .now) > repairPause, let source = model.librarySource {
                    // Once for each index: a server that stays at odds is not asked for ever.
                    repaired = index
                    await show(query, from: source, reload: true, model: model)
                }
            } catch {
                guard self.generation == generation, !Task.isCancelled else { return }
                requests[number] = nil
                if AppModel.isCancellation(error) { return }
                if case PlayerError.server(status: 401, _, _) = error { model.report(error) } else { failed.insert(number); windowFailure = model.describe(error) }
            }
        }
    }
    /// Asks again for what did not come: the rows on screen or the list itself.
    func retry(_ model: AppModel) async {
        let whole = failed.contains(nil)
        failed = []; windowFailure = nil; version += 1
        if whole, let wanted, let source = model.librarySource { await show(wanted, from: source, reload: true, model: model) }
    }
    nonisolated private static func window(_ number: Int, _ query: LibraryQuery, _ index: LibraryListIndex?, _ client: APIClient) async throws -> [Item] {
        let size = LibraryQuery.windowSize
        let place = index?.place(of: number * size) ?? [URLQueryItem(name: "after", value: "")]
        return try await client.get(query.path, query: query.queryItems + [.init(name: "limit", value: String(size))] + place)
    }

    /// What a tap on a row plays: the list around it, as much as a queue holds.
    /// The first rows keep the beginning of the list before them.
    func stretch(around row: Int) async throws -> (items: [Item], start: Int) {
        // While a changed list is on its way, the row may show what was there before.
        let tapped = item(at: row)
        let lower = row < PlaybackQueue.limit ? 0 : row
        let found = try await items(Array(lower..<max(lower, min(count, lower + PlaybackQueue.limit))))
        var items = found.map(\.1)
        let start = found.firstIndex { $0.0 == row } ?? 0
        guard let tapped, items.indices.contains(start), items[start].id != tapped.id else { return (items, start) }
        if let moved = items.firstIndex(where: { $0.id == tapped.id }) { return (items, moved) }
        items.insert(tapped, at: start)
        return (Array(items.prefix(PlaybackQueue.limit)), start)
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
        case .server(let client, _):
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
