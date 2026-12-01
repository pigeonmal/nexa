import Foundation
import SwiftUI

/// Route token encapsulating unique entry identity, target screen and navigator for SwiftUI NavigationStack.
struct NexaDevRoute: Hashable, Identifiable {
    let entryId: String
    let screen: String
    let navigatorId: String
    let values: [String: Any]
    var id: String { entryId }

    var token: String { entryId }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.entryId == rhs.entryId
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(entryId)
    }
}

struct NexaDevPresentedRoute: Identifiable {
    let route: NexaDevRoute
    let presentation: String
    let detents: [Double]
    var id: String { route.entryId }
    var stackIdentity: String { "\(route.navigatorId)/modal/\(route.entryId)" }
}

struct NexaDevNavigationStackIdentityKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

struct NexaDevNavigationPathKey: EnvironmentKey {
    static var defaultValue: Binding<[NexaDevRoute]>? { nil }
}

struct NexaDevTabIndexKey: EnvironmentKey {
    static let defaultValue: Int32 = 0
}

struct NexaDevSelectedTabIndexKey: EnvironmentKey {
    static let defaultValue: Int32 = 0
}

struct NexaDevTabReselectToRootKey: EnvironmentKey {
    static let defaultValue = false
}

struct NexaDevHideTabBarWhenPushedKey: EnvironmentKey {
    static let defaultValue = false
}

struct NexaDevCustomTabBarPresentKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var nexaDevNavigationStackIdentity: String? {
        get { self[NexaDevNavigationStackIdentityKey.self] }
        set { self[NexaDevNavigationStackIdentityKey.self] = newValue }
    }

    var nexaDevNavigationPath: Binding<[NexaDevRoute]>? {
        get { self[NexaDevNavigationPathKey.self] }
        set { self[NexaDevNavigationPathKey.self] = newValue }
    }

    var nexaDevTabIndex: Int32 {
        get { self[NexaDevTabIndexKey.self] }
        set { self[NexaDevTabIndexKey.self] = newValue }
    }

    var nexaDevSelectedTabIndex: Int32 {
        get { self[NexaDevSelectedTabIndexKey.self] }
        set { self[NexaDevSelectedTabIndexKey.self] = newValue }
    }

    var nexaDevTabReselectToRoot: Bool {
        get { self[NexaDevTabReselectToRootKey.self] }
        set { self[NexaDevTabReselectToRootKey.self] = newValue }
    }

    var nexaDevHideTabBarWhenPushed: Bool {
        get { self[NexaDevHideTabBarWhenPushedKey.self] }
        set { self[NexaDevHideTabBarWhenPushedKey.self] = newValue }
    }

    var nexaDevCustomTabBarPresent: Bool {
        get { self[NexaDevCustomTabBarPresentKey.self] }
        set { self[NexaDevCustomTabBarPresentKey.self] = newValue }
    }
}

@MainActor
extension NexaDevStateStore {
    func navigationRoute(
        screen: String,
        values: [String: Any],
        navigatorId: String = "app/root",
        entryId: String? = nil
    ) -> NexaDevRoute {
        let entryId = entryId ?? "entry_\(UUID().uuidString)"
        return NexaDevRoute(entryId: entryId, screen: screen, navigatorId: navigatorId, values: values)
    }

    func handleDeepLink(
        url: URL,
        screens: [[String: Any]],
        stackIdentity: String
    ) {
        let scheme = url.scheme?.lowercased() ?? ""
        let queryItems = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        var segments = url.pathComponents.dropFirst().map { $0.removingPercentEncoding ?? $0 }
        if scheme != "http", scheme != "https", let host = url.host {
            segments.insert(host, at: 0)
        }
        guard let routeSlug = segments.first?.lowercased() else { return }

        for screen in screens {
            guard let name = screen["name"] as? String else { continue }
            let slug = nexaRouteSlug(name)
            guard slug == routeSlug else { continue }

            let parameters = screen["parameters"] as? [[String: Any]] ?? []
            guard segments.count <= parameters.count + 1 else { return }

            var values: [String: Any] = [:]
            for (index, param) in parameters.enumerated() {
                guard let paramName = param["name"] as? String else { continue }
                var raw = queryItems.first(where: { $0.name == paramName })?.value
                if segments.count > index + 1 {
                    raw = segments[index + 1]
                }
                guard let raw else { return }
                let paramType = param["type"] as? String ?? "String"
                switch paramType {
                case "String":
                    values[paramName] = raw
                case "Bool":
                    guard let b = Bool(raw) else { return }
                    values[paramName] = b
                case "Int32", "Int", "Int64":
                    guard let i = Int(raw) else { return }
                    values[paramName] = i
                case "Float32", "Float64", "Double":
                    guard let d = Double(raw) else { return }
                    values[paramName] = d
                default:
                    values[paramName] = raw
                }
            }

            let route = navigationRoute(
                screen: name,
                values: values,
                navigatorId: stackIdentity
            )
            var currentPath = navigationPath(for: stackIdentity)
            currentPath.append(route)
            setNavigationPath(currentPath, for: stackIdentity)
            invalidateScope(stackIdentity)
            return
        }
    }
}

private func nexaRouteSlug(_ name: String) -> String {
    var slug = ""
    for (index, char) in name.enumerated() {
        if char.isUppercase && index > 0 {
            slug.append("-")
        }
        slug.append(contentsOf: char.lowercased())
    }
    return slug
}
