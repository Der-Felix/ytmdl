import Foundation
import SQLite3

// The system's SQLite with just what the copy of the library needs: prepared
// statements, transactions and errors that say what happened without naming a
// file. A connection belongs to one owner at a time; the owner sees to that.

public struct SQLiteError: Error, Equatable, Sendable {
    /// The primary result code, such as `SQLITE_FULL`.
    public let code: Int32
    /// The extended result code and SQLite's fixed English text for it.
    public let detail: String
    init(_ extended: Int32) {
        code = extended & 0xff
        detail = "\(extended) " + String(cString: sqlite3_errstr(extended))
    }
    /// The file is damaged or no database at all: only a new one helps.
    public var isDamage: Bool { code == SQLITE_CORRUPT || code == SQLITE_NOTADB }
    public var isFull: Bool { code == SQLITE_FULL }
}

final class SQLiteDatabase {
    private let handle: OpaquePointer
    private var statements: [String: SQLiteStatement] = [:]

    init(url: URL, readOnly: Bool = false) throws {
        var handle: OpaquePointer?
        // The owner serialises access, so SQLite's own locks are not needed.
        let flags = (readOnly ? SQLITE_OPEN_READONLY : SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE) | SQLITE_OPEN_NOMUTEX | SQLITE_OPEN_PRIVATECACHE
        let result = sqlite3_open_v2(url.path, &handle, flags, nil)
        guard result == SQLITE_OK, let handle else {
            sqlite3_close_v2(handle)
            throw SQLiteError(result)
        }
        self.handle = handle
        sqlite3_extended_result_codes(handle, 1)
        sqlite3_busy_timeout(handle, 5_000)
    }
    deinit {
        for statement in statements.values { statement.finalize() }
        sqlite3_close_v2(handle)
    }
    fileprivate func check(_ result: Int32) throws {
        guard result == SQLITE_OK || result == SQLITE_ROW || result == SQLITE_DONE else { throw SQLiteError(result) }
    }
    /// Runs one or more statements without parameters.
    func execute(_ sql: String) throws { try check(sqlite3_exec(handle, sql, nil, nil, nil)) }
    /// A statement, kept for the next time the same text is asked for.
    func statement(_ sql: String) throws -> SQLiteStatement {
        if let known = statements[sql] { known.reset(); return known }
        var pointer: OpaquePointer?
        try check(sqlite3_prepare_v3(handle, sql, -1, UInt32(SQLITE_PREPARE_PERSISTENT), &pointer, nil))
        guard let pointer else { throw SQLiteError(SQLITE_MISUSE) }
        let statement = SQLiteStatement(pointer, database: self)
        statements[sql] = statement
        return statement
    }
    func run(_ sql: String, _ values: [SQLiteValue] = []) throws {
        let statement = try statement(sql)
        defer { statement.reset() }
        try statement.bind(values)
        while try statement.step() {}
    }
    /// The first column of the first row.
    func number(_ sql: String, _ values: [SQLiteValue] = []) throws -> Int64? {
        let statement = try statement(sql)
        defer { statement.reset() }
        try statement.bind(values)
        return try statement.step() ? statement.int(0) : nil
    }
    func transaction<T>(_ body: () throws -> T) throws -> T {
        try execute("BEGIN IMMEDIATE")
        do {
            let value = try body()
            try execute("COMMIT")
            return value
        } catch {
            // Some errors have already rolled back; then this one fails harmlessly.
            try? execute("ROLLBACK")
            throw error
        }
    }
}

enum SQLiteValue: Equatable, Sendable {
    case null, int(Int64), text(String), blob(ArraySlice<UInt8>)
}

/// Stops being usable with its database, which finalizes it.
final class SQLiteStatement {
    private let pointer: OpaquePointer
    private unowned let database: SQLiteDatabase
    private static let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

    fileprivate init(_ pointer: OpaquePointer, database: SQLiteDatabase) { self.pointer = pointer; self.database = database }
    fileprivate func finalize() { sqlite3_finalize(pointer) }
    func reset() { sqlite3_reset(pointer) }

    func bind(_ values: [SQLiteValue]) throws {
        for (index, value) in values.enumerated() {
            let position = Int32(index + 1)
            let result: Int32 = switch value {
            case .null: sqlite3_bind_null(pointer, position)
            case .int(let number): sqlite3_bind_int64(pointer, position, number)
            case .text(let text): sqlite3_bind_text(pointer, position, text, -1, Self.transient)
            case .blob(let bytes): bytes.withUnsafeBytes { sqlite3_bind_blob(pointer, position, $0.baseAddress, Int32($0.count), Self.transient) }
            }
            try database.check(result)
        }
    }
    /// True while there is a row to read.
    func step() throws -> Bool {
        let result = sqlite3_step(pointer)
        if result == SQLITE_ROW { return true }
        guard result == SQLITE_DONE else { sqlite3_reset(pointer); throw SQLiteError(result) }
        return false
    }
    func isNull(_ column: Int32) -> Bool { sqlite3_column_type(pointer, column) == SQLITE_NULL }
    func isBlob(_ column: Int32) -> Bool { sqlite3_column_type(pointer, column) == SQLITE_BLOB }
    func int(_ column: Int32) -> Int64 { sqlite3_column_int64(pointer, column) }
    func text(_ column: Int32) -> String {
        guard let bytes = sqlite3_column_text(pointer, column) else { return "" }
        return String(cString: bytes)
    }
    /// The bytes of a text or a blob as they are stored; valid inside `body` only.
    func bytes<T>(_ column: Int32, _ body: (UnsafeRawBufferPointer) -> T) -> T {
        let start = sqlite3_column_blob(pointer, column)
        return body(UnsafeRawBufferPointer(start: start, count: start == nil ? 0 : Int(sqlite3_column_bytes(pointer, column))))
    }
}
