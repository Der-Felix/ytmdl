import Foundation

/// Keeps a copy up to date with `GET /library/changes`, exactly as docs/api.md
/// says under "Keeping a copy". Fetching is given in, so this part has no
/// network of its own.
public struct LibrarySync: Sendable {
    /// Asks for the page behind `cursor`; nil begins a complete copy.
    public typealias Fetch = @Sendable (_ cursor: String?, _ limit: Int) async throws -> LibraryChangesPage
    /// The largest page the server gives: fewer round trips for the first copy.
    public static let pageSize = 5_000
    /// For a connection so slow that a full page does not arrive in time.
    public static let smallPageSize = 500

    let writer: LibraryCopyWriter
    let fetch: Fetch
    public init(writer: LibraryCopyWriter, fetch: @escaping Fetch) { self.writer = writer; self.fetch = fetch }

    /// The next request would fetch the complete library.
    public static func needsFullCopy(_ writer: LibraryCopyWriter) async throws -> Bool {
        try await writer.open()
        if await writer.isCopying { return true }
        return await writer.completeFile == nil
    }

    public enum Failure: Error, Equatable {
        /// The server's answers do not lead anywhere.
        case unusableAnswer
        /// The cursor is no longer good; the complete library is needed again.
        case fullCopyNeeded
    }

    /// Runs until the server has nothing more. Every stored page counts: after
    /// an error, a cancellation or the end of the app the next run goes on
    /// behind the last one. `allowsFullCopy` is asked before a complete copy
    /// begins or goes on. Tells whether the copy in use has changed.
    @discardableResult public func run(allowsFullCopy: @Sendable () async -> Bool = { true },
                    progress: @Sendable (LibraryCopyInfo) async -> Void = { _ in }) async throws -> Bool {
        try await writer.open()
        var limit = Self.pageSize
        var restarted = false, changed = false
        if await writer.completeFile == nil, await !writer.isCopying { try await begin(allowsFullCopy) }
        while true {
            try Task.checkCancellation()
            let copying = await writer.isCopying
            if copying, await !allowsFullCopy() { throw Failure.fullCopyNeeded }
            let cursor = try await writer.cursor
            let started = ContinuousClock.now
            let page: LibraryChangesPage
            do { page = try await fetch(cursor, limit) }
            catch let error as PlayerError where cursor != nil && error.refusesCursor {
                // Once is enough: a server that refuses the cursor it has just
                // given would otherwise send the library for ever.
                guard !restarted else { throw Failure.unusableAnswer }
                restarted = true
                try await begin(allowsFullCopy)
                continue
            } catch let error as URLError where error.code == .timedOut && limit > Self.smallPageSize {
                limit = Self.smallPageSize
                continue
            }
            try Task.checkCancellation()
            guard !page.cursor.isEmpty, !(page.hasMore && page.cursor == cursor) else { throw Failure.unusableAnswer }
            try await writer.store(page, elapsed: ContinuousClock.now - started)
            changed = changed || copying || !page.isEmpty
            if copying { await progress(try await writer.progress()) }
            if !page.hasMore { break }
        }
        try await writer.finish()
        return changed
    }
    private func begin(_ allowsFullCopy: @Sendable () async -> Bool) async throws {
        guard await allowsFullCopy() else { throw Failure.fullCopyNeeded }
        try await writer.startOver()
    }
}

extension PlayerError {
    /// 410 for a cursor that is too old, 400 for one the server cannot read.
    var refusesCursor: Bool {
        guard case .server(let status, _, _) = self else { return false }
        return status == 410 || status == 400
    }
}
