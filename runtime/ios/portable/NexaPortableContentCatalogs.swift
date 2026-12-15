import Foundation

/// Deterministic multi-catalog locale preference, shared by the OTA
/// catalog set and the portable resolver merge.
enum NexaPortableLocalePreference {
    static func normalized(_ locale: String) -> String {
        locale.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "_", with: "-")
            .lowercased()
    }

    /// 0 = exact locale match, 1 = language-prefix match (same language
    /// subtag), 2 = first-wins fallback.
    static func rank(catalogLocale: String, preferredLocale: String) -> Int {
        let catalog = normalized(catalogLocale)
        let preferred = normalized(preferredLocale)
        guard !catalog.isEmpty, !preferred.isEmpty else { return 2 }
        if catalog == preferred { return 0 }
        let catalogLanguage = catalog.split(separator: "-", maxSplits: 1).first ?? ""
        let preferredLanguage = preferred.split(separator: "-", maxSplits: 1).first ?? ""
        return !catalogLanguage.isEmpty && catalogLanguage == preferredLanguage ? 1 : 2
    }
}

/// One `#rrggbb` / `#rrggbbaa` theme color token value, parsed off-main at
/// catalog install/startup time (never per frame).
struct NexaPortableThemeColor: Sendable, Equatable {
    let red: UInt8
    let green: UInt8
    let blue: UInt8
    let alpha: UInt8

    init(red: UInt8, green: UInt8, blue: UInt8, alpha: UInt8 = 0xff) {
        self.red = red
        self.green = green
        self.blue = blue
        self.alpha = alpha
    }

    init?(hexString: String) {
        guard hexString.hasPrefix("#") else { return nil }
        let hex = hexString.dropFirst()
        guard hex.count == 6 || hex.count == 8 else { return nil }
        func component(_ offset: String.Index) -> UInt8? {
            let end = hex.index(offset, offsetBy: 2)
            return UInt8(hex[offset..<end], radix: 16)
        }
        let start = hex.startIndex
        guard let red = component(start),
              let green = component(hex.index(start, offsetBy: 2)),
              let blue = component(hex.index(start, offsetBy: 4)) else { return nil }
        let alpha: UInt8
        if hex.count == 8 {
            guard let parsed = component(hex.index(start, offsetBy: 6)) else { return nil }
            alpha = parsed
        } else {
            alpha = 0xff
        }
        self.red = red
        self.green = green
        self.blue = blue
        self.alpha = alpha
    }
}

/// Immutable string/theme catalog lookup for exactly one selected artifact.
/// Static localized text compiles to a string constant equal to its key, so
/// the host resolves `catalog[key] ?? constant` at render time; a missing
/// catalog or key leaves the compiled constant untouched. Catalogs are
/// parsed by the OTA layer at install/startup and merged here (first catalog
/// by sorted resource id wins per key/token), never re-parsed per frame.
struct NexaPortableContentCatalogResolver: Sendable {
    let artifactDigest: Data
    private let stringsByKey: [String: String]
    private let themeByToken: [String: String]

    init(artifactDigest: Data, stringsByKey: [String: String], themeByToken: [String: String]) {
        self.artifactDigest = artifactDigest
        self.stringsByKey = stringsByKey
        self.themeByToken = themeByToken
    }

    static let empty = NexaPortableContentCatalogResolver(
        artifactDigest: Data(), stringsByKey: [:], themeByToken: [:])

    /// `catalog[key] ?? fallback` — the fallback is the compiled constant.
    func localizedText(_ key: String, fallback: String) -> String {
        stringsByKey[key] ?? fallback
    }

    func stringValue(forKey key: String) -> String? { stringsByKey[key] }

    func themeToken(_ name: String) -> String? { themeByToken[name] }

    /// Theme token value, or `fallback` when the token is absent.
    func themeValue(forToken name: String, fallback: String) -> String {
        themeByToken[name] ?? fallback
    }

    func themeColor(forToken name: String) -> NexaPortableThemeColor? {
        themeByToken[name].flatMap(NexaPortableThemeColor.init(hexString:))
    }

    /// Theme color, or the compiled/default `fallback` when absent/malformed.
    func themeColor(forToken name: String, fallback: NexaPortableThemeColor) -> NexaPortableThemeColor {
        themeColor(forToken: name) ?? fallback
    }
}
