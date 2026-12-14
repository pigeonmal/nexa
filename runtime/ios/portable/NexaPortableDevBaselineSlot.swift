/// Stages full program snapshots separately from the active mounted program.
/// A host promotes the candidate only after its render boundary succeeds.
struct NexaPortableDevBaselineSlot<Value> {
    private(set) var active: Value?
    private(set) var activeRevision: UInt64?
    private(set) var candidate: Value?
    private(set) var stagedRevision: UInt64?

    init(active: Value? = nil, revision: UInt64? = nil) {
        self.active = active
        activeRevision = revision
        stagedRevision = nil
    }

    var displayed: Value? { candidate ?? active }
    var hasCandidate: Bool {
        if case nil = candidate { return false }
        return true
    }
    var hasPendingRevision: Bool {
        if case nil = stagedRevision { return false }
        return true
    }
    var displayedRevision: UInt64? { stagedRevision ?? activeRevision }
    var acknowledgementRevision: UInt64? { activeRevision }

    mutating func stage(_ value: Value, revision: UInt64) -> Bool {
        guard !hasPendingRevision else { return false }
        candidate = value
        stagedRevision = revision
        return true
    }

    mutating func stageRevision(_ revision: UInt64) -> Bool {
        guard !hasPendingRevision else { return false }
        stagedRevision = revision
        return true
    }

    @discardableResult
    mutating func confirmCandidate() -> Bool {
        guard let stagedRevision else { return false }
        if let candidate { active = candidate }
        activeRevision = stagedRevision
        self.candidate = nil
        self.stagedRevision = nil
        return true
    }

    @discardableResult
    mutating func rollbackCandidate() -> Bool {
        guard hasPendingRevision else { return false }
        candidate = nil
        stagedRevision = nil
        return true
    }

}
