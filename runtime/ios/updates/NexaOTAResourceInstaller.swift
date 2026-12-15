#if NEXA_ENABLE_OTA_STORE
import CryptoKit
import Foundation
import SwiftUI

/// A durable, content-addressed resource set owned by one verified bundle.
/// The caller binds this value to the mounted runtime through SwiftUI's
/// environment; it never replaces another slot's files in place.
struct NexaOTAInstalledResourceSet: Sendable {
    let artifactDigest: Data
    let slot: NexaUpdateSlot
    let releaseSequence: UInt64
    private let files: [String: URL]
    private let digests: [String: (byteLength: UInt64, sha256: Data)]

    init(
        artifactDigest: Data,
        slot: NexaUpdateSlot,
        releaseSequence: UInt64,
        files: [String: URL],
        digests: [String: (byteLength: UInt64, sha256: Data)]
    ) {
        self.artifactDigest = artifactDigest
        self.slot = slot
        self.releaseSequence = releaseSequence
        self.files = files
        self.digests = digests
    }

    func url(for id: String) -> URL? { files[id] }
    var resourceIDs: [String] { files.keys.sorted() }
    var portableResolverFiles: [String: (url: URL, byteLength: UInt64, sha256: Data)] {
        Dictionary(uniqueKeysWithValues: files.compactMap { entry in
            guard let digest = digests[entry.key] else { return nil }
            return (entry.key, (url: entry.value, byteLength: digest.byteLength, sha256: digest.sha256))
        })
    }
}

private struct NexaOTAResourceSetEnvironmentKey: EnvironmentKey {
    static let defaultValue: NexaOTAInstalledResourceSet? = nil
}

extension EnvironmentValues {
    var nexaOTAResources: NexaOTAInstalledResourceSet? {
        get { self[NexaOTAResourceSetEnvironmentKey.self] }
        set { self[NexaOTAResourceSetEnvironmentKey.self] = newValue }
    }
}

enum NexaOTAResourceInstallError: Error, Sendable, Equatable, CustomStringConvertible {
    case invalidSelection
    case excessiveCount
    case excessiveBytes
    case emptyIdentifier
    case duplicateIdentifier
    case digestMismatch(String)
    case corruptExistingSet
    case invalidContentCatalog(String)
    case filesystem(String)

    var description: String {
        switch self {
        case .invalidSelection: "invalid resource-set selection"
        case .excessiveCount: "resource count exceeds the bounded catalog limit"
        case .excessiveBytes: "resource bytes exceed the bounded catalog limit"
        case .emptyIdentifier: "resource identifier is empty"
        case .duplicateIdentifier: "resource identifier is duplicated"
        case .digestMismatch(let id): "resource digest mismatch for \(id)"
        case .corruptExistingSet: "an existing content-addressed resource set is corrupt"
        case .invalidContentCatalog(let id): "content catalog failed validation for \(id)"
        case .filesystem(let reason): "resource storage failed: \(reason)"
        }
    }
}

