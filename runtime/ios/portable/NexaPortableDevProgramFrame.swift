import Foundation

enum NexaPortableDevProgramFrame: Equatable {
    case baseline(revision: UInt64, program: Data)
    case delta(Data)
}

enum NexaPortableDevProgramFrameError: Error, Equatable {
    case frameTooLarge
    case truncatedBaseline
    case invalidMagic
    case invalidBaselineLength
    case emptyProgram
}

/// Decodes the bounded outer development frame. `.nxb` and `NXPD` contents
/// are validated separately by the Rust runtime before activation.
enum NexaPortableDevProgramFrameDecoder {
    static let maximumFrameBytes = 32 * 1024 * 1024
    private static let baselineHeaderBytes = 16

    static func decode(_ data: Data) throws -> NexaPortableDevProgramFrame {
        guard data.count <= maximumFrameBytes else {
            throw NexaPortableDevProgramFrameError.frameTooLarge
        }
        guard data.count >= 4 else {
            throw NexaPortableDevProgramFrameError.invalidMagic
        }

        if hasMagic("NXPF", in: data) {
            return try decodeBaseline(data)
        }
        if hasMagic("NXPD", in: data) {
            return .delta(data)
        }
        throw NexaPortableDevProgramFrameError.invalidMagic
    }

    private static func decodeBaseline(_ data: Data) throws -> NexaPortableDevProgramFrame {
        guard data.count >= baselineHeaderBytes else {
            throw NexaPortableDevProgramFrameError.truncatedBaseline
        }
        let revision = readUInt64LE(data, offset: 4)
        let payloadLength = Int(readUInt32LE(data, offset: 12))
        guard payloadLength > 0 else {
            throw NexaPortableDevProgramFrameError.emptyProgram
        }
        let (expectedLength, overflow) = baselineHeaderBytes.addingReportingOverflow(payloadLength)
        guard !overflow, expectedLength == data.count else {
            throw NexaPortableDevProgramFrameError.invalidBaselineLength
        }
        let start = data.startIndex + baselineHeaderBytes
        let end = data.startIndex + data.count
        return .baseline(
            revision: revision,
            program: data.subdata(in: start..<end)
        )
    }

    private static func hasMagic(_ magic: String, in data: Data) -> Bool {
        let bytes = Array(magic.utf8)
        guard bytes.count == 4 else { return false }
        return (0..<4).allSatisfy { data[data.startIndex + $0] == bytes[$0] }
    }

    private static func readUInt32LE(_ data: Data, offset: Int) -> UInt32 {
        var value: UInt32 = 0
        for index in 0..<4 {
            value |= UInt32(data[data.startIndex + offset + index]) << (index * 8)
        }
        return value
    }

    private static func readUInt64LE(_ data: Data, offset: Int) -> UInt64 {
        var value: UInt64 = 0
        for index in 0..<8 {
            value |= UInt64(data[data.startIndex + offset + index]) << (index * 8)
        }
        return value
    }
}
