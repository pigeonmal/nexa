import Foundation
import QuartzCore
import SwiftUI
import UIKit
import Darwin
import MachO

/// Performance metrics monitor tracking display link frames and FPS.
@MainActor
final class NexaDevPerformanceMonitor: NSObject, ObservableObject {
    @Published private(set) var fps = 0
    @Published private(set) var frameTimeMs = 0.0
    @Published private(set) var frameP50Ms = 0.0
    @Published private(set) var frameP95Ms = 0.0
    @Published private(set) var cpuPercent = 0.0
    @Published private(set) var residentMemoryMb = 0.0
    @Published private(set) var liveMallocDeltaMbPerSecond = 0.0

    private var displayLink: CADisplayLink?
    private var frameCount = 0
    private var frameDurationTotalMs = 0.0
    private var lastSampleTime = 0.0
    private var previousTimestamp = 0.0
    private var frameDurationsMs: [Double] = []
    private var previousCpuSeconds: Double?
    private var previousMallocBytes: Int64?

    func setEnabled(_ enabled: Bool) {
        displayLink?.invalidate()
        displayLink = nil
        frameCount = 0
        frameDurationTotalMs = 0.0
        lastSampleTime = 0.0
        previousTimestamp = 0.0
        frameDurationsMs.removeAll(keepingCapacity: true)
        previousCpuSeconds = nil
        previousMallocBytes = nil
        guard enabled else {
            fps = 0
            frameTimeMs = 0.0
            frameP50Ms = 0.0
            frameP95Ms = 0.0
            cpuPercent = 0.0
            residentMemoryMb = 0.0
            liveMallocDeltaMbPerSecond = 0.0
            return
        }
        frameDurationsMs.reserveCapacity(120)
        let link = CADisplayLink(target: self, selector: #selector(handleFrame(_:)))
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    @objc private func handleFrame(_ link: CADisplayLink) {
        let timestamp = link.timestamp
        if previousTimestamp != 0.0 {
            frameCount += 1
            let duration = (timestamp - previousTimestamp) * 1000.0
            frameDurationTotalMs += duration
            frameDurationsMs.append(duration)
        }
        if lastSampleTime == 0.0 {
            lastSampleTime = timestamp
        }
        let elapsed = timestamp - lastSampleTime
        if elapsed >= 1.0 {
            fps = Int(Double(frameCount) / elapsed)
            frameTimeMs = frameCount > 0 ? frameDurationTotalMs / Double(frameCount) : 0.0
            frameP50Ms = Self.percentile(frameDurationsMs, fraction: 0.50)
            frameP95Ms = Self.percentile(frameDurationsMs, fraction: 0.95)
            sampleProcessMetrics(elapsed: elapsed)
            NSLog(
                "NexaDevPerformance fps=%d avgMs=%.2f p50Ms=%.2f p95Ms=%.2f cpuPercent=%.1f rssMb=%.1f mallocLiveDeltaMbPerSecond=%.2f",
                fps,
                frameTimeMs,
                frameP50Ms,
                frameP95Ms,
                cpuPercent,
                residentMemoryMb,
                liveMallocDeltaMbPerSecond
            )
            frameCount = 0
            frameDurationTotalMs = 0.0
            frameDurationsMs.removeAll(keepingCapacity: true)
            lastSampleTime = timestamp
        }
        previousTimestamp = timestamp
    }

    private func sampleProcessMetrics(elapsed: Double) {
        var usage = rusage()
        if getrusage(RUSAGE_SELF, &usage) == 0 {
            let cpuSeconds = Self.cpuSeconds(usage)
            if let previousCpuSeconds {
                cpuPercent = max(0.0, (cpuSeconds - previousCpuSeconds) / elapsed * 100.0)
            }
            previousCpuSeconds = cpuSeconds
        }

        var taskInfo = mach_task_basic_info()
        var taskInfoCount = mach_msg_type_number_t(
            MemoryLayout<mach_task_basic_info>.size / MemoryLayout<natural_t>.size
        )
        let taskResult = withUnsafeMutablePointer(to: &taskInfo) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(taskInfoCount)) { info in
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), info, &taskInfoCount)
            }
        }
        if taskResult == KERN_SUCCESS {
            residentMemoryMb = Double(taskInfo.resident_size) / 1_000_000.0
        }

        var mallocStats = malloc_statistics_t()
        malloc_zone_statistics(nil, &mallocStats)
        let liveBytes = Int64(mallocStats.size_in_use)
        if let previousMallocBytes {
            liveMallocDeltaMbPerSecond = Double(liveBytes - previousMallocBytes) / elapsed / 1_000_000.0
        }
        previousMallocBytes = liveBytes
    }

    private static func cpuSeconds(_ usage: rusage) -> Double {
        let user = Double(usage.ru_utime.tv_sec) + Double(usage.ru_utime.tv_usec) / 1_000_000.0
        let system = Double(usage.ru_stime.tv_sec) + Double(usage.ru_stime.tv_usec) / 1_000_000.0
        return user + system
    }

    private static func percentile(_ values: [Double], fraction: Double) -> Double {
        guard !values.isEmpty else { return 0.0 }
        let sorted = values.sorted()
        let index = min(sorted.count - 1, Int((Double(sorted.count) * fraction).rounded(.up)) - 1)
        return sorted[max(0, index)]
    }
}