/// Installs verified NXRS entries into immutable app-private directories.
/// Resource IDs are mapped to hashed filenames, so IDs never become paths.
/// Each whole set is published by one directory rename after all bytes and
/// its manifest have been written. A failed candidate therefore cannot
/// partially overwrite the resource set used by a healthy slot.
actor NexaOTAResourceInstaller {
    private let root: URL

    init(privateDirectory: URL) {
        root = privateDirectory
            .appendingPathComponent("Nexa", isDirectory: true)
            .appendingPathComponent("Resources", isDirectory: true)
            .appendingPathComponent("v1", isDirectory: true)
    }

    func install(
        _ resources: [NexaUpdateResource],
        for selection: NexaUpdateSelection
    ) async throws -> NexaOTAInstalledResourceSet {
        let root = self.root
        return try await Task.detached(priority: .utility) {
            try Self.installSynchronously(resources, selection: selection, root: root)
        }.value
    }

    /// Old sets are only caches: a future startup can re-copy the selected
    /// bundle's verified bytes from InstallStore. Prune after a successful
    /// mount, retaining exactly that set. Never call this between a failed
    /// candidate mount and its recovery selection.
    func prune(keeping artifactDigest: Data) async throws {
        guard artifactDigest.count == 32 else { throw NexaOTAResourceInstallError.invalidSelection }
        let root = self.root
        let keepName = Self.hex(artifactDigest)
        try await Task.detached(priority: .utility) {
            let manager = FileManager.default
            guard manager.fileExists(atPath: root.path) else { return }
            do {
                for child in try manager.contentsOfDirectory(at: root, includingPropertiesForKeys: nil) {
                    guard child.lastPathComponent != keepName else { continue }
                    try manager.removeItem(at: child)
                }
            } catch {
                throw NexaOTAResourceInstallError.filesystem(String(describing: error))
            }
        }.value
    }

    private struct Manifest: Codable, Equatable {
        struct Entry: Codable, Equatable {
            let id: String
            let file: String
            let size: UInt64
            let digest: String
        }

        let format: UInt32
        let artifactDigest: String
        let entries: [Entry]
    }

    private static let maximumResources = 65_536
    private static let maximumResourceBytes: UInt64 = 256 * 1024 * 1024
    private static let manifestName = ".nexa-resources-v1.json"

    private static func installSynchronously(
        _ resources: [NexaUpdateResource],
        selection: NexaUpdateSelection,
        root: URL
    ) throws -> NexaOTAInstalledResourceSet {
        guard selection.artifactDigest.count == 32,
              selection.releaseSequence > 0 else {
            throw NexaOTAResourceInstallError.invalidSelection
        }
        guard resources.count <= maximumResources else {
            throw NexaOTAResourceInstallError.excessiveCount
        }

        var totalBytes: UInt64 = 0
        var seen = Set<String>()
        var entries: [Manifest.Entry] = []
        entries.reserveCapacity(resources.count)
        for resource in resources {
            guard !resource.id.isEmpty else { throw NexaOTAResourceInstallError.emptyIdentifier }
            guard seen.insert(resource.id).inserted else {
                throw NexaOTAResourceInstallError.duplicateIdentifier
            }
            let byteCount = UInt64(resource.data.count)
            let (nextTotal, overflow) = totalBytes.addingReportingOverflow(byteCount)
            guard !overflow, nextTotal <= maximumResourceBytes else {
                throw NexaOTAResourceInstallError.excessiveBytes
            }
            totalBytes = nextTotal
            let digest = Data(SHA256.hash(data: resource.data))
            entries.append(Manifest.Entry(
                id: resource.id,
                file: fileName(for: resource.id),
                size: byteCount,
                digest: hex(digest)
            ))
        }
        entries.sort { $0.id.utf8.lexicographicallyPrecedes($1.id.utf8) }
        let manifest = Manifest(
            format: 1,
            artifactDigest: hex(selection.artifactDigest),
            entries: entries
        )
        let target = root.appendingPathComponent(manifest.artifactDigest, isDirectory: true)
        let urls = Dictionary(uniqueKeysWithValues: entries.map { entry in
            (entry.id, target.appendingPathComponent(entry.file, isDirectory: false))
        })
        let digests: [String: (byteLength: UInt64, sha256: Data)] = Dictionary(uniqueKeysWithValues: entries.map { entry in
            (entry.id, (byteLength: entry.size, sha256: Self.data(hex: entry.digest)))
        })

        let manager = FileManager.default
        do {
            try manager.createDirectory(at: root, withIntermediateDirectories: true)
            if manager.fileExists(atPath: target.path) {
                try validateExistingSet(target, expected: manifest, resources: resources)
                return NexaOTAInstalledResourceSet(
                    artifactDigest: selection.artifactDigest,
                    slot: selection.slot,
                    releaseSequence: selection.releaseSequence,
                    files: urls,
                    digests: digests
                )
            }

            let staging = root.appendingPathComponent(".staging-\(UUID().uuidString)", isDirectory: true)
            try manager.createDirectory(at: staging, withIntermediateDirectories: false)
            defer { try? manager.removeItem(at: staging) }

            let sourceByID = Dictionary(uniqueKeysWithValues: resources.map { ($0.id, $0.data) })
            for entry in entries {
                guard let data = sourceByID[entry.id] else {
                    throw NexaOTAResourceInstallError.corruptExistingSet
                }
                try data.write(to: staging.appendingPathComponent(entry.file), options: .atomic)
            }
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys]
            try encoder.encode(manifest).write(
                to: staging.appendingPathComponent(manifestName),
                options: .atomic
            )

            do {
                try manager.moveItem(at: staging, to: target)
            } catch {
                // Another host process may have published the same immutable
                // artifact directory. Accept it only after full validation.
                guard manager.fileExists(atPath: target.path) else { throw error }
                try validateExistingSet(target, expected: manifest, resources: resources)
            }
            return NexaOTAInstalledResourceSet(
                artifactDigest: selection.artifactDigest,
                slot: selection.slot,
                releaseSequence: selection.releaseSequence,
                files: urls,
                digests: digests
            )
        } catch let error as NexaOTAResourceInstallError {
            throw error
        } catch {
            throw NexaOTAResourceInstallError.filesystem(String(describing: error))
        }
    }

    private static func validateExistingSet(
        _ directory: URL,
        expected: Manifest,
        resources: [NexaUpdateResource]
    ) throws {
        let manifestURL = directory.appendingPathComponent(manifestName)
        guard let data = try? Data(contentsOf: manifestURL),
              let actual = try? JSONDecoder().decode(Manifest.self, from: data),
              actual == expected else {
            throw NexaOTAResourceInstallError.corruptExistingSet
        }
        let sourceByID = Dictionary(uniqueKeysWithValues: resources.map { ($0.id, $0.data) })
        for entry in expected.entries {
            let file = directory.appendingPathComponent(entry.file)
            guard let actualData = try? Data(contentsOf: file),
                  let sourceData = sourceByID[entry.id],
                  actualData == sourceData,
                  UInt64(actualData.count) == entry.size,
                  hex(Data(SHA256.hash(data: actualData))) == entry.digest else {
                throw NexaOTAResourceInstallError.corruptExistingSet
            }
        }
    }

    private static func fileName(for id: String) -> String {
        hex(Data(SHA256.hash(data: Data(id.utf8)))) + ".bin"
    }

    private static func hex(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private static func data(hex: String) -> Data {
        var result = Data()
        result.reserveCapacity(hex.count / 2)
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            if let byte = UInt8(hex[index..<next], radix: 16) { result.append(byte) }
            index = next
        }
        return result
    }
}

