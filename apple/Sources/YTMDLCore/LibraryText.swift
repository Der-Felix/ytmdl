import Foundation

/// Names as the server compares them: what `library_fold` and
/// `library_sort_key` of its database do (migration 28). Both sides test against
/// backend/internal/database/repository/testdata/library_fold.json.
public enum LibraryText {
    /// Case, accents, typographic quotes and runs of white space do not matter.
    /// Other scripts are kept.
    public static func fold(_ value: String) -> String {
        if value.utf8.allSatisfy({ $0 < 0x80 }) { return foldASCII(value) }
        // First, because the compatibility form would make a blank of the acute accent.
        let quoted = scalars(value) { $0 == "´" || $0 == "`" ? "'" : nil }
        var folded = ""
        for scalar in quoted.decomposedStringWithCompatibilityMapping.unicodeScalars where !(0x300...0x36f).contains(scalar.value) {
            // One letter at a time: no special form at the end of a Greek word.
            for lower in scalar.properties.lowercaseMapping.unicodeScalars { folded += replacement(lower) ?? String(lower) }
        }
        return blanks(folded.precomposedStringWithCanonicalMapping)
    }
    private static func replacement(_ scalar: Unicode.Scalar) -> String? {
        switch scalar {
        case "ø": "o"
        case "ł": "l"
        case "đ", "ð": "d"
        case "ı": "i"
        case "’", "‘", "ʼ": "'"
        case "‐", "‑", "‒", "–", "—", "−": "-"
        case "“", "”", "„", "«", "»": "\""
        case "ß": "ss"
        case "æ": "ae"
        case "œ": "oe"
        case "þ": "th"
        default: nil
        }
    }
    private static func scalars(_ value: String, _ replace: (Unicode.Scalar) -> Unicode.Scalar?) -> String {
        var result = String.UnicodeScalarView()
        for scalar in value.unicodeScalars { result.append(replace(scalar) ?? scalar) }
        return String(result)
    }
    /// Most names; a library has hundreds of thousands.
    private static func foldASCII(_ value: String) -> String {
        var bytes: [UInt8] = []
        bytes.reserveCapacity(value.utf8.count)
        for byte in value.utf8 {
            switch byte {
            case 0x20, 0x09...0x0d: if bytes.last != 0x20 && !bytes.isEmpty { bytes.append(0x20) }
            case 0x41...0x5a: bytes.append(byte + 0x20)
            case 0x60: bytes.append(0x27)
            default: bytes.append(byte)
            }
        }
        if bytes.last == 0x20 { bytes.removeLast() }
        return String(decoding: bytes, as: UTF8.self)
    }
    /// The database's `\s` is white space of ASCII only.
    private static func blanks(_ value: String) -> String {
        var bytes: [UInt8] = []
        bytes.reserveCapacity(value.utf8.count)
        for byte in value.utf8 {
            if byte == 0x20 || (0x09...0x0d).contains(byte) { if bytes.last != 0x20 && !bytes.isEmpty { bytes.append(0x20) } } else { bytes.append(byte) }
        }
        if bytes.last == 0x20 { bytes.removeLast() }
        return String(decoding: bytes, as: UTF8.self)
    }

    // MARK: Sort keys

    /// What artists are sorted by, from a folded name.
    public static func artistKey(_ folded: String) -> String { key(folded, ["the", "die", "der", "das", "les", "la", "le", "el"]) }
    /// What albums and titles are sorted by, from a folded name.
    public static func titleKey(_ folded: String) -> String { key(folded, ["the"]) }
    private static func key(_ folded: String, _ articles: [String]) -> String {
        let all = Array(folded.unicodeScalars)
        var rest = all.drop { !isLetterOrDigit($0) }
        for article in articles {
            let word = Array(article.unicodeScalars)
            guard rest.starts(with: word), rest.dropFirst(word.count).first == " " else { continue }
            let name = rest.dropFirst(word.count + 1).drop { !isLetterOrDigit($0) }
            if !name.isEmpty { rest = name }
            break
        }
        guard !rest.isEmpty else { return cut([" "] + all) }
        var key: [Unicode.Scalar] = []
        var index = rest.startIndex
        while index < rest.endIndex {
            guard isDigit(rest[index]) else { key.append(rest[index]); index += 1; continue }
            let end = rest[index...].firstIndex { !isDigit($0) } ?? rest.endIndex
            // Ten digits at least, and none of the zeros before more than that.
            let number = rest[index..<end].drop { $0 == "0" }
            key += Array(repeating: "0", count: max(0, 10 - number.count)) + number
            index = end
        }
        return cut(key)
    }
    private static func cut(_ scalars: [Unicode.Scalar]) -> String {
        var view = String.UnicodeScalarView()
        view.append(contentsOf: scalars.prefix(200))
        return String(view)
    }
    private static func isDigit(_ scalar: Unicode.Scalar) -> Bool { (48...57).contains(scalar.value) }
    private static func isLetterOrDigit(_ scalar: Unicode.Scalar) -> Bool { isDigit(scalar) || scalar.properties.isAlphabetic }
}
