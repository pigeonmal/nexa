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
#endif