// MARK: - Bounded content catalogs (translations / theme tokens)

/// Descriptor mirror used by the OTA layer; hosts map the portable
/// decoder's `NexaPortableResourceDescriptor` into this shape.
struct NexaOTAContentCatalogDescriptor: Sendable, Equatable {
    let mediaType: String
    let byteLength: UInt64
    let sha256: Data
}

/// Bounded JSON catalog kinds. Mirrors nexa-program's media-type constants
/// and caps exactly; see NexaPortableContentCatalogParser for the grammar.
struct NexaOTAContentKind: Sendable, Equatable {
    let mediaType: String
    let jsonKind: String
    let qualifierKey: String
    let entriesKey: String

    static let strings = NexaOTAContentKind(
        mediaType: "application/x-nexa-strings+json",
        jsonKind: "strings", qualifierKey: "locale", entriesKey: "entries")
    static let theme = NexaOTAContentKind(
        mediaType: "application/x-nexa-theme+json",
        jsonKind: "theme", qualifierKey: "name", entriesKey: "tokens")

    static func forMediaType(_ mediaType: String) -> NexaOTAContentKind? {
        if mediaType == strings.mediaType { return strings }
        if mediaType == theme.mediaType { return theme }
        return nil
    }
}

struct NexaOTAContentCatalog: Sendable, Equatable {
    let resourceID: String
    let kind: NexaOTAContentKind
    let qualifier: String
    let entries: [String: String]

    func value(forKey key: String) -> String? { entries[key] }
}

