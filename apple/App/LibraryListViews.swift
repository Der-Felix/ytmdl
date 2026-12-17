import SwiftUI
import YTMDLCore

// What the pages of whole lists share: a place for each row, the letters
// beside the list, and the page "Titel" on Mac and Apple TV.

/// The place of one row: its content as soon as it is read, else its shape.
struct LibrarySlot<Item: LibraryItem, Content: View, Placeholder: View>: View {
    var model: AppModel
    var list: LibraryList<Item>
    var row: Int
    @ViewBuilder var content: (Item) -> Content
    @ViewBuilder var placeholder: Placeholder
    private struct Need: Equatable { let row: Int; let version: Int }
    var body: some View {
        // One view whatever it shows: otherwise a list has to look into every row
        // to count them, and gives up at some hundred thousand.
        VStack(spacing: 0) {
            if let item = list.item(at: row) { content(item) } else { placeholder.accessibilityHidden(true) }
        }
        .task(id: Need(row: row, version: list.version)) { await list.need(row, model: model) }
    }
}

/// Keeps a list up to date while its page is open.
private struct LibraryListLoader<Item: LibraryItem>: ViewModifier {
    var model: AppModel
    var list: LibraryList<Item>
    var query: LibraryQuery
    private struct Key: Equatable { let query: LibraryQuery; let source: LibrarySource.Key? }
    func body(content: Content) -> some View {
        content.onAppear {
            // The filter of the last visit is gone, and so are its rows.
            if query.text.isEmpty, list.query?.text.isEmpty == false { list.reset() }
            list.isOpen = true
        }
        .onDisappear { list.isOpen = false }
        .task(id: Key(query: query, source: model.librarySource?.key)) {
            guard let source = model.librarySource else { return }
            // The server is asked when somebody stops typing, the copy at once.
            if case .server = source, !query.text.isEmpty, query != list.wanted {
                do { try await Task.sleep(for: .milliseconds(300)) } catch { return }
            }
            await list.show(query, from: source, model: model)
        }
    }
}
extension View {
    func shows<Item: LibraryItem>(_ query: LibraryQuery, in list: LibraryList<Item>, model: AppModel) -> some View {
        modifier(LibraryListLoader(model: model, list: list, query: query))
    }
}
extension LibraryList {
    /// Pull to refresh: the library's other parts too. With a copy, its sync
    /// brings the changes; without, the list that the page wants is asked for.
    func refresh(_ model: AppModel) async {
        await model.loadLibrary()
        if let wanted, case .server? = model.librarySource, let source = model.librarySource { await show(wanted, from: source, reload: true, model: model) }
    }
    /// A list that did not come, tried again.
    func tryAgain(_ query: LibraryQuery, model: AppModel) async {
        if let source = model.librarySource { await show(query, from: source, reload: true, model: model) }
    }
}

