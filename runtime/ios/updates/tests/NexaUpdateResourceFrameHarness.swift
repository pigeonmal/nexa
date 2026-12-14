import CryptoKit
import Foundation

@main
struct NexaUpdateResourceFrameHarness {
    static func main() async throws {
        let frame = encode([
            ("resource-10", Data("ten".utf8)),
            ("resource-2", Data("two".utf8)),
        ])
        let decoded = try NexaUpdateResourceFrame.decode(frame)
        guard decoded.map(\.id) == ["resource-10", "resource-2"],
              decoded.map(\.data) == [Data("ten".utf8), Data("two".utf8)] else {
            throw HarnessError.unexpectedDecodedResources
        }

        let emptyFrame = encode([])
        guard try NexaUpdateResourceFrame.decode(emptyFrame).isEmpty else {
            throw HarnessError.emptyFrameWasNotEmpty
        }

        var damagedDigest = frame
        damagedDigest[28] ^= 0x80
        try expectError(damagedDigest, .digestMismatch("resource-10"))

        var badReservedField = frame
        badReservedField[6] = 1
        try expectError(badReservedField, .nonzeroReservedField)

        try expectError(Data(frame.dropLast()), .lengthMismatch)

        let temporaryRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("nexa-resource-installer-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temporaryRoot) }
        let installer = NexaOTAResourceInstaller(privateDirectory: temporaryRoot)
        let candidateSelection = selection(digestByte: 1, slot: .candidate, sequence: 2)
        let candidateSet = try await installer.install(decoded, for: candidateSelection)
        guard candidateSet.resourceIDs == ["resource-10", "resource-2"],
              let candidateFile = candidateSet.url(for: "resource-10"),
              try Data(contentsOf: candidateFile) == Data("ten".utf8),
              candidateFile.path.hasPrefix(temporaryRoot.path) else {
            throw HarnessError.resourceSetWasNotInstalled
        }

        // A path-like ID is stored under a digest-derived basename.
        let pathLikeIDSet = try await installer.install(
            [NexaUpdateResource(id: "../outside", data: Data("safe".utf8))],
            for: selection(digestByte: 3, slot: .candidate, sequence: 3)
        )
        guard let pathLikeFile = pathLikeIDSet.url(for: "../outside"),
              pathLikeFile.path.hasPrefix(temporaryRoot.path) else {
            throw HarnessError.resourceIDEscapedDirectory
        }

        // A corrupted already-published content-addressed directory is never
        // silently overwritten or returned to the native renderer.
        try Data("bad".utf8).write(to: candidateFile, options: .atomic)
        do {
            _ = try await installer.install(decoded, for: candidateSelection)
            throw HarnessError.corruptSetWasAccepted
        } catch let error as NexaOTAResourceInstallError {
            guard error == .corruptExistingSet else { throw HarnessError.wrongInstallError(error) }
        }

        // Recovery can select the previous slot and prune the abandoned
        // candidate set without mutating the retained set's bytes.
        let baselineSelection = selection(digestByte: 2, slot: .baseline, sequence: 1)
        let baselineSet = try await installer.install(
            [NexaUpdateResource(id: "baseline", data: Data("embedded".utf8))],
            for: baselineSelection
        )
        try await installer.prune(keeping: baselineSet.artifactDigest)
        guard let baselineFile = baselineSet.url(for: "baseline"),
              try Data(contentsOf: baselineFile) == Data("embedded".utf8),
              !FileManager.default.fileExists(atPath: candidateFile.deletingLastPathComponent().path),
              !FileManager.default.fileExists(atPath: pathLikeFile.deletingLastPathComponent().path) else {
            throw HarnessError.rollbackDidNotRetainOnlyBaseline
        }

        // JPEG/WebP payloads install byte-identically per artifact (media
        // type lives in the .nxb descriptor; NXRS bytes are opaque here).
        let jpegWebpFrame = encode([
            ("resource-8", Data([0xff, 0xd8, 0xff, 0xd9])),
            ("resource-9", Data("RIFF\u{0}\u{0}\u{0}\u{0}WEBP".utf8)),
        ])
        let jpegWebp = try NexaUpdateResourceFrame.decode(jpegWebpFrame)
        let mediaSet = try await installer.install(
            jpegWebp,
            for: selection(digestByte: 9, slot: .candidate, sequence: 9)
        )
        guard mediaSet.resourceIDs == ["resource-8", "resource-9"],
              let jpegURL = mediaSet.url(for: "resource-8"),
              try Data(contentsOf: jpegURL) == Data([0xff, 0xd8, 0xff, 0xd9]) else {
            throw HarnessError.resourceSetWasNotInstalled
        }

        // Content-only catalogs: per-artifact validation, malformed rejects,
        // and a rejected candidate leaves the baseline set untouched.
        let stringsMedia = "application/x-nexa-strings+json"
        let enJSON = Data(#"{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}"#.utf8)
        func catalogDescriptor(_ data: Data) -> NexaOTAContentCatalogDescriptor {
            NexaOTAContentCatalogDescriptor(
                mediaType: stringsMedia, byteLength: UInt64(data.count),
                sha256: Data(SHA256.hash(data: data)))
        }
        let baselineCatalogs = try NexaOTAContentCatalogValidator.validatedCatalogs(
            artifactDigest: Data(repeating: 2, count: 32),
            descriptors: ["resource-11": catalogDescriptor(enJSON)],
            resources: [NexaUpdateResource(id: "resource-11", data: enJSON)])
        guard baselineCatalogs.value(resourceID: "resource-11", key: "hello") == "Hello" else {
            throw HarnessError.resourceSetWasNotInstalled
        }
        let badJSON = Data(#"{"format":1,"kind":"strings","locale":"en","entries":{"a":"1","a":"2"}}"#.utf8)
        do {
            _ = try NexaOTAContentCatalogValidator.validatedCatalogs(
                artifactDigest: Data(repeating: 3, count: 32),
                descriptors: ["resource-11": catalogDescriptor(badJSON)],
                resources: [NexaUpdateResource(id: "resource-11", data: badJSON)])
            throw HarnessError.invalidFrameWasAccepted
        } catch let error as NexaOTAResourceInstallError {
            guard error == .invalidContentCatalog("resource-11") else {
                throw HarnessError.wrongInstallError(error)
            }
        }
        guard let baselineFileAgain = baselineSet.url(for: "baseline"),
              try Data(contentsOf: baselineFileAgain) == Data("embedded".utf8) else {
            throw HarnessError.rollbackDidNotRetainOnlyBaseline
        }

        print("Nexa OTA NXRS codec and resource installer: digest checks, app-private atomic sets, path-safe IDs, corruption rejection, JPEG/WebP install, content-catalog validation, and baseline rollback passed")
    }

    private static func selection(
        digestByte: UInt8,
        slot: NexaUpdateSlot,
        sequence: UInt64
    ) -> NexaUpdateSelection {
        NexaUpdateSelection(
            slot: slot,
            releaseSequence: sequence,
            programSize: 1,
            resourceFrameSize: 16,
            artifactDigest: Data(repeating: digestByte, count: 32),
            manifestDigest: Data(repeating: 0, count: 32),
            healthConfirmation: nil,
            storeIdentity: UUID(),
            selectionToken: sequence
        )
    }

    private static func expectError(
        _ frame: Data,
        _ expected: NexaUpdateResourceFrameError
    ) throws {
        do {
            _ = try NexaUpdateResourceFrame.decode(frame)
        } catch let error as NexaUpdateResourceFrameError {
            guard error == expected else { throw HarnessError.wrongError(error) }
            return
        }
        throw HarnessError.invalidFrameWasAccepted
    }

    private static func encode(_ resources: [(String, Data)]) -> Data {
        var bytes = Array("NXRS".utf8)
        append(UInt16(1), to: &bytes)
        append(UInt16(0), to: &bytes)
        append(UInt32(resources.count), to: &bytes)
        append(UInt32(0), to: &bytes)
        for (id, payload) in resources {
            let idBytes = Array(id.utf8)
            append(UInt16(idBytes.count), to: &bytes)
            append(UInt16(0), to: &bytes)
            append(UInt64(payload.count), to: &bytes)
            bytes.append(contentsOf: SHA256.hash(data: payload))
            bytes.append(contentsOf: idBytes)
            bytes.append(contentsOf: payload)
        }
        let totalLength = UInt32(bytes.count)
        for index in 0..<4 {
            bytes[12 + index] = UInt8((totalLength >> (index * 8)) & 0xff)
        }
        return Data(bytes)
    }

    private static func append<T: FixedWidthInteger>(_ value: T, to bytes: inout [UInt8]) {
        for index in 0..<MemoryLayout<T>.size {
            bytes.append(UInt8(truncatingIfNeeded: value >> (index * 8)))
        }
    }

    private enum HarnessError: Error, CustomStringConvertible {
        case emptyFrameWasNotEmpty
        case invalidFrameWasAccepted
        case unexpectedDecodedResources
        case wrongError(NexaUpdateResourceFrameError)
        case resourceSetWasNotInstalled
        case resourceIDEscapedDirectory
        case corruptSetWasAccepted
        case wrongInstallError(NexaOTAResourceInstallError)
        case rollbackDidNotRetainOnlyBaseline

        var description: String {
            switch self {
            case .emptyFrameWasNotEmpty: "empty frame decoded with entries"
            case .invalidFrameWasAccepted: "invalid frame was accepted"
            case .unexpectedDecodedResources: "decoded resources differ from the fixture"
            case .wrongError(let error): "unexpected codec error: \(error)"
            case .resourceSetWasNotInstalled: "installed resource set did not resolve expected file bytes"
            case .resourceIDEscapedDirectory: "path-like resource identifier escaped the app-private directory"
            case .corruptSetWasAccepted: "corrupt content-addressed set was accepted"
            case .wrongInstallError(let error): "unexpected resource installation error: \(error)"
            case .rollbackDidNotRetainOnlyBaseline: "recovery cleanup did not retain only the selected baseline set"
            }
        }
    }
}