/// Floating HUD overlay displaying frame pacing and sampled process metrics.
struct NexaDevPerformanceOverlay: View {
    let fps: Int
    let frameTimeMs: Double
    let frameP50Ms: Double
    let frameP95Ms: Double
    let cpuPercent: Double
    let residentMemoryMb: Double
    let liveMallocDeltaMbPerSecond: Double

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 8) {
                Text("\(fps) FPS")
                    .font(.system(size: 11, weight: .bold, design: .monospaced))
                Text(String(format: "%.1f ms", frameTimeMs))
                    .font(.system(size: 11, weight: .regular, design: .monospaced))
            }
            Text(String(format: "p50 %.1f / p95 %.1f ms", frameP50Ms, frameP95Ms))
                .font(.system(size: 10, weight: .regular, design: .monospaced))
            Text(String(format: "CPU %.0f%% · RSS %.0f MB", cpuPercent, residentMemoryMb))
                .font(.system(size: 10, weight: .regular, design: .monospaced))
            Text(String(format: "malloc live Δ %+.2f MB/s", liveMallocDeltaMbPerSecond))
                .font(.system(size: 10, weight: .regular, design: .monospaced))
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .background(Color.black.opacity(0.75))
        .foregroundStyle(.white)
        .clipShape(Capsule())
    }
}

struct NexaDevErrorOverlay: View {
    let diagnostics: [NexaDevDiagnostic]
    let onOpenInEditor: (NexaDevDiagnostic) -> Void

    @State private var detailsPresented = false

    private var firstDiagnostic: NexaDevDiagnostic? { diagnostics.first }

    var body: some View {
        if let diagnostic = firstDiagnostic {
            Button {
                detailsPresented = true
            } label: {
                VStack(alignment: .leading, spacing: 5) {
                    Text("Nexa development error")
                        .font(.system(size: 15, weight: .semibold))
                    Text(diagnostic.isRuntimeFailure ? "Runtime error · source mapping unavailable" : diagnostic.compactSourceLocation)
                        .font(.system(size: 12, weight: .regular, design: .monospaced))
                        .foregroundStyle(.red)
                    Text(diagnostic.message)
                        .font(.system(size: 15))
                        .lineLimit(2)
                    Text(diagnostics.count > 1 ? "\(diagnostics.count) errors · tap to inspect" : (diagnostic.isRuntimeFailure ? "Tap to inspect stack trace" : "Tap to inspect and open in editor"))
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(14)
                .background(Color(uiColor: .systemBackground), in: RoundedRectangle(cornerRadius: 16))
                .overlay {
                    RoundedRectangle(cornerRadius: 16)
                        .stroke(.red.opacity(0.35), lineWidth: 1)
                }
            }
            .buttonStyle(.plain)
            .sheet(isPresented: $detailsPresented) {
                NavigationStack {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 18) {
                            ForEach(diagnostics) { item in
                                VStack(alignment: .leading, spacing: 8) {
                                    Text(item.isRuntimeFailure ? "Runtime error · source mapping unavailable" : item.sourceLocation)
                                        .font(.caption.monospaced())
                                        .foregroundStyle(.red)
                                    Text(item.message)
                                        .font(.body)
                                    if item.isRuntimeFailure {
                                        if let stackTrace = item.stackTrace {
                                            Text(stackTrace)
                                                .font(.caption.monospaced())
                                                .textSelection(.enabled)
                                        }
                                    } else {
                                        Button {
                                            onOpenInEditor(item)
                                        } label: {
                                            Label("Open in editor", systemImage: "arrow.up.forward.app")
                                        }
                                        .buttonStyle(.bordered)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                        .padding()
                    }
                    .navigationTitle("Development diagnostics")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") { detailsPresented = false }
                        }
                    }
                }
                .presentationDetents([.medium, .large])
            }
        }
    }
}

/// Status bar visibility modifier for modern and legacy iOS versions.
struct NexaDevStatusBarVisibility: ViewModifier {
    let hidden: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if #available(iOS 27.0, *) {
            content.toolbarVisibility(hidden ? .hidden : .visible, for: .statusBar)
        } else {
            content.statusBarHidden(hidden)
        }
    }
}

