import CryptoKit
import Foundation

@main
struct NexaPortableProgramDecoderHarness {
    static func main() throws {
        let checks: [(String, () throws -> Void)] = [
            ("decodesTextRoot", decodesTextRoot),
            ("formatsScalarTextConstantsLikeAOT", formatsScalarTextConstantsLikeAOT),
            ("groupsMultipleRoots", groupsMultipleRootsWithoutChangingTheirOrder),
            ("resolvesOneDirectStateBinding", resolvesOneDirectStateBinding),
            ("resolvesNumericStateBindings", resolvesNumericStateBindingsForNativeText),
            ("decodesNavigation", decodesNavigationAcrossMultipleScreens),
            ("decodesRichNavigation", decodesRichNavigationLabels),
            ("decodesSharedNavigationLabelFixture", decodesSharedNavigationLabelFixture),
            ("decodesFastListConstant", decodesFastListWithConstantCount),
            ("decodesFastListBound", decodesFastListWithStateBoundCount),
            ("rejectsInvalidForms", rejectsInvalidNavigationAndFastListForms),
            ("rejectsUnsupportedNodeKinds", rejectsUnsupportedNodeKinds),
            ("rejectsModifiedPayloads", rejectsModifiedSectionPayloads),
            ("decodesNXVSv2", decodesNXVSv2InstancesAndComposites),
            ("rejectsMalformedNXVS", rejectsMalformedNXVS),
            ("compositeFailsClosed", compositeBoundTextFailsClosedAtMount),
            ("rejectsFutureABI", rejectsFutureABIPrograms),
            ("resolvesRecordFieldExtraction", resolvesRecordFieldExtraction),
            ("resolvesEnumPayloadExtraction", resolvesEnumPayloadExtractionWithFallback),
            ("resolvesRowIndexedExtraction", resolvesRowIndexedExtraction),
            ("extractsEveryStepKind", extractsEveryStepKind),
            ("bindsExtractionPathAtSixtyFourSteps", bindsExtractionPathAtSixtyFourSteps),
            ("rejectsExtractionPathAboveBound", rejectsExtractionPathAboveBound),
            ("decodesExtractionWireFixture", decodesExtractionWireFixture),
            ("rejectsExtractionBelowABI6", rejectsExtractionBelowABI6),
            ("decodesAbi7StyleConstant", decodesAbi7StyleConstantOnText),
            ("rejectsStyleBelowABI7", rejectsStyleConstantBelowABI7),
            ("decodesInterpolatedLocalizedText", decodesInterpolatedLocalizedText),
            ("localePreferenceRanks", localePreferenceRanks),
        ]
        for (name, check) in checks {
            do {
                try check()
            } catch {
                FileHandle.standardError.write(
                    Data("FAILED check: \(name): \(error)\n".utf8)
                )
                throw error
            }
        }
        print("NexaPortableProgramDecoderHarness: \(checks.count) checks passed")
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

    private static func decodesRichNavigationLabels() throws {
        func snapshot(
            abi: UInt32,
            label: UInt64,
            labelRoots: [UInt64]? = nil,
            selectable: Bool = false,
            arguments: [FixtureValue] = []
        ) throws -> NexaPortableRuntimeSnapshot {
            let roots = labelRoots ?? [label]
            var nodes = [node(id: 103, kind: 9, arguments: [.i64(20)] + arguments, childSlots: [roots])]
            if roots.contains(104) {
                nodes.append(node(id: 104, kind: 3, arguments: [.constant(2)], childSlots: [[105]]))
                nodes.append(node(id: 105, kind: 9, arguments: [.i64(20)], childSlots: [[100]]))
            }
            if roots.contains(106) {
                nodes.append(node(id: 106, kind: 5, arguments: [.constant(4), .styleConstant(field: 200, index: 0)], childSlots: [[100]]))
            }
            if roots.contains(102) {
                nodes.append(node(id: 102, kind: 4, arguments: [.constant(2)], childSlots: [[100, 101]]))
            }
            if roots.contains(100) || roots.contains(102) || roots.contains(104) || roots.contains(106) {
                nodes.append(node(id: 100, kind: 1, arguments: [.constant(0)]))
            }
            if roots.contains(101) || roots.contains(102) {
                nodes.append(node(id: 101, kind: 1, arguments: [.constant(1), .constant(3)]))
            }
            return try makeSnapshot(
                nodes: nodes,
                roots: [103],
                constants: [
                    .string("Open"), .string("Details"), .f64(8),
                    .style(padding: nil, fontSize: 20, italic: false, alignmentCode: nil, selectable: selectable),
                    .f64(0),
                ],
                minimumRuntimeABI: abi,
                additionalTemplates: [TemplateFixture(
                    id: 20,
                    roots: [200],
                    nodes: [node(id: 200, kind: 1, arguments: [.constant(1)])]
                )]
            )
        }

        let rich = try NexaPortableProgramDecoder.decode(snapshot(abi: 13, label: 102))
        guard case let .navigateLabel(id, .row(rowID, spacing, children), destination) = rich.app.screens[0].content,
              id == 103, destination == 20, rowID == 102, spacing == 8,
              children.count == 2,
              case let .text(firstID, .constant(firstText)) = children[0],
              firstID == 100, firstText == "Open",
              case let .styled(styledID, style, .text(_, .constant(styledText))) = children[1],
              styledID == 101, style.fontSize == 20, styledText == "Details" else {
            throw HarnessError.expectation
        }

        let styled = try NexaPortableProgramDecoder.decode(snapshot(abi: 13, label: 101))
        guard case let .navigateLabel(_, .styled(_, style, .text(_, .constant(title))), _) = styled.app.screens[0].content,
              style.fontSize == 20, title == "Details" else {
            throw HarnessError.expectation
        }
        let legacy = try NexaPortableProgramDecoder.decode(snapshot(abi: 12, label: 101))
        guard case let .navigate(_, .constant(legacyTitle), _) = legacy.app.screens[0].content,
              legacyTitle == "Details" else {
            throw HarnessError.expectation
        }
        let text = try NexaPortableProgramDecoder.decode(snapshot(abi: 13, label: 100))
        guard case let .navigate(_, .constant(plainTitle), _) = text.app.screens[0].content,
              plainTitle == "Open" else {
            throw HarnessError.expectation
        }

        let invalidLabels = [
            try snapshot(abi: 12, label: 102),
            try snapshot(abi: 13, label: 102, labelRoots: [100, 101]),
            try snapshot(abi: 13, label: 104),
            try snapshot(abi: 13, label: 106),
            try snapshot(abi: 13, label: 101, selectable: true),
            try snapshot(abi: 13, label: 102, arguments: [.i64(42)]),
        ]
        for invalid in invalidLabels {
            do {
                _ = try NexaPortableProgramDecoder.decode(invalid)
                throw HarnessError.expectation
            } catch is NexaPortableProgramDecodeError {
                continue
            }
        }
    }

    /// Compiler-generated fixture also consumed by the Kotlin decoder suite.
    private static func decodesSharedNavigationLabelFixture() throws {
        guard let path = ProcessInfo.processInfo.environment["NEXA_NAVIGATION_LABEL_FIXTURE"] else { return }
        let program = try Data(contentsOf: URL(fileURLWithPath: path))
        let snapshot = NexaPortableRuntimeSnapshot(
            generation: 1,
            stateRevision: 0,
            program: program,
            state: NexaPortableStateSnapshot(generation: 1, stateRevision: 0, values: [])
        )
        let app = try NexaPortableProgramDecoder.decode(snapshot).app
        guard app.screens.count == 2,
              case let .column(_, gap, links) = app.screens[0].content,
              gap == 4, links.count == 3,
              case let .navigate(_, .constant(plainTitle), plainDestination) = links[0],
              case let .navigateLabel(_, .styled(_, style, .text(_, .constant(styledTitle))), styledDestination) = links[1],
              case let .navigateLabel(_, .row(_, spacing, rowChildren), richDestination) = links[2],
              plainTitle == "Plain link", styledTitle == "Styled link", style.fontSize == 20,
              spacing == 8, rowChildren.count == 2,
              case let .text(_, .constant(prefix)) = rowChildren[0],
              case let .styled(_, suffixStyle, .text(_, .constant(suffix))) = rowChildren[1],
              prefix == "Rich prefix", suffix == "Rich suffix", suffixStyle.fontSize == 24,
              plainDestination == app.screens[1].id,
              styledDestination == plainDestination, richDestination == plainDestination,
              case let .text(_, .constant(destinationText)) = app.screens[1].content,
              destinationText == "Destination" else {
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
        guard case let .virtualizedCount(id, .constant(count), rowTemplate, _) = decoded.app.screens[0].content,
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
        guard case let .virtualizedCount(_, countSource, _, _) = decoded.app.screens[0].content,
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
            // Above the ABI 15 host ceiling.
            try makeSnapshot(
                nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
                roots: [100], constants: [.string("Root")], minimumRuntimeABI: 16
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

    // MARK: - NXVS v1/v2 wire fixtures

    private enum ItemKeyFixture {
        case none
        case i64(Int64)
        case u64(UInt64)
        case string(String)
    }

    private struct NXVSEntry {
        let stateID: UInt32
        let owner: UInt32
        let mounted: UInt64
        let itemKey: ItemKeyFixture
        let app: String
        let tag: UInt8
        let payload: [UInt8]
    }

    private static func encodeNXVS(major: UInt16, entries: [NXVSEntry]) -> Data {
        var body = Writer()
        body.raw(Data("NXVS".utf8))
        body.u16(major)
        body.u16(0)
        body.u32(40)
        body.u32(0)
        body.u64(1)
        body.u64(3)
        body.u32(UInt32(entries.count))
        body.u32(0)
        for entry in entries {
            body.u32(entry.stateID)
            body.u32(entry.owner)
            if major == 2 {
                body.u64(entry.mounted)
                switch entry.itemKey {
                case .none: body.u8(0)
                case .i64(let value): body.u8(1); body.i64(value)
                case .u64(let value): body.u8(2); body.u64(value)
                case .string(let value): body.u8(3); body.string(value)
                }
                body.string(entry.app)
            }
            body.raw(Data(repeating: 3, count: 32))
            body.u8(entry.tag)
            body.raw(Data([0, 0, 0]))
            body.u32(UInt32(entry.payload.count))
            body.raw(Data(entry.payload))
        }
        var data = body.data
        let total = UInt32(data.count)
        data[36] = UInt8(total & 0xff)
        data[37] = UInt8((total >> 8) & 0xff)
        data[38] = UInt8((total >> 16) & 0xff)
        data[39] = UInt8((total >> 24) & 0xff)
        return data
    }

    private static func innerI32(_ value: Int32) -> [UInt8] {
        [2] + Array(value.littleEndianData)
    }

    private static func compositeRecordPayload() -> [UInt8] {
        // RECORD type 4: [I32 7, UTF8 "ready", LIST [BOOL true, F64 1.25]]
        var payload: [UInt8] = [8]
        payload += Array(UInt32(4).littleEndianData)
        payload += Array(UInt32(3).littleEndianData)
        payload += innerI32(7)
        payload += [6] + Array(UInt32(5).littleEndianData) + Array("ready".utf8)
        payload += [10] + Array(UInt32(2).littleEndianData)
        payload += [1, 1]
        payload += [5] + Array(Double(1.25).bitPattern.littleEndianData)
        return payload
    }

    private static func decodesNXVSv2InstancesAndComposites() throws {
        let canonical = NXVSEntry(
            stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
            tag: 8, payload: compositeRecordPayload()
        )
        let instance = NXVSEntry(
            stateID: 5, owner: 2, mounted: 7, itemKey: .i64(-1), app: "Demo",
            tag: 2, payload: Array(Int32(42).littleEndianData)
        )
        guard let decoded = NexaPortableStateSnapshot.decode(
            encodeNXVS(major: 2, entries: [canonical, instance]),
            appIdentity: "Demo"
        ), decoded.values.count == 2,
              decoded.values[0].identity.mountedInstance == 0,
              decoded.values[0].value == .composite(.record(
                  typeID: 4,
                  fields: [.i32(7), .utf8("ready"), .list([.bool(true), .f64(1.25)])]
              )),
              decoded.values[1].identity.mountedInstance == 7,
              decoded.values[1].identity.collectionItemKey == .i64(-1),
              decoded.values[1].value == .i32(42) else {
            throw HarnessError.expectation
        }

        // v1 still decodes to the canonical identity with the host app.
        let v1 = NXVSEntry(
            stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "",
            tag: 2, payload: Array(Int32(9).littleEndianData)
        )
        guard let decodedV1 = NexaPortableStateSnapshot.decode(
            encodeNXVS(major: 1, entries: [v1]),
            appIdentity: "Demo"
        ), decodedV1.values.first?.identity.app == "Demo",
              decodedV1.values.first?.identity.isCanonical == true,
              decodedV1.values.first?.value == .i32(9) else {
            throw HarnessError.expectation
        }
    }

    private static func rejectsMalformedNXVS() throws {
        let entry = NXVSEntry(
            stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
            tag: 2, payload: Array(Int32(1).littleEndianData)
        )
        let later = NXVSEntry(
            stateID: 5, owner: 2, mounted: 7, itemKey: .none, app: "Demo",
            tag: 2, payload: Array(Int32(2).littleEndianData)
        )
        var deep: [UInt8] = innerI32(7)
        for _ in 0..<65 {
            deep = [10] + Array(UInt32(1).littleEndianData) + deep
        }
        let malformed: [Data] = [
            // Duplicate full identity.
            encodeNXVS(major: 2, entries: [entry, entry]),
            // Out-of-order identities.
            encodeNXVS(major: 2, entries: [later, entry]),
            // Composite outer tag in a v1 record.
            encodeNXVS(major: 1, entries: [NXVSEntry(
                stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
                tag: 8, payload: compositeRecordPayload()
            )]),
            // Scalar root under the composite tag.
            encodeNXVS(major: 2, entries: [NXVSEntry(
                stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
                tag: 8, payload: innerI32(1)
            )]),
            // Trailing byte inside the composite payload.
            encodeNXVS(major: 2, entries: [NXVSEntry(
                stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
                tag: 8, payload: compositeRecordPayload() + [0]
            )]),
            // Depth past 64.
            encodeNXVS(major: 2, entries: [NXVSEntry(
                stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
                tag: 8, payload: deep
            )]),
            // List count exceeding remaining payload bytes.
            encodeNXVS(major: 2, entries: [NXVSEntry(
                stateID: 5, owner: 2, mounted: 0, itemKey: .none, app: "Demo",
                tag: 8, payload: [10] + Array(UInt32(5).littleEndianData)
            )]),
            // Unknown item-key tag in v2.
            encodeNXVS(major: 3, entries: [entry]),
        ]
        for data in malformed where NexaPortableStateSnapshot.decode(data, appIdentity: "Demo") != nil {
            throw HarnessError.expectation
        }
    }

    private static func compositeBoundTextFailsClosedAtMount() throws {
        let fingerprint = Data(repeating: 3, count: 32)
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 3,
            values: [NexaPortableStateValue(
                stateID: 5,
                declarationOwner: 2,
                typeFingerprint: fingerprint,
                value: .composite(.list([.i32(1)]))
            )]
        )
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.binding(7)], bindings: [7])],
            roots: [100],
            constants: [.string("Initial")],
            stateSchema: (
                [StateFixture(id: 5, owner: 2, fingerprint: fingerprint, initializer: 0, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: fingerprint, dependencies: [5])]
            ),
            state: state,
            minimumRuntimeABI: 6
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedProgramShape {
            return
        }
    }

