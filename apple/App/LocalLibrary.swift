import Foundation
import Network
import Observation
import YTMDLCore

/// The copy of the library on this device: keeps it up to date while the
/// listener is signed in and hands out its readers. Without a complete copy, and
/// with a server that has no `library.changes`, the lists ask the server.
///
/// Not on Apple TV, where apps may keep almost nothing on the device.
@MainActor @Observable final class LocalLibrary {
    enum Phase: Equatable {
        /// Nobody is signed in, or the server cannot do it.
        case off
        /// The complete copy waits for a network without Low Data Mode or for a tap.
        case waiting
        case copying
        case checking
        case ready
        case failed(String)
        /// The listener signs out; the copy goes as soon as that is through.
        case removing
    }
    private(set) var phase = Phase.off
    /// What the complete copy holds; nil until there is one.
    private(set) var info: LibraryCopyInfo?
    /// Rows of the copy being fetched, and how many there are in all.
    private(set) var copied = LibraryCopyInfo()
    private(set) var expected: Int?
    /// For the rows on screen, read on the main thread.
    private(set) var rows: LibraryReader?
    /// For whole lists and searches, read in the background.
    private(set) var lists: LibraryReader?
    /// For the search while somebody types, so that it waits for nothing else.
    private(set) var search: LibraryReader?
    /// How long the last searches of the copy took, from the letter to the hits,
    /// since the app was started or somebody signed in. For the settings.
    private(set) var searchTimes = SearchTimes()
    func searched(in duration: Duration, complete: Bool = true) { searchTimes.add(duration, complete: complete) }
    /// Grows with every change of the copy: lists are read again.
    private(set) var revision = 0

    /// The fetched part of the copy, 0 to 1.
    var progress: Double? {
        guard let expected, expected > 0 else { return nil }
        return min(1, Double(copied.artists + copied.releases + copied.tracks) / Double(expected))
    }

    /// Called with a 401 of the sync; the copy and its place stay.
    @ObservationIgnored var onSessionExpired: (any Error) -> Void = { _ in }
    /// The copy can be read, or holds something else than before.
    @ObservationIgnored var onNewContent: () -> Void = {}
    @ObservationIgnored private let root: URL
    @ObservationIgnored private let constrained: () -> Bool
    @ObservationIgnored private let pause: Duration
    @ObservationIgnored private var profile: String?
    @ObservationIgnored private var source: APIClient?
    @ObservationIgnored private var writer: LibraryCopyWriter?
    @ObservationIgnored private var task: Task<Void, Never>?
    /// A cancelled run that may still be storing its last page, and what
    /// follows it. Nothing else touches the files before it ended.
    @ObservationIgnored private var ending: Task<Void, Never>?
    @ObservationIgnored private var timer: Task<Void, Never>?
    @ObservationIgnored private var again = false
    /// Runs in a row that ended with an error.
    @ObservationIgnored private var failures = 0
    /// The changes of the copy that the lists know about.
    @ObservationIgnored private var known = 0
    /// Reading found what a sync does not notice.
    @ObservationIgnored private var damaged = false
    /// The listener tapped "Jetzt laden" in Low Data Mode.
    @ObservationIgnored private var insisted = false

    static var defaultRoot: URL {
        #if DEBUG
        // A fixture must not touch the copy of the installed app.
        if ProcessInfo.processInfo.arguments.contains("--fixture-server") {
            return FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Fixture-Library", isDirectory: true)
        }
        #endif
        return URL.applicationSupportDirectory.appendingPathComponent("YTMDL/Library", isDirectory: true)
    }
    /// How long an open app waits before it asks again by itself.
    static let defaultPause = Duration.seconds(15 * 60)

    init(root: URL = LocalLibrary.defaultRoot, pause: Duration = LocalLibrary.defaultPause, constrained: (() -> Bool)? = nil) {
        self.root = root; self.pause = pause
        self.constrained = constrained ?? { NetworkCost.shared.constrained }
        #if !os(tvOS)
        let left = Self.markedCopies(in: root)
        if !left.isEmpty { afterwards { _ in for url in left { Self.delete(url) } } }
        if constrained == nil {
            NetworkCost.shared.onRelief = { [weak self] in
                guard let self, phase == .waiting else { return }
                sync()
            }
        }
        #endif
    }

