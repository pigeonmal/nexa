import CryptoKit
import Foundation

@main
struct NexaPortableProgramDecoderHarness {
    static func main() throws {
        try decodesTextRoot()
        try formatsScalarTextConstantsLikeAOT()
        try groupsMultipleRootsWithoutChangingTheirOrder()
        try resolvesOneDirectStateBinding()
        try resolvesNumericStateBindingsForNativeText()
        try decodesNavigationAcrossMultipleScreens()
        try decodesFastListWithConstantCount()
        try decodesFastListWithStateBoundCount()
        try rejectsInvalidNavigationAndFastListForms()
        try rejectsUnsupportedNodeKinds()
        try rejectsModifiedSectionPayloads()
        print("NexaPortableProgramDecoderHarness: 11 checks passed")
    }

    private static func decodesTextRoot() throws {
        let snapshot = try makeSnapshot(nodes: [
            node(id: 100, kind: 1, arguments: [.constant(0)]),
        ], roots: [100], constants: [.string("Hello")])
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard decoded.app.screens.count == 1,
              decoded.app.initialScreen == 10,
              decoded.app.screens[0].title == "Demo",
              case let .text(id, .constant(value)) = decoded.app.screens[0].content,
              id == 100, value == "Hello" else {
            throw HarnessError.expectation
        }
    }

    private static func groupsMultipleRootsWithoutChangingTheirOrder() throws {
        let snapshot = try makeSnapshot(nodes: [
            node(id: 100, kind: 1, arguments: [.constant(0)]),
            node(id: 101, kind: 1, arguments: [.constant(1)]),
        ], roots: [100, 101], constants: [.string("First"), .string("Second")])
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .column(_, spacing, children) = decoded.app.screens[0].content,
              spacing == 0, children.count == 2,
              case let .text(firstID, .constant(firstText)) = children[0],
              case let .text(secondID, .constant(secondText)) = children[1],
              firstID == 100, secondID == 101,
              firstText == "First", secondText == "Second" else {
            throw HarnessError.expectation
        }
    }

    private static func formatsScalarTextConstantsLikeAOT() throws {
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
            roots: [100],
            constants: [.i32(42)]
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .text(_, .constant(value)) = decoded.app.screens[0].content,
              value == "42" else {
            throw HarnessError.expectation
        }
    }

