import Foundation
import Testing
@testable import YTMDLCore

struct CoverFilesTests {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent("YTMDL-Covers-" + UUID().uuidString)
    private func hash(_ number: Int) -> String { String(format: "%032x", number) }
    private func stored(_ profile: String) -> [String] { ((try? FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent(profile).path)) ?? []).sorted() }
    private var folders: [String] { ((try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? []).sorted() }

    @Test func sizesFitTheirViews() {
        // Rows of 48 and 56 points, cards of 170 and large views, at three pixels a point.
        #expect(CoverSize.fitting(144) == 128 && CoverSize.fitting(168) == 128 && CoverSize.fitting(510) == 384)
        #expect(CoverSize.fitting(700) == 800 && CoverSize.fitting(1_120) == 800 && CoverSize.fitting(1_200) == nil)
        #expect(CoverSize.isHash(hash(255)) && !CoverSize.isHash(nil) && !CoverSize.isHash("") && !CoverSize.isHash(String(repeating: "A", count: 32)))
        #expect(!CoverSize.isHash("../" + String(repeating: "a", count: 29)))
    }
    @Test func keepsCoversForTheSameAccountOnly() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let files = CoverFiles(root: root, limit: 10_000, block: 1), first = files.open("one")
        files.store(Data([1, 2]), hash: hash(1), size: 128, in: first)
        #expect(files.data(hash(1), size: 128, in: first) == Data([1, 2]) && files.data(hash(1), size: 384, in: first) == nil)
        files.store(Data([3]), hash: "../evil", size: 128, in: first)
        #expect(stored("one") == [hash(1) + "-128"])
        #expect(try root.appendingPathComponent("one").resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup == true)
        // The session expired: nothing is read until the same account is back.
        files.close()
        #expect(files.data(hash(1), size: 128, in: first) == nil)
        let next = CoverFiles(root: root, limit: 10_000, block: 1), again = next.open("one")
        next.clean()
        #expect(next.data(hash(1), size: 128, in: again) == Data([1, 2]))
        // Another account: the first one's covers go, and a late answer for it is dropped.
        let other = next.open("two")
        next.store(Data([4]), hash: hash(2), size: 128, in: again)
        next.store(Data([5]), hash: hash(3), size: 128, in: other)
        next.clean()
        #expect(folders == ["two"] && stored("two") == [hash(3) + "-128"])
    }
    @Test func signingOutLeavesNothing() {
        defer { try? FileManager.default.removeItem(at: root) }
        let files = CoverFiles(root: root, limit: 10_000, block: 1), session = files.open("one")
        files.store(Data([1]), hash: hash(1), size: 128, in: session)
        files.remove()
        files.store(Data([2]), hash: hash(2), size: 128, in: session)
        #expect(stored("one").isEmpty && files.data(hash(1), size: 128, in: session) == nil)
        // The app ended before the files were deleted: the next start does it.
        #expect(folders.count == 1)
        CoverFiles(root: root, limit: 10_000, block: 1).clean()
        #expect(folders.isEmpty)
    }
    @Test func staysBelowItsLimit() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let files = CoverFiles(root: root, limit: 1_000, block: 1), session = files.open("one")
        let piece = Data(repeating: 7, count: 50)
        for number in 0..<20 { files.store(piece, hash: hash(number), size: 128, in: session) }
        #expect(stored("one").count == 20)
        // Shown again just now, so the first one stays and the second goes.
        #expect(files.data(hash(0), size: 128, in: session) != nil)
        files.store(piece, hash: hash(20), size: 128, in: session)
        #expect(stored("one").count == 18 && files.data(hash(0), size: 128, in: session) != nil && files.data(hash(1), size: 128, in: session) == nil)
        // One cover never takes the place of many.
        files.store(Data(repeating: 1, count: 51), hash: hash(30), size: 800, in: session)
        #expect(files.data(hash(30), size: 800, in: session) == nil)
        // A smaller limit, or files from before, are brought in line at the next start.
        let next = CoverFiles(root: root, limit: 500, block: 1), again = next.open("one")
        _ = next.data(hash(0), size: 128, in: again)
        #expect(stored("one").count == 9)
        // The system emptied the folder.
        try FileManager.default.removeItem(at: root.appendingPathComponent("one"))
        #expect((0..<21).allSatisfy { next.data(hash($0), size: 128, in: again) == nil })
        next.store(Data([1]), hash: hash(1), size: 128, in: again)
        #expect(next.data(hash(1), size: 128, in: again) == Data([1]))
    }
    @Test func whatWasShownLatelyStaysAfterARestart() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let first = CoverFiles(root: root, limit: 40_960), session = first.open("one")
        for number in 0..<10 { first.store(Data([1]), hash: hash(number), size: 128, in: session) }
        // Each takes a block, so the limit is reached. All were shown days ago.
        func file(_ number: Int) -> String { root.appendingPathComponent("one/" + hash(number) + "-128").path }
        for number in 0..<10 { try FileManager.default.setAttributes([.modificationDate: Date(timeIntervalSinceNow: -300_000 + Double(number))], ofItemAtPath: file(number)) }
        let second = CoverFiles(root: root, limit: 40_960), again = second.open("one")
        #expect(second.data(hash(0), size: 128, in: again) != nil && stored("one").count == 10)
        let third = CoverFiles(root: root, limit: 40_960), last = third.open("one")
        third.store(Data([1]), hash: hash(10), size: 128, in: last)
        #expect(stored("one").count == 9 && third.data(hash(0), size: 128, in: last) != nil && third.data(hash(1), size: 128, in: last) == nil)
    }
    @Test func theDateOfAFileFollowsAnAppThatRunsForDays() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        final class Clock: @unchecked Sendable { var now = Date(timeIntervalSinceReferenceDate: 800_000_000) }
        let clock = Clock(), start = clock.now
        let files = CoverFiles(root: root, limit: 40_960, clock: { clock.now }), session = files.open("one")
        files.store(Data([1]), hash: hash(1), size: 128, in: session)
        let path = root.appendingPathComponent("one/" + hash(1) + "-128").path
        try FileManager.default.setAttributes([.modificationDate: start], ofItemAtPath: path)
        // Shown every twelve hours, never a day apart.
        for _ in 0..<6 {
            clock.now += 43_200
            #expect(files.data(hash(1), size: 128, in: session) != nil)
        }
        let date = try #require(FileManager.default.attributesOfItem(atPath: path)[.modificationDate] as? Date)
        #expect(clock.now.timeIntervalSince(date) <= 86_400)
    }
}