/// Immutable catalog set scoped to one selected artifact.
struct NexaOTAContentCatalogSet: Sendable {
    let artifactDigest: Data
    private let catalogsByID: [String: NexaOTAContentCatalog]
    /// Session host locale for deterministic string-catalog preference
    /// (exact, then language-prefix, then first-wins). Empty = first-wins.
    let preferredLocale: String

    init(artifactDigest: Data, catalogsByID: [String: NexaOTAContentCatalog], preferredLocale: String = "") {
        self.artifactDigest = artifactDigest
        self.catalogsByID = catalogsByID
        self.preferredLocale = preferredLocale
    }

    static let empty = NexaOTAContentCatalogSet(artifactDigest: Data(), catalogsByID: [:])
    var resourceIDs: [String] { catalogsByID.keys.sorted() }
    func catalog(for resourceID: String) -> NexaOTAContentCatalog? { catalogsByID[resourceID] }
    func value(resourceID: String, key: String) -> String? {
        catalogsByID[resourceID]?.entries[key]
    }

    /// String catalogs in resolution order: exact locale match first, then
    /// language-prefix matches, then first-wins fallback; resource id
    /// breaks ties inside each rank.
    var orderedStringCatalogIDs: [String] {
        resourceIDs
            .filter { catalogsByID[$0]?.kind == .strings }
            .sorted {
                let leftRank = NexaPortableLocalePreference.rank(
                    catalogLocale: catalogsByID[$0]?.qualifier ?? "", preferredLocale: preferredLocale)
                let rightRank = NexaPortableLocalePreference.rank(
                    catalogLocale: catalogsByID[$1]?.qualifier ?? "", preferredLocale: preferredLocale)
                return leftRank != rightRank ? leftRank < rightRank : $0 < $1
            }
    }

    /// Kind-scoped lookups across this artifact's catalogs only, in
    /// locale-preference order (see `orderedStringCatalogIDs`), so
    /// resolution is deterministic regardless of dictionary order.
    func stringValue(forKey key: String) -> String? {
        for resourceID in orderedStringCatalogIDs {
            guard let catalog = catalogsByID[resourceID],
                  let value = catalog.entries[key] else { continue }
            return value
        }
        return nil
    }

    /// `catalog[key] ?? fallback` — the fallback is the compiled constant.
    func localizedText(_ key: String, fallback: String) -> String {
        stringValue(forKey: key) ?? fallback
    }

    func themeValue(forToken token: String) -> String? {
        for resourceID in resourceIDs {
            guard let catalog = catalogsByID[resourceID], catalog.kind == .theme,
                  let value = catalog.entries[token] else { continue }
            return value
        }
        return nil
    }

    func themeColor(forToken token: String) -> NexaPortableThemeColor? {
        themeValue(forToken: token).flatMap(NexaPortableThemeColor.init(hexString:))
    }
}

extension NexaOTAContentCatalogSet {
    /// Bridge into the portable renderer's per-artifact resolver. Entries
    /// merge first-wins in sorted resource-id order per kind; parsing already
    /// happened at install/startup, so this is a dictionary copy, not a parse.
    var portableResolver: NexaPortableContentCatalogResolver {
        var strings: [String: String] = [:]
        var theme: [String: String] = [:]
        // Strings merge first-wins in locale-preference order; theme keeps
        // sorted resource-id order (theme names are not locales).
        for resourceID in orderedStringCatalogIDs {
            guard let catalog = catalog(for: resourceID) else { continue }
            for (key, value) in catalog.entries where strings[key] == nil { strings[key] = value }
        }
        for resourceID in resourceIDs {
            guard let catalog = catalog(for: resourceID), catalog.kind == .theme else { continue }
            for (key, value) in catalog.entries where theme[key] == nil { theme[key] = value }
        }
        return NexaPortableContentCatalogResolver(
            artifactDigest: artifactDigest, stringsByKey: strings, themeByToken: theme)
    }
}

enum NexaOTAContentCatalogError: Error, Sendable, Equatable {
    case empty
    case oversized
    case invalidUTF8
    case malformedJSON
    case duplicateKey
    case unknownOrMissingField
    case wrongKind
    case emptyEntries
    case entryLimit
    case keyLimit
    case valueLimit
    case unsupportedMediaType
}

