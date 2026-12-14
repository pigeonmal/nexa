import Foundation

/// Proves the NXVS v2 publication contract: a snapshot replace keeps the
/// exact same observed box for unchanged identities, updates only changed
/// entries, and bumps the structural version only when identities appear or
/// disappear.
@main
enum NexaPortableBindingStoreHarness {
    @MainActor
    static func main() {
        guard let runtime = NexaPortableRuntime(initialGeneration: 1) else {
            fatalError("could not create the portable runtime")
        }
        let store = runtime.makeBindingStore()
        let fingerprint = Data(repeating: 3, count: 32)

        func identity(_ stateID: UInt32, mounted: UInt64 = 0) -> NexaPortableStateIdentity {
            NexaPortableStateIdentity(
                app: "Demo",
                declarationOwner: 2,
                mountedInstance: mounted,
                collectionItemKey: nil,
                stateID: stateID
            )
        }

        let first = NexaPortableStateValue(
            identity: identity(5),
            typeFingerprint: fingerprint,
            value: .i32(1)
        )
        let second = NexaPortableStateValue(
            identity: identity(6),
            typeFingerprint: fingerprint,
            value: .utf8("stable")
        )

        store.replaceStateSnapshot([first, second])
        guard let firstBox = store.stateBox(forIdentity: first.identity),
              let secondBox = store.stateBox(forIdentity: second.identity) else {
            fatalError("initial snapshot did not create per-identity boxes")
        }

        // Unchanged snapshot: exact same observed objects, no structural bump.
        let structure = store.stateStructureVersion
        store.replaceStateSnapshot([first, second])
        guard store.stateBox(forIdentity: first.identity) === firstBox,
              store.stateBox(forIdentity: second.identity) === secondBox,
              store.stateStructureVersion == structure else {
            fatalError("unchanged snapshot replaced a box or bumped the structure version")
        }

        // Changed entry: only that box updates.
        let changed = NexaPortableStateValue(
            identity: first.identity,
            typeFingerprint: fingerprint,
            value: .i32(2)
        )
        store.replaceStateSnapshot([changed, second])
        guard store.stateBox(forIdentity: first.identity) === firstBox,
              firstBox.value == .i32(2),
              store.stateBox(forIdentity: second.identity) === secondBox,
              secondBox.value == .utf8("stable"),
              store.stateStructureVersion == structure else {
            fatalError("changed entry did not update exactly its own box")
        }

        // Added identity: structural bump, existing boxes retained.
        let added = NexaPortableStateValue(
            identity: identity(7, mounted: 9),
            typeFingerprint: fingerprint,
            value: .bool(true)
        )
        store.replaceStateSnapshot([changed, second, added])
        guard store.stateStructureVersion == structure &+ 1,
              store.stateBox(forIdentity: first.identity) === firstBox,
              store.stateBox(forIdentity: added.identity) != nil else {
            fatalError("added identity did not bump structure or replaced an existing box")
        }

        // Removed identity: structural bump and box released.
        store.replaceStateSnapshot([changed])
        guard store.stateStructureVersion == structure &+ 2,
              store.stateBox(forIdentity: second.identity) == nil,
              store.value(forIdentity: second.identity) == nil,
              store.sortedStateValues == [changed] else {
            fatalError("removed identity was retained")
        }

        print("NexaPortableBindingStoreHarness: per-identity publication checks passed")
    }
}
