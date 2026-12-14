import Foundation

/// One step of an ABI 6 extraction path applied to a composite state value.
enum NexaPortableExtractionStep: Equatable {
    case field(UInt32)
    case index(UInt32)
    case listLength
    case enumPayload(variant: UInt32)
}

/// Typed source for an extraction binding: the base state declaration plus
/// the path/mode the host walks on every snapshot replace. `rowIndexed`
/// keys resolution by the enclosing FastList row item; canonical entries
/// remain the fallback when no item-keyed entry exists.
struct NexaPortableExtractionSource: Equatable {
    let key: NexaPortableBindingKey
    let stateID: UInt32
    let owner: UInt32
    let fingerprint: Data
    let rowIndexed: Bool
    let path: [NexaPortableExtractionStep]
    /// Scalar fallback constant converted to a binding value, when the
    /// template carries one (enum-variant mismatch / index miss).
    let fallbackValue: NexaPortableBindingValue?
}

indirect enum NexaPortableText: Equatable {
    case constant(String)
    case binding(NexaPortableBindingKey, fallback: String)
    case extraction(NexaPortableExtractionSource, fallback: String)
}

enum NexaPortableCount: Equatable {
    case constant(Int)
    case binding(NexaPortableBindingKey, fallback: Int)
    case extraction(NexaPortableExtractionSource, fallback: Int)

    func resolvedCount(currentValue: NexaPortableBindingValue?) -> Int {
        switch self {
        case let .constant(value): return value
        case let .extraction(_, fallback): return fallback
        case let .binding(_, fallback):
            guard case let .i32(value) = currentValue,
                  (0...100_000).contains(value) else {
                return fallback
            }
            return Int(value)
        }
    }
}

/// Minimal recursive runtime render schema. Production bytecode refers to
/// contract IDs and register indexes rather than storing Swift closures.
indirect enum NexaPortableNode: Identifiable {
    case text(id: UInt64, value: NexaPortableText)
    case image(
        id: UInt64,
        resourceKey: String,
        byteLength: UInt64,
        sha256: Data,
        fill: Bool,
        accessibilityDescription: String
    )
    case column(id: UInt64, spacing: CGFloat, children: [NexaPortableNode])
    case row(id: UInt64, spacing: CGFloat, children: [NexaPortableNode])
    case button(id: UInt64, title: NexaPortableText, functionID: UInt32)
    case stack(id: UInt64, children: [NexaPortableNode])
    case branch(id: UInt64, isVisible: Bool, child: NexaPortableNode)
    case navigate(id: UInt64, title: NexaPortableText, destination: UInt64)
    case virtualizedCount(id: UInt64, count: NexaPortableCount, rowTemplate: NexaPortableNode)

    var id: UInt64 {
        switch self {
        case let .text(id, _), let .column(id, _, _), let .row(id, _, _),
             let .image(id, _, _, _, _, _),
             let .button(id, _, _), let .stack(id, _), let .branch(id, _, _),
             let .navigate(id, _, _), let .virtualizedCount(id, _, _): id
        }
    }
}

/// Immutable lookup installed for the exact artifact selected by the OTA
/// store. An absent key is a missing image, never a request to search another
/// slot or a global asset directory.
struct NexaPortableResolvedResource: Sendable {
    let url: URL
    let byteLength: UInt64
    let sha256: Data
}

/// One `.nxb` section-7 descriptor as decoded from the selected program.
/// The resolver and the OTA content-catalog validator both key on these
/// exact values; a frame entry that disagrees never resolves.
struct NexaPortableResourceDescriptor: Sendable, Equatable {
    let mediaType: String
    let byteLength: UInt64
    let sha256: Data

    static let imageMediaTypes: Set<String> = ["image/png", "image/jpeg", "image/webp"]
    func isImageMediaType() -> Bool { Self.imageMediaTypes.contains(mediaType) }
}

struct NexaPortableResourceResolver: Sendable {
    let artifactDigest: Data
    private let files: [String: NexaPortableResolvedResource]

    init(artifactDigest: Data, files: [String: NexaPortableResolvedResource]) {
        self.artifactDigest = artifactDigest
        self.files = files
    }

    func url(for resourceKey: String, byteLength: UInt64, sha256: Data) -> URL? {
        guard let resource = files[resourceKey],
              resource.byteLength == byteLength,
              resource.sha256 == sha256 else { return nil }
        return resource.url
    }
}

struct NexaPortableScreen: Identifiable {
    let id: UInt64
    let title: String
    let content: NexaPortableNode
    let onAppear: UInt32?
    let onDisappear: UInt32?
}

struct NexaPortableAppProgram {
    let initialScreen: UInt64
    let screens: [NexaPortableScreen]
}
