import SwiftUI
import YTMDLCore

#if !os(tvOS)
/// What the settings say about the copy of the library on this device.
struct LocalLibrarySettings: View {
    let library: LocalLibrary
    var body: some View {
        Group {
            LabeledContent("Stand") { Text(LocalLibraryText.state(library)).multilineTextAlignment(.trailing) }
                .accessibilityIdentifier("local-library-state")
            if library.phase == .copying { LocalLibraryProgress(library: library) }
            if let info = library.info {
                LabeledContent("Inhalt", value: LocalLibraryText.content(info))
                LabeledContent("Speicherbedarf", value: ByteCountFormatter.string(fromByteCount: info.bytes, countStyle: .file))
                if info.seconds >= 1 { LabeledContent("Dauer des ersten Abgleichs", value: LocalLibraryText.duration(info.seconds)) }
                LabeledContent("Suchzeit", value: LocalLibraryText.search(library.searchTimes)).accessibilityIdentifier("local-library-search-time")
            }
            if ![.off, .copying, .checking, .removing].contains(library.phase) {
                Button(library.info == nil ? "Jetzt laden" : "Jetzt abgleichen", systemImage: "arrow.triangle.2.circlepath") { library.sync(insist: true) }
                    .accessibilityIdentifier("local-library-sync")
            }
            Text("Ein Verzeichnis aller Künstler, Alben und Titel, das die App aktuell hält. Daraus kommen die Listen deiner Bibliothek. Musik und Cover gehören nicht dazu. Beim Abmelden wird es gelöscht.")
                .font(.footnote).foregroundStyle(.secondary)
        }
    }
}

/// A quiet line on the library page until the first copy is complete. The page
/// works meanwhile, its lists come from the server.
struct LocalLibraryNotice: View {
    let library: LocalLibrary
    var body: some View {
        if library.info == nil, library.phase == .copying || library.phase == .waiting {
            VStack(alignment: .leading, spacing: 8) {
                if library.phase == .waiting {
                    Text("Der Datensparmodus ist aktiv. Das Verzeichnis deiner Bibliothek wird später auf dieses Gerät geladen.")
                        .font(.footnote).foregroundStyle(.secondary)
                    Button("Jetzt laden") { library.sync(insist: true) }.font(.footnote.weight(.semibold)).frame(minHeight: 44)
                        .accessibilityIdentifier("local-library-insist")
                } else {
                    Text("Bibliothek wird auf dieses Gerät geladen. Du kannst sie schon benutzen.").font(.footnote).foregroundStyle(.secondary)
                    LocalLibraryProgress(library: library)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .contain).accessibilityIdentifier("local-library-notice")
        }
    }
}

private struct LocalLibraryProgress: View {
    let library: LocalLibrary
    var body: some View {
        ProgressView(value: library.progress) { EmptyView() } currentValueLabel: {
            Text(LocalLibraryText.content(library.copied)).monospacedDigit()
        }
        .accessibilityLabel("Fortschritt")
    }
}
#endif

enum LocalLibraryText {
    static func number(_ value: Int) -> String { value.formatted(.number.locale(GermanDates.locale)) }
    @MainActor static func state(_ library: LocalLibrary) -> String {
        switch library.phase {
        case .off: return "Mit diesem Server nicht verfügbar"
        case .waiting: return "Wartet wegen Datensparmodus"
        case .copying: return "Wird geladen"
        case .checking: return "Wird abgeglichen"
        case .removing: return "Wird beim Abmelden gelöscht"
        case .failed(let message): return message
        case .ready:
            guard let checked = library.info?.checked else { return "Aktuell" }
            return Date.now.timeIntervalSince(checked) < 60 ? "Aktuell" : "Aktuell, zuletzt geprüft " + GermanDates.relative(checked)
        }
    }
    static func search(_ times: SearchTimes) -> String {
        guard let usual = times.median, let longest = times.longest else { return "Noch nicht gemessen" }
        return "\(usual) ms, längste \(longest) ms"
    }
    static func content(_ info: LibraryCopyInfo) -> String {
        "\(number(info.tracks)) Titel · \(number(info.releases)) Alben · \(number(info.artists)) Künstler"
    }
    static func duration(_ seconds: Double) -> String {
        let whole = Int(seconds.rounded())
        return whole < 60 ? "\(whole) Sek." : "\(whole / 60) Min. \(whole % 60) Sek."
    }
}