struct NexaDevStatusBarConfigurationModifier: ViewModifier {
    let config: [String: Any]?
    let safeInsets: NexaVisualSafeAreaSnapshot
    let isDark: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if let config {
            let colorScheme: ColorScheme? = switch config["style"] as? String {
            case "Light": .dark
            case "Dark": .light
            default: nil
            }
            content
                .modifier(NexaDevStatusBarVisibility(hidden: config["hidden"] as? Bool ?? false))
                .modifier(NexaStatusBarStylePrimitive(colorScheme: colorScheme))
                .overlay(alignment: .top) {
                    if let color = devStatusBarColor(config["background"], isDark: isDark) {
                        color
                            .frame(maxWidth: .infinity)
                            .frame(height: max(0, safeInsets.top))
                            .ignoresSafeArea(edges: .top)
                            .allowsHitTesting(false)
                    }
                }
        } else {
            content
        }
    }
}

func devStatusBarColor(_ value: Any?, isDark: Bool) -> Color? {
    guard let tagged = value as? [String: Any] else { return nil }
    if let wrapped = tagged["Static"] as? [String: Any],
       wrapped["Static"] != nil || wrapped["Adaptive"] != nil {
        return devStatusBarColor(wrapped, isDark: isDark)
    }
    let payload: [String: Any]
    if let fixed = tagged["Static"] as? [String: Any] {
        payload = fixed
    } else if let adaptive = tagged["Adaptive"] as? [String: Any],
              let selected = adaptive[isDark ? "dark" : "light"] as? [String: Any] {
        payload = selected
    } else {
        return nil
    }
    func component(_ key: String) -> Double? {
        (payload[key] as? NSNumber)?.doubleValue ?? (payload[key] as? Double)
    }
    guard let red = component("red"),
          let green = component("green"),
          let blue = component("blue"),
          let alpha = component("alpha")
    else { return nil }
    return Color(.sRGB, red: red / 255, green: green / 255, blue: blue / 255, opacity: alpha / 255)
}

func devHexColor(_ value: String) -> Color? {
    let digits = value.hasPrefix("#") ? String(value.dropFirst()) : value
    guard let packed = UInt64(digits, radix: 16) else { return nil }
    switch digits.count {
    case 6:
        return Color(.sRGB, red: Double((packed >> 16) & 0xFF) / 255, green: Double((packed >> 8) & 0xFF) / 255, blue: Double(packed & 0xFF) / 255, opacity: 1)
    case 8:
        return Color(.sRGB, red: Double((packed >> 24) & 0xFF) / 255, green: Double((packed >> 16) & 0xFF) / 255, blue: Double((packed >> 8) & 0xFF) / 255, opacity: Double(packed & 0xFF) / 255)
    default:
        return nil
    }
}

func devColor(_ value: Any?, isDark: Bool) -> Color? {
    devStatusBarColor(value, isDark: isDark)
}
