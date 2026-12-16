import SwiftUI
import YTMDLCore

/// Marks the moment a list or a search shows its first rows. Only Debug builds
/// started with `--measure` listen (`Scripts/measure.py`); otherwise it does nothing.
extension View {
    @ViewBuilder func measured(_ name: String, when ready: Bool) -> some View {
        #if DEBUG
        if Measurements.active {
            onChange(of: ready ? name : nil, initial: true) { _, shown in
                if let shown { Measurements.shared.shown(shown) }
            }
        } else { self }
        #else
        self
        #endif
    }
    /// Types the text of a measuring run into a search field.
    @ViewBuilder func measuredInput(_ text: Binding<String>) -> some View {
        #if DEBUG
        if Measurements.active {
            onChange(of: Measurements.shared.searchText) { _, new in if let new { text.wrappedValue = new } }
        } else { self }
        #else
        self
        #endif
    }
}

#if DEBUG
/// A measuring run: opens the library's lists and searches as a listener
/// would, and prints how long it took until the rows were on screen. Times end
/// with the run loop pass that committed the rows to the render server.
@MainActor @Observable final class Measurements {
    static let shared = Measurements()
    static let active = ProcessInfo.processInfo.arguments.contains("--measure")
    private(set) var searchText: String?
    @ObservationIgnored private var started: [String: ContinuousClock.Instant] = [:]
    @ObservationIgnored private var finished: [String: Double] = [:]

    /// Runs `action` and waits until `name` is shown; nil after `timeout`.
    func time(_ name: String, timeout: Duration = .seconds(30), _ action: () -> Void) async -> Double? {
        finished[name] = nil
        started[name] = .now
        action()
        let deadline = ContinuousClock.now + timeout
        while finished[name] == nil, .now < deadline { try? await Task.sleep(for: .milliseconds(5)) }
        started[name] = nil
        return finished[name]
    }
    func search(_ text: String) { searchText = text }
    func shown(_ name: String) {
        guard let start = started[name], finished[name] == nil else { return }
        // Core Animation commits in an observer of order 2,000,000.
        let observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, false, 2_000_001) { _, _ in
            MainActor.assumeIsolated { self.finished[name] = (ContinuousClock.now - start) / .milliseconds(1) }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }
    /// Memory the system charges to this app, in MB.
    static func footprint() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        return result == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : 0
    }
    static func report(_ name: String, _ values: [String: Double?]) {
        let fields = values.sorted { $0.key < $1.key }.map { "\"\($0.key)\": " + ($0.value.map { String(format: "%.1f", $0) } ?? "null") }
        print("MEASURED {" + (["\"name\": \"\(name)\""] + fields).joined(separator: ", ") + "}")
        fflush(stdout)
    }
    /// Waits for the first copy of the library and reports how long it took, the
    /// most memory meanwhile and what it needs on disk.
    static func copy(_ model: AppModel) async {
        let library = model.localLibrary
        while !model.serverHealthKnown { try? await Task.sleep(for: .milliseconds(20)) }
        guard model.serverFeatures.changes else { return }
        let start = ContinuousClock.now, deadline = start + .seconds(600)
        var most = footprint()
        while library.phase != .ready, .now < deadline {
            most = max(most, footprint())
            try? await Task.sleep(for: .milliseconds(50))
        }
        guard let info = library.info else { report("copy", ["median": nil, "runs": 1]); return }
        report("copy", ["median": (ContinuousClock.now - start) / .milliseconds(1), "runs": 1, "memory": most])
        print("copy: \(info.seconds) s to fetch and store, \(Double(info.bytes) / 1_000_000) MB on disk")
    }
    /// Repeats a step and reports the median and the slowest time.
    func measure(_ name: String, repeats: Int = 5, open: () -> Void, close: () -> Void) async {
        var times: [Double] = []
        for _ in 0..<repeats {
            guard let took = await time(name, open) else { break }
            times.append(took)
            try? await Task.sleep(for: .milliseconds(700))
            close()
            try? await Task.sleep(for: .milliseconds(500))
        }
        times.sort()
        Self.report(name, ["median": times.isEmpty ? nil : times[times.count / 2], "slowest": times.last, "runs": Double(times.count), "memory": Self.footprint()])
    }
}
#endif
