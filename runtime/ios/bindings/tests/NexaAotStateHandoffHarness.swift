import Foundation

@main
enum NexaAotStateHandoffHarness {
    static func main() throws {
        let identity = NexaAotStateIdentity(
            appIdentity: "dev.nexa.handoff",
            declarationOwner: 7,
            mountedInstance: 11,
            collectionItemKey: .string("row-1"),
            stateDeclaration: 13
        )
        let context = NexaAotStateHandoffContext(
            appIdentity: identity.appIdentity,
            hostID: "ios.host",
            sourceReleaseSequence: 4,
            sourceGeneration: 8,
            snapshotRevision: 15,
            sourceSchemaDigest: Data(repeating: 1, count: 32),
            candidateArtifactDigest: Data(repeating: 2, count: 32)
        )
        let entry = NexaAotStateEntry(
            identity: identity,
            typeFingerprint: Data(repeating: 3, count: 32),
            value: .record([NexaAotStateField(fieldID: 1, value: .list([.i32(42)]))])
        )
        let input = NexaAotStateHandoffInput(context: context, navigationPath: [1, 2], entries: [entry])
        try NexaAotStateHandoffPreflight.validate(input)

        try expectError(.duplicateIdentity) {
            try NexaAotStateHandoffPreflight.validate(
                NexaAotStateHandoffInput(context: context, navigationPath: [], entries: [entry, entry])
            )
        }
        let foreign = NexaAotStateEntry(
            identity: NexaAotStateIdentity(
                appIdentity: "dev.attacker",
                declarationOwner: 7,
                mountedInstance: 11,
                collectionItemKey: nil,
                stateDeclaration: 13
            ),
            typeFingerprint: entry.typeFingerprint,
            value: .null
        )
        try expectError(.invalidIdentity) {
            try NexaAotStateHandoffPreflight.validate(
                NexaAotStateHandoffInput(context: context, navigationPath: [], entries: [foreign])
            )
        }
        print("Nexa iOS AOT handoff preflight: bounds and full identities validated")
    }

    private static func expectError(
        _ expected: NexaAotStateHandoffPreflightError,
        _ body: () throws -> Void
    ) throws {
        do {
            try body()
            throw HarnessError.expectedFailure
        } catch let error as NexaAotStateHandoffPreflightError where error == expected {
            return
        }
    }
}

private enum HarnessError: Error {
    case expectedFailure
}