/// Strict bounded parser for the two catalog shapes:
/// strings `{"format":1,"kind":"strings","locale":..,"entries":{..}}` and
/// theme `{"format":1,"kind":"theme","name":..,"tokens":{..}}`.
/// Foundation's JSON parsers silently keep the last duplicate key, so this
/// parser rejects duplicates at every level, unknown fields, trailing
/// data, unescaped controls, and lone surrogates. Caps mirror
/// nexa-program: 1 MiB, 8192 entries, 256-byte keys, 4096-byte values.
enum NexaOTAContentCatalogParser {
    static let maximumBytes = 1024 * 1024
    static let maximumEntries = 8192
    static let maximumKeyBytes = 256
    static let maximumValueBytes = 4096

    static func parse(resourceID: String, mediaType: String, data: Data) throws -> NexaOTAContentCatalog {
        guard let kind = NexaOTAContentKind.forMediaType(mediaType) else {
            throw NexaOTAContentCatalogError.unsupportedMediaType
        }
        guard !data.isEmpty else { throw NexaOTAContentCatalogError.empty }
        guard data.count <= maximumBytes else { throw NexaOTAContentCatalogError.oversized }
        guard let text = String(data: data, encoding: .utf8) else {
            throw NexaOTAContentCatalogError.invalidUTF8
        }
        var cursor = Cursor(text: text)
        let (qualifier, entries) = try cursor.parseCatalog(kind: kind)
        return NexaOTAContentCatalog(resourceID: resourceID, kind: kind, qualifier: qualifier, entries: entries)
    }

    private struct Cursor {
        let characters: [Character]
        var index = 0

        init(text: String) { characters = Array(text) }

        mutating func parseCatalog(kind: NexaOTAContentKind) throws -> (String, [String: String]) {
            var format: String?
            var jsonKind: String?
            var locale: String?
            var themeName: String?
            var entries: [String: String]?
            var tokens: [String: String]?
            var seen = Set<String>()
            try skipWhitespace()
            try expect("{")
            try skipWhitespace()
            if try peek() == "}" { throw NexaOTAContentCatalogError.unknownOrMissingField }
            while true {
                try skipWhitespace()
                let key = try parseString()
                guard seen.insert(key).inserted else { throw NexaOTAContentCatalogError.duplicateKey }
                try skipWhitespace()
                try expect(":")
                try skipWhitespace()
                switch key {
                case "format": format = try parseNumberToken()
                case "kind": jsonKind = try parseString()
                // Both spellings parse here; the kind check below selects
                // the required pair so a mismatched catalog reports wrongKind.
                case "locale": locale = try parseString()
                case "name": themeName = try parseString()
                case "entries": entries = try parseEntries()
                case "tokens": tokens = try parseEntries()
                default: throw NexaOTAContentCatalogError.unknownOrMissingField
                }
                try skipWhitespace()
                let separator = try next()
                if separator == "," { continue }
                if separator == "}" { break }
                throw NexaOTAContentCatalogError.malformedJSON
            }
            try skipWhitespace()
            guard index == characters.count else { throw NexaOTAContentCatalogError.malformedJSON }
            guard format == "1" else { throw NexaOTAContentCatalogError.unknownOrMissingField }
            guard let jsonKind else { throw NexaOTAContentCatalogError.unknownOrMissingField }
            guard jsonKind == kind.jsonKind else { throw NexaOTAContentCatalogError.wrongKind }
            let qualifier: String?
            let selectedEntries: [String: String]?
            if kind == .strings {
                guard themeName == nil, tokens == nil else {
                    throw NexaOTAContentCatalogError.unknownOrMissingField
                }
                qualifier = locale
                selectedEntries = entries
            } else {
                guard locale == nil, entries == nil else {
                    throw NexaOTAContentCatalogError.unknownOrMissingField
                }
                qualifier = themeName
                selectedEntries = tokens
            }
            guard let qualifier, !qualifier.isEmpty,
                  qualifier.utf8.count <= 64,
                  !qualifier.unicodeScalars.contains(where: { $0.value < 0x20 }) else {
                throw NexaOTAContentCatalogError.unknownOrMissingField
            }
            guard let entries = selectedEntries else { throw NexaOTAContentCatalogError.unknownOrMissingField }
            guard !entries.isEmpty else { throw NexaOTAContentCatalogError.emptyEntries }
            return (qualifier, entries)
        }