    /// Takes over what the connected server can do, and asks it for changes.
    /// Called whenever `/health` answered: at the start, on return to the
    /// foreground and when the library is refreshed.
    func update(client: APIClient, userID: String, available: Bool) {
        let profile = OfflineLibrary.profileID(server: client.server, userID: userID)
        guard available else {
            detach()
            // The copy of the account before this one goes here too.
            afterwards { $0.removeOthers(than: profile) }
            return
        }
        if self.profile != profile || source !== client {
            detach()
            self.profile = profile; source = client
            let directory = root.appendingPathComponent(profile, isDirectory: true)
            writer = LibraryCopyWriter(directory: directory)
            afterwards {
                $0.removeOthers(than: profile)
                // Signed in again: a mark that is left was for the session before.
                // Not the one of a sign-out since then.
                if $0.profile == profile { try? FileManager.default.removeItem(at: directory.appendingPathComponent(Self.mark)) }
            }
        }
        sync()
    }
    /// Fetches the copy or its changes; a run on its way is followed by one more.
    func sync(insist: Bool = false) {
        if insist { insisted = true }
        guard let source, let writer else { return }
        guard task == nil else { again = true; return }
        timer?.cancel()
        // Below what the listener does: a first copy takes a while.
        task = Task(priority: .utility) { [weak self, ending] in
            await ending?.value
            repeat {
                self?.again = false
                await self?.run(source, writer)
            } while !Task.isCancelled && self?.again == true
            guard !Task.isCancelled, let self else { return }
            task = nil
            // A short interruption should not stop the first copy for long.
            let delay = failures == 0 ? pause : min(pause, .seconds(15 << min(failures - 1, 6)))
            timer = Task { [weak self] in
                try? await Task.sleep(for: delay)
                guard !Task.isCancelled else { return }
                self?.sync()
            }
        }
    }
    /// A list could not be read. Of a damaged copy nothing is used any more: the
    /// lists ask the server until the next run has fetched a new one.
    func readingFailed(_ error: any Error, of reader: LibraryReader) {
        // A reader of before says nothing about the copy that replaced its own.
        guard let failure = error as? SQLiteError, failure.isDamage, reader === rows || reader === lists || reader === search else { return }
        rows = nil; lists = nil; search = nil; info = nil; damaged = true; revision += 1
        sync()
    }
    /// Stops using the copy and keeps it: the session expired, another server
    /// was chosen, or the app plays saved music only.
    func detach() {
        if let task { task.cancel(); ending = task }
        task = nil; timer?.cancel(); timer = nil
        profile = nil; source = nil; writer = nil; again = false; insisted = false; failures = 0; damaged = false
        rows = nil; lists = nil; search = nil; info = nil; searchTimes = SearchTimes(); copied = LibraryCopyInfo(); expected = nil
        phase = .off; revision += 1
    }
    /// The listener signs out, which may take a while or be cut short by the
    /// end of the app: the mark lets the next start remove the copy.
    func signOut(server: ServerAddress, userID: String) {
        detach()
        phase = .removing
        let directory = root.appendingPathComponent(OfflineLibrary.profileID(server: server, userID: userID), isDirectory: true)
        // Fails without a copy, and then there is nothing to remove.
        try? Data().write(to: directory.appendingPathComponent(Self.mark))
    }
    private static let mark = "signed-out"
    private static func markedCopies(in root: URL) -> [URL] {
        ((try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? [])
            .filter { $0.lastPathComponent.hasPrefix(mark) || FileManager.default.fileExists(atPath: $0.appendingPathComponent(mark).path) }
    }
    /// Under a name that says so first: the next start ends what was cut short.
    private static func delete(_ directory: URL) {
        let leaving = directory.deletingLastPathComponent().appendingPathComponent(mark + "-" + UUID().uuidString, isDirectory: true)
        let moved = (try? FileManager.default.moveItem(at: directory, to: leaving)) != nil
        try? FileManager.default.removeItem(at: moved ? leaving : directory)
    }
    /// After signing out: nothing of the library stays on the device. A copy that
    /// somebody signs in to meanwhile begins after this.
    func remove(server: ServerAddress, userID: String) async {
        let directory = root.appendingPathComponent(OfflineLibrary.profileID(server: server, userID: userID), isDirectory: true)
        let writer = writer
        detach()
        afterwards { _ in
            await writer?.removeAll()
            Self.delete(directory)
        }
        await ending?.value
    }
    private func afterwards(_ work: @escaping @MainActor (LocalLibrary) async -> Void) {
        ending = Task { [ending] in
            await ending?.value
            await work(self)
        }
    }
    /// One copy on the device is enough; the other ones can be fetched again.
    private func removeOthers(than profile: String) {
        for name in (try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? [] where name != profile {
            try? FileManager.default.removeItem(at: root.appendingPathComponent(name))
        }
    }

    // MARK: One run

    private func run(_ client: APIClient, _ writer: LibraryCopyWriter) async {
        do {
            if damaged { damaged = false; await writer.removeAll() }
            try await open(writer)
            let full = try await LibrarySync.needsFullCopy(writer)
            if full, mayCopy, expected == nil { await loadExpected(client) }
            try Task.checkCancellation()
            phase = full ? (mayCopy ? .copying : .waiting) : .checking
            let sync = LibrarySync(writer: writer) { [weak client] cursor, limit in
                guard let client else { throw CancellationError() }
                return try await client.libraryChanges(cursor: cursor, limit: limit)
            }
            try await sync.run(allowsFullCopy: { [weak self] in await self?.mayCopy ?? false },
                                             progress: { [weak self] in await self?.show($0) })
            try Task.checkCancellation()
            insisted = false; failures = 0
            try await open(writer)
            try Task.checkCancellation()
            phase = .ready
        } catch {
            // A run that was replaced has nothing to say any more.
            // Pages before the failure are stored, and the lists show them.
            try? await open(writer)
            guard !Task.isCancelled, self.writer === writer else { return }
            failures += 1
            switch error {
            case LibrarySync.Failure.fullCopyNeeded: phase = .waiting; failures = 0
            case PlayerError.server(status: 401, _, _): onSessionExpired(error)
            case let failure as SQLiteError where failure.isDamage:
                // Only a new copy helps, and the next run fetches it.
                rows = nil; lists = nil; search = nil; info = nil; revision += 1
                await writer.removeAll()
                guard !Task.isCancelled, self.writer === writer else { return }
                phase = .failed("Die lokale Kopie war beschädigt und wird neu geladen.")
            case let failure as SQLiteError:
                phase = .failed(failure.isFull ? "Auf diesem Gerät ist zu wenig Speicher frei." : "Die lokale Kopie konnte nicht gespeichert werden.")
            default: phase = .failed("Der Abgleich wurde unterbrochen und geht beim nächsten Mal dort weiter.")
            }
        }
    }
    private var mayCopy: Bool { insisted || !constrained() }
    private func show(_ info: LibraryCopyInfo) {
        guard !Task.isCancelled else { return }
        // A copy that had to begin again while the old one stays in use.
        copied = info; phase = .copying
    }
    /// Opens the complete copy, if there is one, and tells the lists.
    private func open(_ writer: LibraryCopyWriter) async throws {
        try await writer.open()
        let file = await writer.completeFile
        let info = file == nil ? nil : try await writer.info()
        let changes = await writer.changes
        guard !Task.isCancelled, self.writer === writer else { return }
        // Found while this run was on its way: the next one fetches a new copy.
        guard !damaged else { return }
        self.info = info
        guard let file else { return }
        if rows?.url != file {
            let rows = try LibraryReader(url: file), lists = try LibraryReader(url: file), search = try LibraryReader(url: file, cache: 500)
            self.rows = rows; self.lists = lists; self.search = search; known = changes; revision += 1
            onNewContent()
        } else if changes != known { known = changes; revision += 1; onNewContent() }
    }
    private struct Totals: Decodable, Sendable { let totalArtists: Int?, totalReleases: Int?, totalTracks: Int? }
    /// Only for the progress, so a failure does not matter.
    private func loadExpected(_ client: APIClient) async {
        guard let totals: Totals = try? await client.get("/library/stats"), source === client else { return }
        expected = (totals.totalArtists ?? 0) + (totals.totalReleases ?? 0) + (totals.totalTracks ?? 0)
    }
}

/// Whether the network asks to save data (Low Data Mode).
@MainActor final class NetworkCost {
    static let shared = NetworkCost()
    private let monitor = NWPathMonitor()
    private(set) var constrained = false
    /// There is a network that does not ask to save data. Called with every
    /// change of the network, because the one before may have been none at all.
    var onRelief: () -> Void = {}
    private init() {
        constrained = monitor.currentPath.isConstrained
        monitor.pathUpdateHandler = { [weak self] path in
            let constrained = path.isConstrained, usable = path.status == .satisfied
            Task { @MainActor in
                guard let self else { return }
                self.constrained = constrained
                if usable && !constrained { self.onRelief() }
            }
        }
        monitor.start(queue: DispatchQueue(label: "org.ytmdl.player.network-cost"))
    }
}
