import XCTest

final class NexaHotReloadInteractionTests: XCTestCase {
    private func assertDirection(
        _ direction: UIUserInterfaceLayoutDirection,
        in app: XCUIApplication,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        let start = app.staticTexts["Row Start"]
        let end = app.staticTexts["Row End"]
        XCTAssertTrue(start.waitForExistence(timeout: 10), file: file, line: line)
        XCTAssertTrue(end.waitForExistence(timeout: 10), file: file, line: line)
        if direction == .rightToLeft {
            XCTAssertGreaterThan(start.frame.minX, end.frame.minX, "RTL should place Start after End", file: file, line: line)
        } else {
            XCTAssertLessThan(start.frame.minX, end.frame.minX, "LTR should place Start before End", file: file, line: line)
        }
    }

    func testUpdatedActionsRunAndNavigationSurvivesReload() {
        let app = XCUIApplication()
        app.launch()

        XCTAssertTrue(app.staticTexts["Home Screen"].waitForExistence(timeout: 45))
        XCTAssertFalse(app.buttons["Invalid Root Back"].exists)
        assertDirection(.rightToLeft, in: app)
        let stackUnderlay = app.staticTexts["Stack Underlay"]
        let stackOverlay = app.staticTexts["Stack Overlay V1"]
        XCTAssertTrue(stackUnderlay.waitForExistence(timeout: 10))
        XCTAssertTrue(stackOverlay.waitForExistence(timeout: 10))
        XCTAssertEqual(stackUnderlay.frame.midX, stackOverlay.frame.midX, accuracy: 2, "Stack children should share their horizontal center")
        XCTAssertEqual(stackUnderlay.frame.midY, stackOverlay.frame.midY, accuracy: 2, "Stack children should share their vertical center")
        let accessibleButton = app.buttons["Accessible Action V1"]
        XCTAssertTrue(accessibleButton.waitForExistence(timeout: 10), "Accessibility role and label should expose a button")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Link V1").firstMatch.waitForExistence(timeout: 10), "the link accessibility label should be discoverable")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Header V1").firstMatch.waitForExistence(timeout: 10), "the header accessibility label should be discoverable")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Image V1").firstMatch.waitForExistence(timeout: 10), "the image accessibility label should be discoverable")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Plain V1").firstMatch.waitForExistence(timeout: 10), "Accessibility with no explicit role should remain discoverable")
        XCTAssertTrue(app.staticTexts["Count: 0"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Presses: 0"].waitForExistence(timeout: 10))

        let temporaryDirectory = FileManager.default.temporaryDirectory
        let readyPath = temporaryDirectory.appendingPathComponent("nexa-hot-reload-ready")
        try? "__READY_TOKEN__".write(to: readyPath, atomically: true, encoding: .utf8)
        XCTAssertTrue(app.buttons["Accessible Action V2"].waitForExistence(timeout: 180), "the updated accessibility label should hot reload")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Link V2").firstMatch.waitForExistence(timeout: 10), "the updated link label should hot reload")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Header V2").firstMatch.waitForExistence(timeout: 10), "the updated header label should hot reload")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Image V2").firstMatch.waitForExistence(timeout: 10), "the updated image label should hot reload")
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Plain V2").firstMatch.waitForExistence(timeout: 10), "the updated plain label should hot reload")
        assertDirection(.leftToRight, in: app)
        XCTAssertTrue(app.staticTexts["Stack Overlay V2"].waitForExistence(timeout: 10))
        let reloadReadyPath = temporaryDirectory.appendingPathComponent("nexa-hot-reload-patched")
        try? "__PATCHED_TOKEN__".write(to: reloadReadyPath, atomically: true, encoding: .utf8)
        let verifiedPath = temporaryDirectory.appendingPathComponent("nexa-hot-reload-verified")
        let verificationDeadline = Date().addingTimeInterval(30)
        while Date() < verificationDeadline {
            if let verified = try? String(contentsOf: verifiedPath, encoding: .utf8), verified == "__VERIFIED_TOKEN__" {
                break
            }
            Thread.sleep(forTimeInterval: 0.1)
        }
        XCTAssertEqual(try? String(contentsOf: verifiedPath, encoding: .utf8), "__VERIFIED_TOKEN__", "the shell harness should verify the patched accessibility labels before continuing")

        let increment = app.buttons["Increment"]
        XCTAssertTrue(increment.waitForExistence(timeout: 10))
        increment.tap()
        XCTAssertTrue(app.staticTexts["Count: 10"].waitForExistence(timeout: 10))
        let pressable = app.buttons["Press me"]
        XCTAssertTrue(pressable.waitForExistence(timeout: 10))
        pressable.tap()
        XCTAssertTrue(app.staticTexts["Presses: 10"].waitForExistence(timeout: 10))

        let openDetails = app.buttons["Open Details"]
        XCTAssertTrue(openDetails.waitForExistence(timeout: 10))
        openDetails.tap()
        XCTAssertTrue(app.staticTexts["Details V1"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["Return to Home"].waitForExistence(timeout: 10))

        let pick = app.buttons["Pick contact"]
        XCTAssertTrue(pick.waitForExistence(timeout: 10))
        pick.tap()
        let alice = app.buttons["Choose Alice"]
        XCTAssertTrue(alice.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["Hidden Picker Back"].exists)
        alice.tap()
        XCTAssertTrue(app.staticTexts["Picked: Alice"].waitForExistence(timeout: 10))

        pick.tap()
        let cancel = app.buttons["Cancel picking"]
        XCTAssertTrue(cancel.waitForExistence(timeout: 10))
        cancel.tap()
        XCTAssertTrue(app.staticTexts["Picked: Cancelled"].waitForExistence(timeout: 10))

        let goHome = app.buttons["Go Home"]
        XCTAssertTrue(goHome.waitForExistence(timeout: 10))
        goHome.tap()
        XCTAssertTrue(app.staticTexts["Home Screen"].waitForExistence(timeout: 10))
        assertDirection(.leftToRight, in: app)
        let reloadedStackOverlay = app.staticTexts["Stack Overlay V2"]
        XCTAssertTrue(reloadedStackOverlay.waitForExistence(timeout: 10))
        XCTAssertEqual(stackUnderlay.frame.midX, reloadedStackOverlay.frame.midX, accuracy: 2, "updated Stack children should remain horizontally aligned")
        XCTAssertEqual(stackUnderlay.frame.midY, reloadedStackOverlay.frame.midY, accuracy: 2, "updated Stack children should remain vertically aligned")
        XCTAssertTrue(app.buttons["Accessible Action V2"].exists)
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Link V2").firstMatch.exists)
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Header V2").firstMatch.exists)
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Image V2").firstMatch.exists)
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "Accessible Plain V2").firstMatch.exists)
        XCTAssertTrue(app.staticTexts["Count: 10"].exists)
        XCTAssertTrue(app.staticTexts["Presses: 10"].exists)
        increment.tap()
        XCTAssertTrue(app.staticTexts["Count: 20"].waitForExistence(timeout: 10))
        pressable.tap()
        XCTAssertTrue(app.staticTexts["Presses: 20"].waitForExistence(timeout: 10))
    }
}