        mutating func parseEntries() throws -> [String: String] {
            var entries: [String: String] = [:]
            try expect("{")
            try skipWhitespace()
            if try peek() == "}" {
                index += 1
                return entries
            }
            while true {
                try skipWhitespace()
                let key = try parseString()
                guard !key.isEmpty,
                      !key.unicodeScalars.contains(where: { $0.value < 0x20 }) else {
                    throw NexaOTAContentCatalogError.keyLimit
                }
                guard key.utf8.count <= NexaOTAContentCatalogParser.maximumKeyBytes else {
                    throw NexaOTAContentCatalogError.keyLimit
                }
                guard entries[key] == nil else { throw NexaOTAContentCatalogError.duplicateKey }
                guard entries.count < NexaOTAContentCatalogParser.maximumEntries else {
                    throw NexaOTAContentCatalogError.entryLimit
                }
                try skipWhitespace()
                try expect(":")
                try skipWhitespace()
                let value = try parseString()
                guard value.utf8.count <= NexaOTAContentCatalogParser.maximumValueBytes else {
                    throw NexaOTAContentCatalogError.valueLimit
                }
                entries[key] = value
                try skipWhitespace()
                let separator = try next()
                if separator == "," { continue }
                if separator == "}" { return entries }
                throw NexaOTAContentCatalogError.malformedJSON
            }
        }

        mutating func parseNumberToken() throws -> String {
            let start = index
            while index < characters.count, characters[index].isNumber || "-+.eE".contains(characters[index]) {
                index += 1
            }
            guard index > start else { throw NexaOTAContentCatalogError.malformedJSON }
            return String(characters[start..<index])
        }

        mutating func parseString() throws -> String {
            try expect("\"")
            var result = ""
            while true {
                guard index < characters.count else { throw NexaOTAContentCatalogError.malformedJSON }
                let character = characters[index]
                index += 1
                if character == "\"" { return result }
                if character == "\\" {
                    result += try parseEscape()
                } else if character.unicodeScalars.contains(where: { $0.value < 0x20 }) {
                    throw NexaOTAContentCatalogError.malformedJSON
                } else {
                    result.append(character)
                }
            }
        }

        mutating func parseEscape() throws -> String {
            guard index < characters.count else { throw NexaOTAContentCatalogError.malformedJSON }
            let escaped = characters[index]
            index += 1
            switch escaped {
            case "\"", "\\", "/": return String(escaped)
            case "b": return "\u{8}"
            case "f": return "\u{c}"
            case "n": return "\n"
            case "r": return "\r"
            case "t": return "\t"
            case "u":
                let first = try parseHex4()
                if (0xD800...0xDBFF).contains(first) {
                    guard index + 1 < characters.count, characters[index] == "\\", characters[index + 1] == "u" else {
                        throw NexaOTAContentCatalogError.malformedJSON
                    }
                    index += 2
                    let second = try parseHex4()
                    guard (0xDC00...0xDFFF).contains(second),
                          let scalar = UnicodeScalar(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)) else {
                        throw NexaOTAContentCatalogError.malformedJSON
                    }
                    return String(Character(scalar))
                }
                guard !(0xDC00...0xDFFF).contains(first), let scalar = UnicodeScalar(first) else {
                    throw NexaOTAContentCatalogError.malformedJSON
                }
                return String(Character(scalar))
            default:
                throw NexaOTAContentCatalogError.malformedJSON
            }
        }

        mutating func parseHex4() throws -> UInt32 {
            guard index + 4 <= characters.count else { throw NexaOTAContentCatalogError.malformedJSON }
            var value: UInt32 = 0
            for _ in 0..<4 {
                let character = characters[index]
                index += 1
                guard character.isASCII, let digit = character.hexDigitValue else {
                    throw NexaOTAContentCatalogError.malformedJSON
                }
                value = value * 16 + UInt32(digit)
            }
            return value
        }

