import Foundation

/// The sizes the server makes of a cover (docs/api.md, "Covers").
public enum CoverSize {
    public static let all = [128, 384, 800]
    /// A cover may be drawn up to this much larger than its pixels: rows of 56
    /// points and cards of 170 points at three pixels a point then take 128 and
    /// 384, and nobody sees the difference.
    private static let stretch = 1.4
    /// The size for a view of so many pixels; nil when only the original is enough.
    public static func fitting(_ pixels: Double) -> Int? { all.first { Double($0) * stretch >= pixels } }
    /// 32 hexadecimal digits: part of an address and of a file name, so nothing else passes.
    public static func isHash(_ text: String?) -> Bool {
        guard let text, text.utf8.count == 32 else { return false }
        return text.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }
}

/// Small covers on the device, so that they show at once after the next start.
/// Only what the server calls immutable gets here, under the hash of the image.
/// The folder lies among the caches: the system may empty it at any time.
public final class CoverFiles: @unchecked Sendable {
    /// The signed-in account. What another one left is not read, and what a
    /// fetch of before brings is not written.
    public final class Session: Sendable { let folder: URL; init(_ folder: URL) { self.folder = folder } }
    /// `written` is the date of the file, which the next start reads.
    private struct File { var bytes: Int64; var used: Date; var written: Date }

    private let root: URL, limit: Int64, block: Int64, clock: @Sendable () -> Date
    // Everything below is only touched while `lock` is held.
    private let lock = NSLock()
    private var session: Session?
    private var files: [String: File]?
    private var total: Int64 = 0
    private static let leaving = "removed-"

    /// A file takes whole blocks of the disk, and that is what counts for the limit.
    public init(root: URL, limit: Int64, block: Int64 = 4_096, clock: @escaping @Sendable () -> Date = { Date() }) {
        self.root = root; self.limit = limit; self.block = block; self.clock = clock
    }
    private func space(_ bytes: Int) -> Int64 { (Int64(bytes) + block - 1) / block * block }

    public func open(_ profile: String) -> Session {
        lock.withLock {
            let folder = root.appendingPathComponent(profile, isDirectory: true)
            if let session, session.folder == folder { return session }
            let session = Session(folder)
            self.session = session; files = nil; total = 0
            return session
        }
    }
    /// The session is over, the files stay for the same account.
    public func close() { lock.withLock { session = nil; files = nil; total = 0 } }
    /// The listener signed out. Nothing is readable or written from here on;
    /// `clean` then deletes what is left, now or at the next start.
    public func remove() {
        lock.withLock {
            session = nil; files = nil; total = 0
            for url in folders() where !url.lastPathComponent.hasPrefix(Self.leaving) {
                let target = root.appendingPathComponent(Self.leaving + UUID().uuidString, isDirectory: true)
                if (try? FileManager.default.moveItem(at: url, to: target)) == nil { try? FileManager.default.removeItem(at: url) }
            }
        }
    }
    /// Deletes what was removed, and what belongs to other accounts than the open one.
    public func clean() {
        let gone = lock.withLock { () -> [URL] in
            folders().filter { url in
                url.lastPathComponent.hasPrefix(Self.leaving) || session.map { $0.folder.lastPathComponent != url.lastPathComponent } == true
            }
        }
        for url in gone { try? FileManager.default.removeItem(at: url) }
    }
    private func folders() -> [URL] { (try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? [] }

    private static func name(_ hash: String, _ size: Int) -> String? { CoverSize.isHash(hash) ? hash + "-" + String(size) : nil }

    public func data(_ hash: String, size: Int, in session: Session) -> Data? {
        guard let name = Self.name(hash, size) else { return nil }
        let url = session.folder.appendingPathComponent(name)
        let now = clock()
        var gone: [URL] = []
        let known = lock.withLock { () -> Bool in
            guard self.session === session else { return false }
            gone = scan()
            guard let file = files?[name] else { return false }
            files?[name]?.used = now
            // For the next start; once a day is exact enough.
            if now.timeIntervalSince(file.written) > 86_400 {
                files?[name]?.written = now
                try? FileManager.default.setAttributes([.modificationDate: now], ofItemAtPath: url.path)
            }
            return true
        }
        delete(gone)
        guard known else { return nil }
        if let data = try? Data(contentsOf: url) { return data }
        // The system emptied the folder.
        forget(hash, size: size, in: session)
        return nil
    }
    public func store(_ data: Data, hash: String, size: Int, in session: Session) {
        guard let name = Self.name(hash, size), !data.isEmpty, Int64(data.count) <= limit / 20 else { return }
        let gone = lock.withLock { () -> [URL] in
            guard self.session === session else { return [] }
            let gone = scan()
            guard files?[name] == nil else { return gone }
            if !FileManager.default.fileExists(atPath: session.folder.path) { makeFolder(session.folder) }
            // Without space on the device there is simply no cache.
            guard (try? data.write(to: session.folder.appendingPathComponent(name), options: Self.options)) != nil else { return gone }
            let now = clock(), bytes = space(data.count)
            files?[name] = File(bytes: bytes, used: now, written: now); total += bytes
            return total > limit ? gone + shrink(session.folder) : gone
        }
        delete(gone)
    }
    /// A file that is no picture, or is gone.
    public func forget(_ hash: String, size: Int, in session: Session) {
        guard let name = Self.name(hash, size) else { return }
        lock.withLock {
            guard self.session === session else { return }
            if let file = files?.removeValue(forKey: name) { total -= file.bytes }
            try? FileManager.default.removeItem(at: session.folder.appendingPathComponent(name))
        }
    }

    #if os(macOS)
    private static let options: Data.WritingOptions = .atomic
    #else
    // Readable while the device is locked, like the offline library: the app
    // may start music in the background.
    private static let options: Data.WritingOptions = [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
    #endif
    private func makeFolder(_ folder: URL) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var folder = folder, values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? folder.setResourceValues(values)
        #if !os(macOS)
        try? FileManager.default.setAttributes([.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: folder.path)
        #endif
    }
    /// Nobody waits for the lock meanwhile. A cover that is stored again at this
    /// moment may be lost, and is then fetched once more.
    private func delete(_ urls: [URL]) { for url in urls { try? FileManager.default.removeItem(at: url) } }
    /// Answers the files to delete, like `shrink`.
    private func scan() -> [URL] {
        guard files == nil, let session else { return [] }
        let keys: Set<URLResourceKey> = [.fileSizeKey, .contentModificationDateKey]
        var found: [String: File] = [:]
        total = 0
        for url in (try? FileManager.default.contentsOfDirectory(at: session.folder, includingPropertiesForKeys: Array(keys))) ?? [] {
            let values = try? url.resourceValues(forKeys: keys)
            let bytes = space(values?.fileSize ?? 0), date = values?.contentModificationDate ?? .distantPast
            found[url.lastPathComponent] = File(bytes: bytes, used: date, written: date)
            total += bytes
        }
        files = found
        return total > limit ? shrink(session.folder) : []
    }
    /// The covers that were not shown for the longest time go first.
    private func shrink(_ folder: URL) -> [URL] {
        var gone: [URL] = []
        for (name, file) in (files ?? [:]).sorted(by: { $0.value.used < $1.value.used }) {
            guard total > limit * 9 / 10 else { break }
            gone.append(folder.appendingPathComponent(name))
            files?[name] = nil; total -= file.bytes
        }
        return gone
    }
}