/// A part of the list did not arrive; the rows that did stay.
struct LibraryWindowFailure<Item: LibraryItem>: View {
    var model: AppModel
    var list: LibraryList<Item>
    var body: some View {
        if let message = list.windowFailure {
            HStack(spacing: 12) {
                Label(message, systemImage: "exclamationmark.triangle").font(.footnote).frame(maxWidth: .infinity, alignment: .leading)
                Button("Erneut laden") { Task { await list.retry(model) } }.font(.footnote.weight(.semibold))
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .padding(.horizontal, 16).padding(.bottom, 8)
            .accessibilityElement(children: .contain).accessibilityIdentifier("library-window-failure")
        }
    }
}

#if os(tvOS)
/// Where a page with `TVLines` is, and which of its lines are there.
@MainActor @Observable final class TVLinesScroll {
    static let page = "lines-page"
    var position = ScrollPosition(edge: .top)
    private(set) var lines = LineWindow()
    @ObservationIgnored fileprivate var top: CGFloat = 0
    /// Nil until lines are there: a page without them scrolls by itself.
    @ObservationIgnored fileprivate var height: CGFloat?
    @ObservationIgnored private var offset: CGFloat = 0
    /// While a jump takes place, positions of before still come in.
    @ObservationIgnored private var settling: Task<Void, Never>?
    func jump(to line: Int) {
        // With lines of one height, the place is known without building them.
        lines.jump(to: line)
        show(at: top + CGFloat(line - lines.lower) * (height ?? 1))
    }
    func reset() {
        settling?.cancel(); settling = nil
        lines.reset(); position.scrollTo(edge: .top)
    }
    private func show(at place: CGFloat) {
        position.scrollTo(y: place)
        settling?.cancel()
        settling = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled, let self else { return }
            settling = nil; moved(to: offset)
        }
    }
    fileprivate func moved(to offset: CGFloat) {
        self.offset = offset
        guard settling == nil, let height else { return }
        // Only a change is set: every other one would build the lines again.
        var next = lines
        let shift = next.moved(to: lines.lower + Int((offset - top) / height))
        if next != lines { lines = next }
        // What is on screen stays where it is.
        if shift != 0 { show(at: offset + CGFloat(shift) * height) }
    }
}
/// A long list on Apple TV: lines of one height, of which some hundred around
/// the position are there. SwiftUI fills the part of a page that is not built
/// yet with places for the focus, by its height, and at every press of the
/// remote tvOS compares them all. With 5,000 lines that takes seconds.
struct TVLines<Line: View>: View {
    var count: Int
    var height: CGFloat
    var scroll: TVLinesScroll
    @ViewBuilder var line: (Int) -> Line
    var body: some View {
        let upper = min(count, scroll.lines.upper), lower = min(scroll.lines.lower, upper)
        LazyVStack(spacing: 0) {
            ForEach(lower..<upper, id: \.self) { row in
                line(row).frame(height: height, alignment: .top)
            }
        }
        .onAppear { scroll.height = height }
        .onChange(of: height) { scroll.height = height }
        .onDisappear { scroll.height = nil }
        .onGeometryChange(for: CGFloat.self) { $0.frame(in: .named(TVLinesScroll.page)).minY } action: { scroll.top = $0 }
    }
}
extension View {
    /// For the scroll view around `TVLines`.
    func follows(_ scroll: TVLinesScroll) -> some View {
        scrollPosition(Bindable(scroll).position)
            .onScrollGeometryChange(for: CGFloat.self) { $0.contentOffset.y + $0.contentInsets.top } action: { scroll.moved(to: $1) }
    }
}
#endif