        mutating func skipWhitespace() throws {
            while index < characters.count, characters[index] == " " || characters[index] == "\t" || characters[index] == "\n" || characters[index] == "\r" {
                index += 1
            }
        }

        func peek() throws -> Character {
            guard index < characters.count else { throw NexaOTAContentCatalogError.malformedJSON }
            return characters[index]
        }

        mutating func next() throws -> Character {
            let character = try peek()
            index += 1
            return character
        }

        mutating func expect(_ expected: Character) throws {
            guard try next() == expected else { throw NexaOTAContentCatalogError.malformedJSON }
        }
    }
}

/// Validates NXRS frame entries against program descriptors and parses
/// every content catalog. Any mismatch throws, so the startup bootstrap
/// rejects the whole candidate and rolls back to the previous artifact.
enum NexaOTAContentCatalogValidator {
    static func validatedCatalogs(
        artifactDigest: Data,
        descriptors: [String: NexaOTAContentCatalogDescriptor],
        resources: [NexaUpdateResource],
        hostLocale: String = ""
    ) throws -> NexaOTAContentCatalogSet {
        var byID: [String: NexaUpdateResource] = [:]
        for resource in resources {
            guard byID[resource.id] == nil else {
                throw NexaOTAResourceInstallError.duplicateIdentifier
            }
            byID[resource.id] = resource
        }
        var catalogs: [String: NexaOTAContentCatalog] = [:]
        for (identifier, descriptor) in descriptors {
            guard NexaOTAContentKind.forMediaType(descriptor.mediaType) != nil else { continue }
            guard let resource = byID[identifier] else {
                throw NexaOTAResourceInstallError.invalidContentCatalog(identifier)
            }
            let digest = Data(SHA256.hash(data: resource.data))
            guard UInt64(resource.data.count) == descriptor.byteLength,
                  digest == descriptor.sha256 else {
                throw NexaOTAResourceInstallError.invalidContentCatalog(identifier)
            }
            let catalog: NexaOTAContentCatalog
            do {
                catalog = try NexaOTAContentCatalogParser.parse(
                    resourceID: identifier, mediaType: descriptor.mediaType, data: resource.data)
            } catch {
                throw NexaOTAResourceInstallError.invalidContentCatalog(identifier)
            }
            guard catalogs[identifier] == nil else {
                throw NexaOTAResourceInstallError.duplicateIdentifier
            }
            catalogs[identifier] = catalog
        }
        return NexaOTAContentCatalogSet(
            artifactDigest: artifactDigest, catalogsByID: catalogs, preferredLocale: hostLocale)
    }
}

extension NexaOTAInstalledResourceSet {
    /// Reads and validates this set's content catalogs from its installed
    /// files. Call off the main actor (the installer already publishes via
    /// a detached utility task); throws on any descriptor/file mismatch.
    func contentCatalogs(
        descriptors: [String: NexaOTAContentCatalogDescriptor],
        hostLocale: String = ""
    ) throws -> NexaOTAContentCatalogSet {
        var resources: [NexaUpdateResource] = []
        resources.reserveCapacity(descriptors.count)
        for (identifier, descriptor) in descriptors {
            guard NexaOTAContentKind.forMediaType(descriptor.mediaType) != nil else { continue }
            guard let url = url(for: identifier),
                  let data = try? Data(contentsOf: url),
                  UInt64(data.count) == descriptor.byteLength,
                  digestsCheck(identifier: identifier, byteLength: descriptor.byteLength, sha256: descriptor.sha256) else {
                throw NexaOTAResourceInstallError.invalidContentCatalog(identifier)
            }
            resources.append(NexaUpdateResource(id: identifier, data: data))
        }
        return try NexaOTAContentCatalogValidator.validatedCatalogs(
            artifactDigest: artifactDigest, descriptors: descriptors, resources: resources,
            hostLocale: hostLocale)
    }

    private func digestsCheck(identifier: String, byteLength: UInt64, sha256: Data) -> Bool {
        portableResolverFiles[identifier].map {
            $0.byteLength == byteLength && $0.sha256 == sha256
        } ?? false
    }
}
#endif