    private static func resolvesOneDirectStateBinding() throws {
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 3,
            values: [
                NexaPortableStateValue(
                    stateID: 5,
                    declarationOwner: 2,
                    typeFingerprint: Data(repeating: 3, count: 32),
                    value: .utf8("Current")
                ),
            ]
        )
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.binding(7)], bindings: [7])],
            roots: [100],
            constants: [.string("Initial")],
            stateSchema: (
                [StateFixture(id: 5, owner: 2, fingerprint: Data(repeating: 3, count: 32), initializer: 0, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: Data(repeating: 3, count: 32), dependencies: [5])]
            ),
            state: state
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard decoded.generation == snapshot.generation,
              decoded.stateRevision == snapshot.stateRevision,
              decoded.stateBindings[5] == [NexaPortableBindingKey(nodeID: 100, bindingID: 7)],
              decoded.initialBindings.count == 1,
              decoded.initialBindings[0].key == NexaPortableBindingKey(nodeID: 100, bindingID: 7),
              decoded.initialBindings[0].value == .utf8("Current"),
              case let .text(_, .binding(_, fallback)) = decoded.app.screens[0].content,
              fallback == "Current" else {
            throw HarnessError.expectation
        }
    }

    private static func resolvesNumericStateBindingsForNativeText() throws {
        let fingerprint = Data(repeating: 3, count: 32)
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 4,
            values: [
                NexaPortableStateValue(
                    stateID: 5,
                    declarationOwner: 2,
                    typeFingerprint: fingerprint,
                    value: .i32(42)
                ),
            ]
        )
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.binding(7)], bindings: [7])],
            roots: [100],
            constants: [.i32(0)],
            stateSchema: (
                [StateFixture(id: 5, owner: 2, fingerprint: fingerprint, initializer: 0, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: fingerprint, dependencies: [5])]
            ),
            state: state
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        let key = NexaPortableBindingKey(nodeID: 100, bindingID: 7)
        guard decoded.stateBindings[5] == [key],
              decoded.initialBindings.count == 1,
              decoded.initialBindings[0].key == key,
              decoded.initialBindings[0].value == .i32(42),
              case let .text(_, .binding(_, fallback)) = decoded.app.screens[0].content,
              fallback == "42" else {
            throw HarnessError.expectation
        }
    }

    private static func rejectsUnsupportedNodeKinds() throws {
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 99, arguments: [])],
            roots: [100],
            constants: []
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedNodeKind(99) {
            return
        }
    }

    private static func decodesNavigationAcrossMultipleScreens() throws {
        let snapshot = try makeSnapshot(
            nodes: [
                node(id: 100, kind: 1, arguments: [.constant(0)]),
                node(id: 101, kind: 9, arguments: [.i64(20)], childSlots: [[100]]),
            ],
            roots: [101],
            constants: [.string("Open details"), .string("Details")],
            minimumRuntimeABI: 2,
            additionalTemplates: [TemplateFixture(
                id: 20,
                roots: [200],
                nodes: [node(id: 200, kind: 1, arguments: [.constant(1)])]
            )]
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard decoded.app.initialScreen == 10,
              decoded.app.screens.map(\.id) == [10, 20],
              decoded.app.screens.allSatisfy({ $0.title == "Demo" }),
              case let .navigate(id, .constant(label), destination) = decoded.app.screens[0].content,
              id == 101, label == "Open details", destination == 20,
              case let .text(_, .constant(destinationText)) = decoded.app.screens[1].content,
              destinationText == "Details" else {
            throw HarnessError.expectation
        }
    }

    private static func decodesFastListWithConstantCount() throws {
        let snapshot = try makeSnapshot(
            nodes: [
                node(id: 100, kind: 8, arguments: [.constant(0)], childSlots: [[200]]),
                node(id: 200, kind: 1, arguments: [.constant(1)]),
            ],
            roots: [100],
            constants: [.i32(7), .string("Row")],
            minimumRuntimeABI: 2
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .virtualizedCount(id, .constant(count), rowTemplate) = decoded.app.screens[0].content,
              id == 100, count == 7,
              case let .text(rowID, .constant(value)) = rowTemplate,
              rowID == 200, value == "Row" else {
            throw HarnessError.expectation
        }
    }

    private static func decodesFastListWithStateBoundCount() throws {
        let fingerprint = Data(repeating: 4, count: 32)
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 5,
            values: [NexaPortableStateValue(
                stateID: 6,
                declarationOwner: 2,
                typeFingerprint: fingerprint,
                value: .i32(42)
            )]
        )
        let snapshot = try makeSnapshot(
            nodes: [
                node(id: 100, kind: 8, arguments: [.binding(7)], bindings: [7], childSlots: [[200]]),
                node(id: 200, kind: 1, arguments: [.constant(0)]),
            ],
            roots: [100],
            constants: [.string("Row"), .i32(0)],
            stateSchema: (
                [StateFixture(id: 6, owner: 2, fingerprint: fingerprint, initializer: 1, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: fingerprint, dependencies: [6])]
            ),
            state: state,
            minimumRuntimeABI: 2
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        let key = NexaPortableBindingKey(nodeID: 100, bindingID: 7)
        guard case let .virtualizedCount(_, countSource, _) = decoded.app.screens[0].content,
              case let .binding(countKey, fallback) = countSource,
              countKey == key, fallback == 42,
              countSource.resolvedCount(currentValue: .i32(42)) == 42,
              countSource.resolvedCount(currentValue: .i32(6)) == 6,
              decoded.stateBindings[6] == [key],
              decoded.initialBindings.count == 1,
              decoded.initialBindings[0].key == key,
              decoded.initialBindings[0].value == .i32(42) else {
            throw HarnessError.expectation
        }
    }

    private static func rejectsInvalidNavigationAndFastListForms() throws {
        let invalid: [NexaPortableRuntimeSnapshot] = [
            try makeSnapshot(
                nodes: [node(id: 100, kind: 8, arguments: [.constant(0)], childSlots: [[200]]), node(id: 200, kind: 1, arguments: [.constant(1)])],
                roots: [100], constants: [.i64(3), .string("Row")], minimumRuntimeABI: 2
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 8, arguments: [.constant(0)], childSlots: [[200]]), node(id: 200, kind: 1, arguments: [.constant(1)])],
                roots: [100], constants: [.i32(100_001), .string("Row")], minimumRuntimeABI: 2
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 9, arguments: [.i64(20)], childSlots: [[200]]), node(id: 200, kind: 3, arguments: [.constant(0)], childSlots: [[]])],
                roots: [100], constants: [.f64(0)], minimumRuntimeABI: 2
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 9, arguments: [.i64(99)], childSlots: [[200]]), node(id: 200, kind: 1, arguments: [.constant(0)])],
                roots: [100], constants: [.string("Open")], minimumRuntimeABI: 2
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 8, arguments: [.constant(0)], childSlots: [[200, 201]]), node(id: 200, kind: 1, arguments: [.constant(1)]), node(id: 201, kind: 1, arguments: [.constant(1)])],
                roots: [100], constants: [.i32(2), .string("Row")], minimumRuntimeABI: 2
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 8, arguments: [.constant(0)], childSlots: [[200]]), node(id: 200, kind: 1, arguments: [.constant(1)])],
                roots: [100], constants: [.i32(2), .string("Row")], minimumRuntimeABI: 1
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
                roots: [100], constants: [.string("Root")], minimumRuntimeABI: 1,
                additionalTemplates: [TemplateFixture(
                    id: 20,
                    roots: [200],
                    nodes: [node(id: 200, kind: 1, arguments: [.constant(0)])]
                )]
            ),
            try makeSnapshot(
                nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
                roots: [100], constants: [.string("Root")], minimumRuntimeABI: 3
            ),
        ]
        for snapshot in invalid {
            do {
                _ = try NexaPortableProgramDecoder.decode(snapshot)
                throw HarnessError.expectation
            } catch is NexaPortableProgramDecodeError {
                continue
            }
        }
    }

    private static func rejectsModifiedSectionPayloads() throws {
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
            roots: [100],
            constants: [.string("Hello")]
        )
        var program = snapshot.program
        guard let range = program.range(of: Data("Hello".utf8)) else {
            throw HarnessError.expectation
        }
        program[range.lowerBound] = UInt8(ascii: "J")
        let corruptedSnapshot = NexaPortableRuntimeSnapshot(
            generation: snapshot.generation,
            stateRevision: snapshot.stateRevision,
            program: program,
            state: snapshot.state
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(corruptedSnapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.digestMismatch(2) {
            return
        }
    }

    private enum HarnessError: Error {
        case expectation
    }

    private enum FixtureValue {
        case constant(UInt32)
        case binding(UInt32)
        case i64(Int64)
    }

    private struct NodeFixture {
        let id: UInt64
        let kind: UInt16
        let arguments: [FixtureValue]
        let bindings: [UInt32]
        let functions: [UInt32]
        let childSlots: [[UInt64]]
    }

    private struct StateFixture {
        let id: UInt32
        let owner: UInt32
        let fingerprint: Data
        let initializer: UInt32?
        let dependencies: [UInt32]
    }

    private struct BindingFixture {
        let id: UInt32
        let fingerprint: Data
        let dependencies: [UInt32]
    }

    private struct TemplateFixture {
        let id: UInt32
        let roots: [UInt64]
        let nodes: [NodeFixture]
    }

    private static func node(
        id: UInt64,
        kind: UInt16,
        arguments: [FixtureValue],
        bindings: [UInt32] = [],
        functions: [UInt32] = [],
        childSlots: [[UInt64]] = []
    ) -> NodeFixture {
        NodeFixture(
            id: id,
            kind: kind,
            arguments: arguments,
            bindings: bindings,
            functions: functions,
            childSlots: childSlots
        )
    }

    private static func makeSnapshot(
        nodes: [NodeFixture],
        roots: [UInt64],
        constants: [ConstantFixture],
        stateSchema: ([StateFixture], [BindingFixture]) = ([], []),
        state: NexaPortableStateSnapshot = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 0,
            values: []
        ),
        minimumRuntimeABI: UInt32 = 1,
        additionalTemplates: [TemplateFixture] = []
    ) throws -> NexaPortableRuntimeSnapshot {
        var typesAndConstants = Writer()
        typesAndConstants.u32(0)
        typesAndConstants.u32(UInt32(constants.count))
        for constant in constants {
            switch constant {
            case .string(let value):
                typesAndConstants.u8(5)
                typesAndConstants.string(value)
            case .i32(let value):
                typesAndConstants.u8(2)
                typesAndConstants.i32(value)
            case .i64(let value):
                typesAndConstants.u8(3)
                typesAndConstants.i64(value)
            case .f64(let value):
                typesAndConstants.u8(4)
                typesAndConstants.double(value)
            }
        }

        var states = Writer()
        states.u32(UInt32(stateSchema.0.count))
        for slot in stateSchema.0 {
            states.u32(slot.id)
            states.u32(slot.owner)
            states.raw(slot.fingerprint)
            if let initializer = slot.initializer {
                states.u8(1)
                states.u32(initializer)
            } else {
                states.u8(0)
            }
            states.u32(UInt32(slot.dependencies.count))
            for dependency in slot.dependencies { states.u32(dependency) }
        }
        states.u32(UInt32(stateSchema.1.count))
        for binding in stateSchema.1 {
            states.u32(binding.id)
            states.raw(binding.fingerprint)
            states.u32(UInt32(binding.dependencies.count))
            for dependency in binding.dependencies { states.u32(dependency) }
        }

        var template = Writer()
        let templates = [TemplateFixture(id: 10, roots: roots, nodes: nodes)] + additionalTemplates
        template.u32(UInt32(templates.count))
        for item in templates {
            template.u32(item.id)
            template.u32(UInt32(item.roots.count))
            for root in item.roots { template.u64(root) }
            template.u32(UInt32(item.nodes.count))
            for node in item.nodes {
                template.u64(node.id)
                template.u16(node.kind)
                template.u32(UInt32(node.arguments.count))
                for argument in node.arguments {
                    switch argument {
                    case .constant(let index):
                        template.u8(1)
                        template.u32(index)
                    case .binding(let index):
                        template.u8(2)
                        template.u32(index)
                    case .i64(let value):
                        template.u8(6)
                        template.i64(value)
                    }
                }
                template.u32(UInt32(node.childSlots.count))
                for slot in node.childSlots {
                    template.u32(UInt32(slot.count))
                    for child in slot { template.u64(child) }
                }
                template.u32(UInt32(node.bindings.count))
                for binding in node.bindings { template.u32(binding) }
                template.u32(UInt32(node.functions.count))
                for function in node.functions { template.u32(function) }
            }
        }

        let emptyPool = Data([0, 0, 0, 0])
        var payloads: [UInt16: Data] = [
            2: typesAndConstants.data,
            3: states.data,
            4: template.data,
            5: emptyPool,
            6: emptyPool,
        ]
        var manifest = Writer()
        manifest.string("Demo")
        manifest.u32(minimumRuntimeABI)
        manifest.u32(1)
        manifest.u32(5)
        for kind in UInt16(2)...UInt16(6) {
            guard let payload = payloads[kind] else { throw HarnessError.expectation }
            manifest.u16(kind)
            manifest.raw(Data(SHA256.hash(data: payload)))
        }
        payloads[1] = manifest.data
        let program = try encodeContainer(payloads)
        return NexaPortableRuntimeSnapshot(
            generation: 1,
            stateRevision: state.stateRevision,
            program: program,
            state: state
        )
    }

    private enum ConstantFixture {
        case string(String)
        case i32(Int32)
        case i64(Int64)
        case f64(Double)
    }

    private static func encodeContainer(_ payloads: [UInt16: Data]) throws -> Data {
        let count = payloads.count
        var cursor = 32 + count * 24
        cursor = (cursor + 7) & ~7
        var entries: [(UInt16, Int, Int)] = []
        for (kind, payload) in payloads.sorted(by: { $0.key < $1.key }) {
            cursor = (cursor + 7) & ~7
            entries.append((kind, cursor, payload.count))
            cursor += payload.count
        }
        var output = Writer()
        output.raw(Data("NXB\0".utf8))
        output.u16(1)
        output.u16(0)
        output.u32(32)
        output.u32(UInt32(count))
        output.u32(0)
        output.u64(UInt64(cursor))
        output.u32(32)
        for (kind, offset, length) in entries {
            output.u16(kind)
            output.u16(0)
            output.u64(UInt64(offset))
            output.u64(UInt64(length))
            output.u32(8)
        }
        output.pad(to: (32 + count * 24 + 7) & ~7)
        for ((kind, offset, _), (_, payload)) in zip(entries, payloads.sorted(by: { $0.key < $1.key })) {
            guard kind > 0 else { throw HarnessError.expectation }
            output.pad(to: offset)
            output.raw(payload)
        }
        return output.data
    }

    private struct Writer {
        private(set) var data = Data()

        mutating func u8(_ value: UInt8) { data.append(value) }
        mutating func u16(_ value: UInt16) { raw(value.littleEndianData) }
        mutating func u32(_ value: UInt32) { raw(value.littleEndianData) }
        mutating func u64(_ value: UInt64) { raw(value.littleEndianData) }
        mutating func i32(_ value: Int32) { u32(UInt32(bitPattern: value)) }
        mutating func i64(_ value: Int64) { u64(UInt64(bitPattern: value)) }
        mutating func double(_ value: Double) { u64(value.bitPattern) }
        mutating func raw(_ value: Data) { data.append(value) }
        mutating func string(_ value: String) {
            let bytes = Data(value.utf8)
            u32(UInt32(bytes.count))
            raw(bytes)
        }
        mutating func pad(to count: Int) {
            if data.count < count { data.append(Data(repeating: 0, count: count - data.count)) }
        }
    }
}

private extension FixedWidthInteger {
    var littleEndianData: Data {
        var value = littleEndian
        return withUnsafeBytes(of: &value) { Data($0) }
    }
}
