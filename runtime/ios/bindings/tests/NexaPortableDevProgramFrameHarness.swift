import Foundation

@main
enum NexaPortableDevProgramFrameHarness {
    static func main() {
        var checks = 0

        var baseline = Data("NXPF".utf8)
        baseline.append(contentsOf: [8, 7, 6, 5, 4, 3, 2, 1])
        baseline.append(contentsOf: [3, 0, 0, 0])
        baseline.append(contentsOf: [0x4e, 0x58, 0x42])
        guard case let .baseline(revision, program) = try? NexaPortableDevProgramFrameDecoder.decode(baseline),
              revision == 0x0102_0304_0506_0708,
              program == Data([0x4e, 0x58, 0x42]) else {
            fatalError("NXPF little-endian baseline decode failed")
        }
        checks += 1

        guard case let .delta(delta) = try? NexaPortableDevProgramFrameDecoder.decode(Data("NXPD".utf8)),
              delta == Data("NXPD".utf8) else {
            fatalError("NXPD frame dispatch failed")
        }
        checks += 1

        var activation = NexaPortableDevBaselineSlot(active: "last-known-good", revision: 12)
        guard activation.stage("candidate", revision: 13),
              activation.active == "last-known-good",
              activation.activeRevision == 12,
              activation.displayed == "candidate",
              activation.displayedRevision == 13,
              activation.acknowledgementRevision == 12 else {
            fatalError("NXPF candidate was not staged transactionally")
        }
        checks += 1
        guard activation.rollbackCandidate(),
              activation.active == "last-known-good",
              activation.displayed == "last-known-good",
              activation.activeRevision == 12,
              activation.acknowledgementRevision == 12 else {
            fatalError("NXPF rollback changed the last known good baseline")
        }
        checks += 1
        guard activation.stage("confirmed", revision: 13),
              activation.confirmCandidate(),
              activation.active == "confirmed",
              activation.activeRevision == 13,
              activation.acknowledgementRevision == 13 else {
            fatalError("NXPF mounted candidate did not commit")
        }
        checks += 1

        var deltaActivation = NexaPortableDevBaselineSlot(active: "mounted", revision: 21)
        guard deltaActivation.stageRevision(22),
              deltaActivation.displayedRevision == 22,
              deltaActivation.acknowledgementRevision == 21 else {
            fatalError("NXPD revision was acknowledged before mount confirmation")
        }
        checks += 1
        guard deltaActivation.confirmCandidate(),
              deltaActivation.acknowledgementRevision == 22 else {
            fatalError("NXPD revision was not acknowledged after mount confirmation")
        }
        checks += 1

        expect(.truncatedBaseline, Data("NXPF".utf8))
        expect(.emptyProgram, Data("NXPF".utf8) + Data(repeating: 0, count: 12))
        expect(.invalidBaselineLength, Data("NXPF".utf8) + Data(repeating: 0, count: 8) + Data([1, 0, 0, 0]))
        expect(.invalidMagic, Data("NOPE".utf8))
        expect(.frameTooLarge, Data(repeating: 0, count: NexaPortableDevProgramFrameDecoder.maximumFrameBytes + 1))

        print("NexaPortableDevProgramFrameHarness: \(checks + 5) checks passed")
    }

    private static func expect(_ expected: NexaPortableDevProgramFrameError, _ data: Data) {
        do {
            _ = try NexaPortableDevProgramFrameDecoder.decode(data)
            fatalError("Expected frame decoder error \(expected)")
        } catch let error as NexaPortableDevProgramFrameError {
            guard error == expected else {
                fatalError("Expected frame decoder error \(expected), got \(error)")
            }
        } catch {
            fatalError("Unexpected frame decoder error: \(error)")
        }
    }
}
