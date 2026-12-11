import Foundation

/// A development program message decoded off the UI actor. The existing
/// interpreter receives the same Foundation representation as its other inputs.
enum NexaDevProgramFrame {
    case snapshot([String: Any])
    case delta([String: Any])

    @concurrent
    static func decode(_ data: Data) async -> sending NexaDevProgramFrame? {
        data.withUnsafeBytes { bytes in
            var reader = NexaDevMessagePackReader(bytes: bytes)
            guard let kind = reader.byte(),
                  let payload = reader.value(depth: 0) as? [String: Any],
                  reader.isAtEnd else { return nil }
            switch kind {
            case __NEXA_WIRE_SNAPSHOT__: return .snapshot(payload)
            case __NEXA_WIRE_DELTA__: return .delta(payload)
            default: return nil
            }
        }
    }
}

private struct NexaDevMessagePackReader {
    let bytes: UnsafeRawBufferPointer
    private var offset = 0

    init(bytes: UnsafeRawBufferPointer) {
        self.bytes = bytes
    }

    var isAtEnd: Bool { offset == bytes.count }

    mutating func byte() -> UInt8? { integer(UInt8.self) }

    private mutating func integer<T: FixedWidthInteger>(_ type: T.Type) -> T? {
        guard bytes.count - offset >= MemoryLayout<T>.size else { return nil }
        let value = bytes.loadUnaligned(fromByteOffset: offset, as: type)
        offset += MemoryLayout<T>.size
        return T(bigEndian: value)
    }

    mutating func value(depth: Int) -> Any? {
        guard depth < 256, let tag = byte() else { return nil }
        switch tag {
        case 0x00...0x7f: return Int(tag)
        case 0x80...0x8f: return object(count: Int(tag & 0x0f), depth: depth)
        case 0x90...0x9f: return array(count: Int(tag & 0x0f), depth: depth)
        case 0xa0...0xbf: return string(count: Int(tag & 0x1f))
        case 0xc0: return NSNull()
        case 0xc2: return false
        case 0xc3: return true
        case 0xca: return integer(UInt32.self).map { Double(Float(bitPattern: $0)) }
        case 0xcb: return integer(UInt64.self).map(Double.init(bitPattern:))
        case 0xcc: return byte().map { Int($0) }
        case 0xcd: return integer(UInt16.self).map { Int($0) }
        case 0xce: return integer(UInt32.self).map { Int($0) }
        case 0xcf: return integer(UInt64.self).map { NSNumber(value: $0) }
        case 0xd0: return integer(Int8.self).map { Int($0) }
        case 0xd1: return integer(Int16.self).map { Int($0) }
        case 0xd2: return integer(Int32.self).map { Int($0) }
        case 0xd3: return integer(Int64.self).map { Int($0) }
        case 0xd9: return string(count: byte().map { Int($0) })
        case 0xda: return string(count: integer(UInt16.self).map { Int($0) })
        case 0xdb: return string(count: integer(UInt32.self).map { Int($0) })
        case 0xdc: return array(count: integer(UInt16.self).map { Int($0) }, depth: depth)
        case 0xdd: return array(count: integer(UInt32.self).map { Int($0) }, depth: depth)
        case 0xde: return object(count: integer(UInt16.self).map { Int($0) }, depth: depth)
        case 0xdf: return object(count: integer(UInt32.self).map { Int($0) }, depth: depth)
        case 0xe0...0xff: return Int(Int8(bitPattern: tag))
        default: return nil
        }
    }

    private mutating func string(count: Int?) -> String? {
        guard let count, count <= bytes.count - offset else { return nil }
        let end = offset + count
        let result = String(bytes: bytes[offset..<end], encoding: .utf8)
        offset = end
        return result
    }

    private mutating func array(count: Int?, depth: Int) -> NSArray? {
        guard let count, count <= bytes.count - offset else { return nil }
        var result: [Any] = []
        result.reserveCapacity(count)
        for _ in 0..<count {
            guard let item = value(depth: depth + 1) else { return nil }
            result.append(item)
        }
        return NSArray(array: result)
    }

    private mutating func object(count: Int?, depth: Int) -> NSDictionary? {
        guard let count, count <= (bytes.count - offset) / 2 else { return nil }
        var result = [String: Any](minimumCapacity: count)
        for _ in 0..<count {
            guard let key = value(depth: depth + 1) as? String,
                  result[key] == nil,
                  let item = value(depth: depth + 1) else { return nil }
            result[key] = item
        }
        return NSDictionary(dictionary: result)
    }
}
