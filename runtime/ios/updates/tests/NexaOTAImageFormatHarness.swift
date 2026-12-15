#if NEXA_ENABLE_OTA_STORE
import CryptoKit
import Foundation
import ImageIO

/// macOS-host proof (no simulator): deterministic 1x1 PNG/JPEG/WebP payloads
/// flow NXRS decode -> NexaOTAResourceInstaller -> NexaPortableResourceResolver
/// lookup by resource key, and content catalogs validate/roll back per artifact.
@main
struct NexaOTAImageFormatHarness {
    static func main() async throws {
        let png = try fixture("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z/AfAAQAAf8iCjrwAAAAAElFTkSuQmCC")
        let jpeg = try fixture("/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////2wBDAf//////////////////////////////////////////////////////////////////////////////////////wAARCAABAAEDASIAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAUAQEAAAAAAAAAAAAAAAAAAAAA/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAwDAQACEQMRAD8AvwH/2Q==")
        let webp = try fixture("UklGRj4AAABXRUJQVlA4IDIAAADQAQCdASoBAAEAAUAmJaACdLoB+AADsAD+694v/eM/3Gf7jP/l9//JsvkB/yA//knAAA==")
        let entries = [
            ("resource-7", png, "image/png"),
            ("resource-8", jpeg, "image/jpeg"),
            ("resource-9", webp, "image/webp"),
        ]

        let decoded = try NexaUpdateResourceFrame.decode(encode(entries.map { ($0.0, $0.1) }))
        guard decoded.map(\.id) == entries.map(\.0) else { throw HarnessError.frameOrder }

        let temporaryRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("nexa-image-format-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temporaryRoot) }
        let installer = NexaOTAResourceInstaller(privateDirectory: temporaryRoot)
        let selection = NexaUpdateSelection(
            slot: .candidate, releaseSequence: 2, programSize: 1, resourceFrameSize: 16,
            artifactDigest: Data(repeating: 7, count: 32),
            manifestDigest: Data(repeating: 0, count: 32),
            healthConfirmation: nil, storeIdentity: UUID(), selectionToken: 2)
        let installed = try await installer.install(decoded, for: selection)
        let resolver = NexaPortableResourceResolver(
            artifactDigest: installed.artifactDigest,
            files: installed.portableResolverFiles.mapValues { resource in
                NexaPortableResolvedResource(url: resource.url, byteLength: resource.byteLength, sha256: resource.sha256)
            })

        for (identifier, bytes, _) in entries {
            let digest = Data(SHA256.hash(data: bytes))
            guard let url = resolver.url(for: identifier, byteLength: UInt64(bytes.count), sha256: digest),
                  try Data(contentsOf: url) == bytes else {
                throw HarnessError.resolverLookup(identifier)
            }
            guard resolver.url(for: identifier, byteLength: UInt64(bytes.count) + 1, sha256: digest) == nil else {
                throw HarnessError.resolverMismatchAccepted(identifier)
            }
            guard let source = CGImageSourceCreateWithData(bytes as CFData, nil),
                  CGImageSourceCreateImageAtIndex(source, 0, nil) != nil else {
                throw HarnessError.undecodable(identifier)
            }
        }

        // Content-only candidate: same resource id, changed catalog bytes.
        let stringsMedia = "application/x-nexa-strings+json"
        let enJSON = Data(#"{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}"#.utf8)
        let frJSON = Data(#"{"format":1,"kind":"strings","locale":"fr","entries":{"hello":"Bonjour"}}"#.utf8)
        func descriptor(_ media: String, _ data: Data) -> NexaOTAContentCatalogDescriptor {
            NexaOTAContentCatalogDescriptor(
                mediaType: media, byteLength: UInt64(data.count), sha256: Data(SHA256.hash(data: data)))
        }
        let enDescriptors = ["resource-11": descriptor(stringsMedia, enJSON)]
        let baseline = try await installer.install(
            [NexaUpdateResource(id: "resource-11", data: enJSON)],
            for: Self.makeSelection(slotByte: 1, sequence: 1))
        let baselineCatalogs = try baseline.contentCatalogs(descriptors: enDescriptors)
        guard baselineCatalogs.value(resourceID: "resource-11", key: "hello") == "Hello" else {
            throw HarnessError.baselineCatalog
        }

        let frDescriptors = ["resource-11": descriptor(stringsMedia, frJSON)]
        let candidate = try await installer.install(
            [NexaUpdateResource(id: "resource-11", data: frJSON)],
            for: Self.makeSelection(slotByte: 2, sequence: 2))
        let candidateCatalogs = try candidate.contentCatalogs(descriptors: frDescriptors)
        guard candidateCatalogs.value(resourceID: "resource-11", key: "hello") == "Bonjour",
              try baseline.contentCatalogs(descriptors: enDescriptors)
                .value(resourceID: "resource-11", key: "hello") == "Hello" else {
            throw HarnessError.contentOnlyScoping
        }

        // Malformed/duplicate/wrong-kind/oversized catalogs reject, and the
        // baseline artifact's installed bytes stay untouched (rollback).
        let baselineURL = baseline.url(for: "resource-11")!
        let baselineBytesBefore = try Data(contentsOf: baselineURL)
        for badJSON in [
            #"{"format":1,"kind":"strings","locale":"en","entries":{"a":"1","a":"2"}}"#,
            #"{"format":1,"kind":"theme","name":"x","tokens":{"a":"b"}}"#,
            #"{"format":1,"kind":"strings","locale":"en","entries":{"a":}}"#,
            #"{"format":2,"kind":"strings","locale":"en","entries":{"a":"b"}}"#,
        ] {
            let bad = Data(badJSON.utf8)
            do {
                _ = try NexaOTAContentCatalogValidator.validatedCatalogs(
                    artifactDigest: Data(repeating: 3, count: 32),
                    descriptors: ["resource-11": descriptor(stringsMedia, bad)],
                    resources: [NexaUpdateResource(id: "resource-11", data: bad)])
                throw HarnessError.badCatalogAccepted(badJSON)
            } catch is NexaOTAResourceInstallError {
                // expected fail-closed rejection
            }
        }
        do {
            _ = try NexaOTAContentCatalogParser.parse(
                resourceID: "resource-11", mediaType: stringsMedia,
                data: Data(repeating: 0x61, count: NexaOTAContentCatalogParser.maximumBytes + 1))
            throw HarnessError.badCatalogAccepted("oversized")
        } catch let error as NexaOTAContentCatalogError {
            guard error == .oversized else { throw HarnessError.wrongCatalogError(String(describing: error)) }
        }
        guard try Data(contentsOf: baselineURL) == baselineBytesBefore else {
            throw HarnessError.baselineMutated
        }

        // Resolver-level string/theme lookup through the portable bridge:
        // catalog overlays the compiled constant, absent keys fall back, and
        // candidate/baseline resolvers stay isolated per artifact.
        let themeMedia = "application/x-nexa-theme+json"
        let themeJSON = Data(##"{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#112233","color.placeholder":"#44556680"}}"##.utf8)
        let mixedDescriptors: [String: NexaOTAContentCatalogDescriptor] = [
            "resource-11": descriptor(stringsMedia, enJSON),
            "resource-12": descriptor(themeMedia, themeJSON),
        ]
        let baselineMixed = try NexaOTAContentCatalogValidator.validatedCatalogs(
            artifactDigest: Data(repeating: 1, count: 32),
            descriptors: mixedDescriptors,
            resources: [
                NexaUpdateResource(id: "resource-11", data: enJSON),
                NexaUpdateResource(id: "resource-12", data: themeJSON),
            ])
        guard baselineMixed.localizedText("hello", fallback: "hello") == "Hello",
              baselineMixed.localizedText("absent", fallback: "absent") == "absent",
              baselineMixed.stringValue(forKey: "hello") == "Hello",
              baselineMixed.themeValue(forToken: "color.primary") == "#112233",
              baselineMixed.themeColor(forToken: "color.primary")
                == NexaPortableThemeColor(red: 0x11, green: 0x22, blue: 0x33),
              baselineMixed.themeColor(forToken: "color.placeholder")
                == NexaPortableThemeColor(red: 0x44, green: 0x55, blue: 0x66, alpha: 0x80),
              baselineMixed.themeColor(forToken: "color.missing") == nil else {
            throw HarnessError.catalogResolver
        }
        let baselineResolver = baselineMixed.portableResolver
        guard baselineResolver.localizedText("hello", fallback: "hello") == "Hello",
              baselineResolver.localizedText("absent", fallback: "absent") == "absent",
              baselineResolver.themeColor(forToken: "color.primary", fallback: NexaPortableThemeColor(red: 0, green: 0, blue: 0))
                == NexaPortableThemeColor(red: 0x11, green: 0x22, blue: 0x33),
              baselineResolver.themeColor(forToken: "color.missing", fallback: NexaPortableThemeColor(red: 0, green: 0, blue: 0))
                == NexaPortableThemeColor(red: 0, green: 0, blue: 0),
              NexaPortableThemeColor(hexString: "red") == nil,
              NexaPortableThemeColor(hexString: "#12345") == nil else {
            throw HarnessError.catalogResolver
        }

        // Candidate resolver (fr) must not leak into the baseline (en) one.
        let candidateMixed = try NexaOTAContentCatalogValidator.validatedCatalogs(
            artifactDigest: Data(repeating: 2, count: 32),
            descriptors: [
                "resource-11": descriptor(stringsMedia, frJSON),
                "resource-12": descriptor(themeMedia, themeJSON),
            ],
            resources: [
                NexaUpdateResource(id: "resource-11", data: frJSON),
                NexaUpdateResource(id: "resource-12", data: themeJSON),
            ])
        guard candidateMixed.portableResolver.localizedText("hello", fallback: "hello") == "Bonjour",
              baselineResolver.localizedText("hello", fallback: "hello") == "Hello" else {
            throw HarnessError.contentOnlyScoping
        }

        // Multi-catalog locale preference: exact beats language-prefix
        // beats sorted-first fallback, in both the set and its resolver.
        let frCaJSON = Data(##"{"format":1,"kind":"strings","locale":"fr-CA","entries":{"hello":"Allo"}}"##.utf8)
        let multiDescriptors: [String: NexaOTAContentCatalogDescriptor] = [
            "resource-11": descriptor(stringsMedia, enJSON),
            "resource-12": descriptor(stringsMedia, frJSON),
            "resource-13": descriptor(stringsMedia, frCaJSON),
        ]
        let multiResources = [
            NexaUpdateResource(id: "resource-11", data: enJSON),
            NexaUpdateResource(id: "resource-12", data: frJSON),
            NexaUpdateResource(id: "resource-13", data: frCaJSON),
        ]
        func multiResolved(_ hostLocale: String) throws -> String? {
            try NexaOTAContentCatalogValidator.validatedCatalogs(
                artifactDigest: Data(repeating: 4, count: 32),
                descriptors: multiDescriptors,
                resources: multiResources,
                hostLocale: hostLocale
            ).portableResolver.localizedText("hello", fallback: "hello")
        }
        guard try multiResolved("fr-CA") == "Allo",
              try multiResolved("fr-FR") == "Bonjour",
              try multiResolved("en-US") == "Hello",
              try multiResolved("de-DE") == "Hello",
              try multiResolved("") == "Hello" else {
            throw HarnessError.contentOnlyScoping
        }

        // Rejection path (the same validator the bootstrap gates on): a
        // candidate whose frame is missing a descriptor rejects outright,
        // and the LKG resolver keeps resolving its own catalog.
        do {
            _ = try NexaOTAContentCatalogValidator.validatedCatalogs(
                artifactDigest: Data(repeating: 3, count: 32),
                descriptors: mixedDescriptors,
                resources: [NexaUpdateResource(id: "resource-11", data: frJSON)])
            throw HarnessError.rejectedCandidateLeaked
        } catch is NexaOTAResourceInstallError {
            // expected fail-closed rejection
        }
        guard baselineResolver.localizedText("hello", fallback: "hello") == "Hello",
              NexaPortableContentCatalogResolver.empty.localizedText("hello", fallback: "hello") == "hello" else {
            throw HarnessError.rejectedCandidateLeaked
        }

        print("Nexa OTA image formats + content catalogs: PNG/JPEG/WebP NXRS->install->resolver (ImageIO-decodable), content-only per-artifact catalogs, malformed rejection with baseline untouched passed")
    }

    private static func fixture(_ base64: String) throws -> Data {
        guard let data = Data(base64Encoded: base64) else { throw HarnessError.fixtureBase64 }
        return data
    }

    private static func makeSelection(slotByte: UInt8, sequence: UInt64) -> NexaUpdateSelection {
        NexaUpdateSelection(
            slot: .candidate, releaseSequence: sequence, programSize: 1, resourceFrameSize: 16,
            artifactDigest: Data(repeating: slotByte, count: 32),
            manifestDigest: Data(repeating: 0, count: 32),
            healthConfirmation: nil, storeIdentity: UUID(), selectionToken: sequence)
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
        case frameOrder, fixtureBase64, baselineCatalog, contentOnlyScoping, baselineMutated
        case catalogResolver, rejectedCandidateLeaked
        case resolverLookup(String), resolverMismatchAccepted(String), undecodable(String)
        case badCatalogAccepted(String), wrongCatalogError(String)

        var description: String {
            switch self {
            case .frameOrder: "NXRS frame order changed"
            case .fixtureBase64: "fixture base64 failed to decode"
            case .baselineCatalog: "baseline catalog did not resolve"
            case .catalogResolver: "catalog string/theme resolver lookup or fallback failed"
            case .rejectedCandidateLeaked: "rejected candidate leaked into LKG catalog resolution"
            case .contentOnlyScoping: "content-only candidate leaked into baseline or vice versa"
            case .baselineMutated: "baseline bytes changed after rejected candidate"
            case let .resolverLookup(id): "resolver lookup failed for \(id)"
            case let .resolverMismatchAccepted(id): "resolver accepted descriptor mismatch for \(id)"
            case let .undecodable(id): "ImageIO could not decode fixture for \(id)"
            case let .badCatalogAccepted(json): "bad catalog accepted: \(json)"
            case let .wrongCatalogError(error): "wrong catalog error: \(error)"
            }
        }
    }
}
#endif