    private static func extractionSnapshot(
        stateValue: NexaPortableBindingValue,
        path: [StepFixture],
        fallbackConstant: UInt32?,
        minimumRuntimeABI: UInt32 = 6,
        scalarFingerprintByte: UInt8 = 1
    ) throws -> NexaPortableRuntimeSnapshot {
        let slotFingerprint = Data(repeating: 9, count: 32)
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 3,
            values: [NexaPortableStateValue(
                stateID: 5,
                declarationOwner: 2,
                typeFingerprint: slotFingerprint,
                value: stateValue
            )]
        )
        return try makeSnapshot(
            nodes: [node(
                id: 100,
                kind: 1,
                arguments: [.extraction(binding: 7, rowIndexed: false, path: path, fallback: fallbackConstant)],
                bindings: [7]
            )],
            roots: [100],
            constants: [.string("none")],
            stateSchema: (
                [StateFixture(id: 5, owner: 2, fingerprint: slotFingerprint, initializer: nil, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: Data(repeating: scalarFingerprintByte, count: 32), dependencies: [5])]
            ),
            state: state,
            minimumRuntimeABI: minimumRuntimeABI
        )
    }

    private static func resolvesRecordFieldExtraction() throws {
        let snapshot = try extractionSnapshot(
            stateValue: .composite(.record(
                typeID: 4,
                fields: [.i32(7), .utf8("ready")]
            )),
            path: [.field(1)],
            fallbackConstant: nil
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        let key = NexaPortableBindingKey(nodeID: 100, bindingID: 7)
        guard case let .text(_, .extraction(source, fallback)) = decoded.app.screens[0].content,
              fallback == "ready",
              source.key == key,
              source.stateID == 5,
              source.owner == 2,
              !source.rowIndexed,
              source.path == [.field(1)],
              decoded.stateBindings[5] == [key],
              decoded.initialBindings.count == 1,
              decoded.initialBindings[0].key == key,
              decoded.initialBindings[0].value == .utf8("ready") else {
            throw HarnessError.expectation
        }
    }

    private static func resolvesEnumPayloadExtractionWithFallback() throws {
        // Variant mismatch uses the encoded scalar fallback constant.
        let mismatch = try extractionSnapshot(
            stateValue: .composite(.enumValue(typeID: 9, variant: 0, payload: nil)),
            path: [.enumPayload(1)],
            fallbackConstant: 0,
            scalarFingerprintByte: 3
        )
        let decodedMismatch = try NexaPortableProgramDecoder.decode(mismatch)
        guard case let .text(_, .extraction(source, fallback)) = decodedMismatch.app.screens[0].content,
              fallback == "none",
              source.fallbackValue == .utf8("none"),
              decodedMismatch.initialBindings.first?.value == .utf8("none") else {
            throw HarnessError.expectation
        }

        // Matching variant extracts the payload scalar.
        let match = try extractionSnapshot(
            stateValue: .composite(.enumValue(
                typeID: 9,
                variant: 1,
                payload: .i32(42)
            )),
            path: [.enumPayload(1)],
            fallbackConstant: 0,
            scalarFingerprintByte: 3
        )
        let decodedMatch = try NexaPortableProgramDecoder.decode(match)
        guard case let .text(_, .extraction(_, fallback)) = decodedMatch.app.screens[0].content,
              fallback == "42",
              decodedMatch.initialBindings.first?.value == .i32(42) else {
            throw HarnessError.expectation
        }
    }

    private static func resolvesRowIndexedExtraction() throws {
        let slotFingerprint = Data(repeating: 9, count: 32)
        let canonical = NexaPortableStateValue(
            stateID: 5,
            declarationOwner: 2,
            typeFingerprint: slotFingerprint,
            value: .composite(.record(typeID: 4, fields: [.i32(7)]))
        )
        let rowOne = NexaPortableStateValue(
            identity: NexaPortableStateIdentity(
                app: "Demo",
                declarationOwner: 2,
                mountedInstance: 7,
                collectionItemKey: .i64(1),
                stateID: 5
            ),
            typeFingerprint: slotFingerprint,
            value: .composite(.record(typeID: 4, fields: [.i32(8)]))
        )
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 3,
            values: [canonical, rowOne]
        )
        let snapshot = try makeSnapshot(
            nodes: [
                node(id: 100, kind: 8, arguments: [.constant(0)], childSlots: [[200]]),
                node(
                    id: 200,
                    kind: 1,
                    arguments: [.extraction(binding: 7, rowIndexed: true, path: [.field(0)], fallback: nil)],
                    bindings: [7]
                ),
            ],
            roots: [100],
            constants: [.i32(2)],
            stateSchema: (
                [StateFixture(id: 5, owner: 2, fingerprint: slotFingerprint, initializer: nil, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: Data(repeating: 3, count: 32), dependencies: [5])]
            ),
            state: state,
            minimumRuntimeABI: 6
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .virtualizedCount(_, _, rowTemplate, _) = decoded.app.screens[0].content,
              case let .text(_, .extraction(source, fallback)) = rowTemplate,
              source.rowIndexed,
              fallback == "7",
              // Row 1 resolves its item-keyed instance through the same
              // extraction the host applies per row.
              nexaPortableApplyExtraction(rowOne.value, path: source.path) == .i32(8) else {
            throw HarnessError.expectation
        }
    }

    private static func extractsEveryStepKind() throws {
        let value = NexaPortableCompositeValue.record(typeID: 4, fields: [
            .list([
                .enumValue(
                    typeID: 9,
                    variant: 1,
                    payload: .list([.i32(5), .i32(6), .i32(7)])
                ),
            ]),
        ])
        let path: [StepFixture] = [.field(0), .index(0), .enumPayload(1), .listLength]
        let snapshot = try extractionSnapshot(
            stateValue: .composite(value),
            path: path,
            fallbackConstant: nil
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .text(_, .extraction(source, fallback)) = decoded.app.screens[0].content,
              fallback == "3",
              source.path == [.field(0), .index(0), .enumPayload(variant: 1), .listLength],
              decoded.initialBindings.first?.value == .i32(3) else {
            throw HarnessError.expectation
        }
    }

    private static func bindsExtractionPathAtSixtyFourSteps() throws {
        var nested = NexaPortableCompositeValue.i32(7)
        for _ in 0..<64 {
            nested = .record(typeID: 1, fields: [nested])
        }
        let snapshot = try extractionSnapshot(
            stateValue: .composite(nested),
            path: Array(repeating: StepFixture.field(0), count: 64),
            fallbackConstant: nil
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .text(_, .extraction(source, fallback)) = decoded.app.screens[0].content,
              fallback == "7",
              source.path.count == 64 else {
            throw HarnessError.expectation
        }
    }

    private static func rejectsExtractionPathAboveBound() throws {
        let snapshot = try extractionSnapshot(
            stateValue: .composite(.record(typeID: 1, fields: [.i32(7)])),
            path: Array(repeating: StepFixture.field(0), count: 65),
            fallbackConstant: nil
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.invalidPayload {
            return
        }
    }

    /// Optional committed ABI 6 extraction fixture (Track 1's
    /// `crates/nexa-compiler/tests/fixtures/portable-extraction-abi6.nxb`).
    /// Asserts the exact pinned bytes, both binding modes, every step kind,
    /// the ABI 6 gate, and the native mount subset through the production
    /// tag-7 reader.
    private static func decodesExtractionWireFixture() throws {
        guard let path = CommandLine.arguments.dropFirst().first else { return }
        let program = try Data(contentsOf: URL(fileURLWithPath: path))
        let digest = SHA256.hash(data: program).map { String(format: "%02x", $0) }.joined()
        guard digest == "37970782444481fcad1f1fc58e1bf8eb5b2c6c70ea186e4dfd2e19d94abe6971" else {
            throw HarnessError.expectation
        }

        let records = try NexaPortableProgramDecoder.extractionWireRecords(in: program)
        guard records == [
            NexaPortableProgramDecoder.ExtractionWireRecord(
                bindingID: 9,
                rowIndexed: false,
                path: [.field(3), .index(7), .listLength, .enumPayload(variant: 2)],
                fallback: 1
            ),
            NexaPortableProgramDecoder.ExtractionWireRecord(
                bindingID: 9,
                rowIndexed: true,
                path: [.enumPayload(variant: 1), .listLength, .index(4), .field(0)],
                fallback: 0
            ),
        ] else {
            throw HarnessError.expectation
        }

        // The same bytes must not parse below ABI 6 (aggregate constants and
        // tag-7 extraction both require it).
        do {
            _ = try NexaPortableProgramDecoder.extractionWireRecords(
                in: program,
                minimumRuntimeABI: 5
            )
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedVersion {
        }

        // Tag-7 records parse, then the fixture's two-argument Text node is
        // rejected by the mount subset before any tree is committed: a
        // multi-argument Text must be interpolated localization whose first
        // argument is the constant key, and the leading extraction fails
        // closed with that diagnostic.
        let emptyState = NexaPortableStateSnapshot(generation: 1, stateRevision: 0, values: [])
        let snapshot = NexaPortableRuntimeSnapshot(
            generation: 1,
            stateRevision: 0,
            program: program,
            state: emptyState
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedProgramShape(
            "interpolated text requires a constant localization key") {
        }
    }

    private static func rejectsExtractionBelowABI6() throws {
        let snapshot = try extractionSnapshot(
            stateValue: .composite(.record(typeID: 4, fields: [.utf8("ready")])),
            path: [.field(0)],
            fallbackConstant: nil,
            minimumRuntimeABI: 5
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedVersion {
            return
        }
    }

    private static func decodesAbi7StyleConstantOnText() throws {
        let snapshot = try makeSnapshot(
            nodes: [
                node(id: 100, kind: 1, arguments: [.constant(0), .constant(1)]),
            ],
            roots: [100],
            constants: [
                .string("Hello"),
                .style(padding: [1, 2, 3, 4], fontSize: 20, italic: true, alignmentCode: nil),
            ],
            minimumRuntimeABI: 7
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .styled(id, style, child) = decoded.app.screens[0].content,
              id == 100,
              style.padding == [1, 2, 3, 4],
              style.fontSize == 20,
              style.italic,
              style.margin == nil,
              style.background == nil,
              case let .text(_, .constant(value)) = child,
              value == "Hello" else {
            throw HarnessError.expectation
        }
    }

    private static func rejectsStyleConstantBelowABI7() throws {
        let snapshot = try makeSnapshot(
            nodes: [
                node(id: 100, kind: 1, arguments: [.constant(0)]),
            ],
            roots: [100],
            constants: [
                .string("Hello"),
                .style(padding: nil, fontSize: nil, italic: false, alignmentCode: nil),
            ],
            minimumRuntimeABI: 6
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedVersion {
            return
        }
    }

    private static func decodesInterpolatedLocalizedText() throws {
        let state = NexaPortableStateSnapshot(
            generation: 1,
            stateRevision: 3,
            values: [
                NexaPortableStateValue(
                    stateID: 5,
                    declarationOwner: 2,
                    typeFingerprint: Data(repeating: 1, count: 32),
                    value: .utf8("Ada")
                ),
            ]
        )
        let snapshot = try makeSnapshot(
            nodes: [
                node(
                    id: 100, kind: 1,
                    arguments: [.constant(0), .binding(7)],
                    bindings: [7]
                ),
            ],
            roots: [100],
            constants: [.string("Hello, {name}"), .string("Ada")],
            stateSchema: (
                [StateFixture(id: 5, owner: 2, fingerprint: Data(repeating: 1, count: 32), initializer: 1, dependencies: [7])],
                [BindingFixture(id: 7, fingerprint: Data(repeating: 1, count: 32), dependencies: [5])]
            ),
            state: state,
            minimumRuntimeABI: 7
        )
        let decoded = try NexaPortableProgramDecoder.decode(snapshot)
        guard case let .text(_, .interpolated(key, arguments)) = decoded.app.screens[0].content,
              key == "Hello, {name}",
              arguments.count == 1,
              case .binding = arguments[0] else {
            throw HarnessError.expectation
        }
        // Formatter: named hole sequential, positional indexed.
        guard nexaPortableFormatInterpolated("Hello, {name}", arguments: ["Ada"]) == "Hello, Ada",
              nexaPortableFormatInterpolated("{}-{1}-{}", arguments: ["a", "b"]) == "a-b-b" else {
            throw HarnessError.expectation
        }
    }

    private static func localePreferenceRanks() throws {
        guard NexaPortableLocalePreference.rank(catalogLocale: "en-US", preferredLocale: "en-us") == 0,
              NexaPortableLocalePreference.rank(catalogLocale: "en_US", preferredLocale: "en-US") == 0,
              NexaPortableLocalePreference.rank(catalogLocale: "en", preferredLocale: "en-US") == 1,
              NexaPortableLocalePreference.rank(catalogLocale: "en-GB", preferredLocale: "en") == 1,
              NexaPortableLocalePreference.rank(catalogLocale: "fr", preferredLocale: "en-US") == 2,
              NexaPortableLocalePreference.rank(catalogLocale: "en", preferredLocale: "") == 2 else {
            throw HarnessError.expectation
        }
    }

    private static func rejectsFutureABIPrograms() throws {
        let current = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
            roots: [100],
            constants: [.string("Root")],
            minimumRuntimeABI: 15
        )
        _ = try NexaPortableProgramDecoder.decode(current)
        let snapshot = try makeSnapshot(
            nodes: [node(id: 100, kind: 1, arguments: [.constant(0)])],
            roots: [100],
            constants: [.string("Root")],
            minimumRuntimeABI: 16
        )
        do {
            _ = try NexaPortableProgramDecoder.decode(snapshot)
            throw HarnessError.expectation
        } catch NexaPortableProgramDecodeError.unsupportedVersion {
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
        case styleConstant(field: UInt8, index: UInt32)
        case extraction(
            binding: UInt32,
            rowIndexed: Bool,
            path: [StepFixture],
            fallback: UInt32?
        )
    }

    private enum StepFixture {
        case field(UInt32)
        case index(UInt32)
        case listLength
        case enumPayload(UInt32)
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
            case let .style(padding, fontSize, italic, alignmentCode, selectable):
                typesAndConstants.u8(10)
                func edge(_ values: [Double]?) {
                    if let values {
                        typesAndConstants.u8(1)
                        for value in values { typesAndConstants.double(value) }
                    } else {
                        typesAndConstants.u8(0)
                    }
                }
                func optF64(_ value: Double?) {
                    if let value {
                        typesAndConstants.u8(1)
                        typesAndConstants.double(value)
                    } else {
                        typesAndConstants.u8(0)
                    }
                }
                edge(padding)
                edge(nil)
                for _ in 0..<6 { optF64(nil) }
                typesAndConstants.u8(0); typesAndConstants.u8(0)
                for _ in 0..<4 { optF64(nil) }
                if let alignmentCode {
                    typesAndConstants.u8(1); typesAndConstants.u8(alignmentCode)
                } else {
                    typesAndConstants.u8(0)
                }
                typesAndConstants.u8(0)
                typesAndConstants.u8(0)
                for _ in 0..<6 { optF64(nil) }
                typesAndConstants.u8(0)
                typesAndConstants.u8(0)
                optF64(fontSize)
                typesAndConstants.u8(0); typesAndConstants.u8(0); typesAndConstants.u8(0)
                typesAndConstants.u8(0)
                typesAndConstants.u8(0)
                optF64(nil); optF64(nil)
                typesAndConstants.u8(italic ? 1 : 0)
                typesAndConstants.u8(0); typesAndConstants.u8(0); typesAndConstants.u8(selectable ? 1 : 0)
                typesAndConstants.u8(0); typesAndConstants.u8(0)
                typesAndConstants.u8(0)
                typesAndConstants.u8(0)
                typesAndConstants.u8(0)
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
                    case let .styleConstant(field, index):
                        template.u8(8); template.u8(field)
                        template.u8(1); template.u32(index)
                    case let .extraction(binding, rowIndexed, path, fallback):
                        template.u8(7)
                        template.u32(binding)
                        template.u8(rowIndexed ? 1 : 0)
                        if let fallback {
                            template.u8(1)
                            template.u32(fallback)
                        } else {
                            template.u8(0)
                        }
                        template.u32(UInt32(path.count))
                        for step in path {
                            switch step {
                            case .field(let index):
                                template.u8(1); template.u32(index)
                            case .index(let index):
                                template.u8(2); template.u32(index)
                            case .listLength:
                                template.u8(3)
                            case .enumPayload(let variant):
                                template.u8(4); template.u32(variant)
                            }
                        }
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
        case style(padding: [Double]?, fontSize: Double?, italic: Bool, alignmentCode: UInt8?, selectable: Bool = false)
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