/// The groups of a list that is sorted by name, one below the other. On
/// iPhone, iPad and Mac a drag runs through them; on Apple TV each takes focus.
struct LetterBar: View {
    var letters: [LibraryLetter]
    var jump: (LibraryLetter) -> Void
    @State private var chosen: String?
    /// With fewer groups everything is near anyway.
    static func worthwhile(_ letters: [LibraryLetter]) -> Bool { letters.count > 3 }
    #if os(tvOS)
    var body: some View {
        VStack(spacing: 0) {
            ForEach(letters, id: \.letter) { group in
                Button { jump(group) } label: {
                    Text(group.letter).font(.system(size: 20, weight: .semibold)).frame(width: 44).frame(minHeight: 18, maxHeight: 32)
                }
                .buttonStyle(LetterStyle())
                .accessibilityLabel(LetterBar.name(group.letter)).accessibilityIdentifier("letter-" + group.letter)
            }
        }
        // As high as the page: the way right leads here from every row.
        .frame(maxHeight: .infinity).focusSection()
    }
    private struct LetterStyle: ButtonStyle {
        @Environment(\.isFocused) private var focused
        func makeBody(configuration: Configuration) -> some View {
            configuration.label.foregroundStyle(focused ? Color.black : Color.secondary)
                .background(focused ? Color.white : .clear, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
    }
    #else
    #if os(macOS)
    private static let width: CGFloat = 24, row: CGFloat = 18, size: CGFloat = 12
    #else
    private static let width: CGFloat = 16, row: CGFloat = 15, size: CGFloat = 11
    #endif
    @State private var height: CGFloat = 1
    var body: some View {
        VStack(spacing: 0) {
            ForEach(letters, id: \.letter) { group in
                Text(group.letter).font(.system(size: Self.size, weight: .semibold)).minimumScaleFactor(0.5)
                    .frame(width: Self.width).frame(minHeight: 6, maxHeight: Self.row)
            }
        }
        .foregroundStyle(.tint)
        .contentShape(Rectangle())
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = max(1, $0) }
        .gesture(DragGesture(minimumDistance: 0)
            .onChanged { choose(Int($0.location.y / height * CGFloat(letters.count))) }
            .onEnded { _ in chosen = nil })
        #if os(iOS)
        .sensoryFeedback(.selection, trigger: chosen) { _, new in new != nil }
        #endif
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Buchstaben").accessibilityValue(chosen.map(Self.name) ?? "")
        .accessibilityHint("Springt in der Liste")
        .accessibilityAdjustableAction { direction in
            let now = chosen.flatMap { name in letters.firstIndex { $0.letter == name } }
            choose(direction == .increment ? (now ?? -1) + 1 : (now ?? 1) - 1)
        }
        .accessibilityIdentifier("letter-bar")
    }
    private func choose(_ position: Int) {
        guard !letters.isEmpty else { return }
        let group = letters[min(max(0, position), letters.count - 1)]
        guard group.letter != chosen else { return }
        chosen = group.letter
        jump(group)
    }
    #endif
    static func name(_ letter: String) -> String {
        switch letter { case "#": "Ziffern und Zeichen"; case "…": "Andere Schriften"; default: letter }
    }
}

/// The orders of "Titel", remembered on the device.
enum LibraryTrackOrder: String, CaseIterable, Identifiable {
    static let key = "libraryTrackSort"
    case recent, title, artist, album
    var id: String { rawValue }
    var label: String { switch self { case .recent: "Zuletzt hinzugefügt"; case .title: "Titel"; case .artist: "Künstler"; case .album: "Album" } }
    var direction: String { self == .recent ? "desc" : "asc" }
    var query: LibraryQuery { LibraryQuery(.tracks, sort: LibrarySort(rawValue: rawValue) ?? .recent) }
}

extension AppModel {
    /// Plays the whole list of titles from a row on, as far as a queue goes.
    func playTitles(from row: Int) async {
        await playTitles { let found = try await self.trackList.stretch(around: row); return (found.items, found.start) }
    }
    func shuffleTitles() async { await playTitles { (try await self.trackList.sample(), 0) } }
    private func playTitles(_ choose: () async throws -> ([Track], Int)) async {
        guard let client else { return }
        do {
            let (tracks, start) = try await choose()
            guard self.client === client, !tracks.isEmpty else { return }
            player.play(tracks, start: start, client: client, context: QueueContext(kind: "library", title: "Titel"))
        } catch { if !Self.isCancellation(error) { report(error) } }
    }
}

#if !os(iOS)
/// "Titel" on Mac and Apple TV: every title of the library. Only with a server
/// that knows whole lists.
struct LibraryTitlesView: View {
    var model: AppModel
    @AppStorage(LibraryTrackOrder.key) private var orderName = LibraryTrackOrder.recent.rawValue
    private var order: LibraryTrackOrder { LibraryTrackOrder(rawValue: orderName) ?? .recent }
    private var list: LibraryList<Track> { model.trackList }
    #if os(macOS)
    private let rowHeight: CGFloat = 84, margin: CGFloat = 24
    #else
    private let rowHeight: CGFloat = 112, margin: CGFloat = 60
    @State private var scroll = TVLinesScroll()
    #endif
    var body: some View {
        ScrollViewReader { proxy in
            HStack(spacing: 0) {
                titles
                .overlay(alignment: .bottom) { LibraryWindowFailure(model: model, list: list) }
                if LetterBar.worthwhile(list.letters) {
                    LetterBar(letters: list.letters) { group in
                        #if os(macOS)
                        proxy.scrollTo(group.start, anchor: .top)
                        #else
                        scroll.jump(to: group.start)
                        #endif
                    }.padding(.trailing, 8)
                }
            }
            .onChange(of: list.query) {
                #if os(macOS)
                proxy.scrollTo("top", anchor: .top)
                #else
                scroll.reset()
                #endif
            }
        }
        .navigationTitle("Titel")
        #if os(tvOS)
        // Beside the letters, the list would leave the bar's title behind its rows.
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .measured("tracks-" + orderName, when: list.filled && list.query == order.query)
        .shows(order.query, in: list, model: model)
        #if os(macOS)
        .toolbar { ToolbarItem { Button { Task { await list.refresh(model) } } label: { Image(systemName: "arrow.clockwise") }.accessibilityLabel("Titel aktualisieren") } }
        #endif
    }
    #if os(macOS)
    private var titles: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                header.padding(.bottom, 20)
                if list.count > 0 { ForEach(0..<list.count, id: \.self) { row($0) } } else { state }
            }.padding(margin).frame(maxWidth: 1600).frame(maxWidth: .infinity).id("top")
        }
    }
    #else
    private var titles: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header.padding(.bottom, 20)
                if list.count > 0 { TVLines(count: list.count, height: rowHeight, scroll: scroll) { row($0) } } else { state }
            }.padding(margin).coordinateSpace(.named(TVLinesScroll.page))
        }.follows(scroll)
    }
    #endif
    private func row(_ row: Int) -> some View {
        LibrarySlot(model: model, list: list, row: row) { track in
            TrackRow(model: model, track: track) { Task { await model.playTitles(from: row) } }
        } placeholder: {
            HStack(spacing: 16) {
                RoundedRectangle(cornerRadius: 8).fill(.quaternary).frame(width: 56, height: 56)
                Capsule().fill(.quaternary).frame(width: 220, height: 12)
            }.padding(8)
        }.frame(minHeight: rowHeight, alignment: .leading)
    }
    private var header: some View {
        HStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Titel").desktopScaledFont(30, weight: .bold, fallback: .title2).accessibilityAddTraits(.isHeader)
                if list.phase == .ready {
                    Text(CollectionSummary.tracks(list.count)).desktopScaledFont(17, fallback: .subheadline).foregroundStyle(.secondary)
                        .accessibilityIdentifier("titles-count")
                }
            }
            Spacer()
            Button("Abspielen", systemImage: "play.fill") { Task { await model.playTitles(from: 0) } }.accessibilityIdentifier("tracks-play")
            Button("Zufall", systemImage: "shuffle") { Task { await model.shuffleTitles() } }.accessibilityIdentifier("tracks-shuffle")
            Picker("Sortieren", selection: $orderName) {
                ForEach(LibraryTrackOrder.allCases) { Text($0.label).tag($0.rawValue) }
            }.pickerStyle(.menu).fixedSize().accessibilityIdentifier("tracks-sort")
        }.disabled(list.phase == .idle)
    }
    @ViewBuilder private var state: some View {
        switch list.phase {
        case _ where model.librarySource == nil && !model.connecting:
            ContentUnavailableView("Mit diesem Server nicht verfügbar", systemImage: "music.note", description: Text("Alle Titel als Liste brauchen Server 1.15 oder neuer."))
        case .ready: ContentUnavailableView("Noch keine Titel", systemImage: "music.note", description: Text("Füge im Web Musik hinzu. Sie erscheint dann hier."))
        case .failed(let message):
            ContentUnavailableView {
                Label("Titel konnten nicht geladen werden", systemImage: "exclamationmark.triangle")
            } description: { Text(message) } actions: {
                Button("Erneut laden", systemImage: "arrow.clockwise") { Task { await list.tryAgain(order.query, model: model) } }
            }
        default: ProgressView("Titel werden geladen …").frame(maxWidth: .infinity).padding(40)
        }
    }
}
#endif
