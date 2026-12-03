import Darwin
import Foundation
import QuartzCore
import UIKit

private struct NexaBallsFrameSample: Codable {
    let elapsedSeconds: Double
    let frames: Int
    let fps: Double
    let averageFrameMs: Double
    let p50FrameMs: Double
    let p95FrameMs: Double
    let frameIntervalsMs: [Double]
    let cpuPercent: Double
    let residentMemoryMb: Double
    let liveMallocDeltaMbPerSecond: Double
}

/// Injected into benchmark hosts only so AOT and Dev use the same lightweight
/// frame and process sampler. `liveMallocDeltaMbPerSecond` is net live-heap
/// growth, not total allocation throughput; Instruments measures the latter.
@MainActor
final class NexaBallsFrameProbe: NSObject {
    static let shared = NexaBallsFrameProbe()

    private var displayLink: CADisplayLink?
    private var startTimestamp: CFTimeInterval?
    private var sampleTimestamp: CFTimeInterval?
    private var previousFrameTimestamp: CFTimeInterval?
    private var frameIntervalsMs: [Double] = []
    private var samples: [NexaBallsFrameSample] = []
    private var previousCpuSeconds = 0.0
    private var previousLiveMallocBytes: Int64 = 0

    private let outputURL = FileManager.default.temporaryDirectory
        .appendingPathComponent("nexa-balls-frame-samples.json")

    func start() {
        guard displayLink == nil else { return }
        try? Data("[]".utf8).write(to: outputURL, options: .atomic)
        samples.removeAll(keepingCapacity: true)
        frameIntervalsMs.removeAll(keepingCapacity: true)
        let now = CACurrentMediaTime()
        startTimestamp = now
        sampleTimestamp = now
        previousCpuSeconds = processCpuSeconds()
        previousLiveMallocBytes = liveMallocBytes()

        let link = CADisplayLink(target: self, selector: #selector(recordFrame(_:)))
        displayLink = link
        link.add(to: .main, forMode: .common)
    }

    @objc private func recordFrame(_ link: CADisplayLink) {
        let timestamp = link.timestamp
        if let previousFrameTimestamp {
            let interval = (timestamp - previousFrameTimestamp) * 1000
            if interval.isFinite && interval > 0 && interval < 1000 {
                frameIntervalsMs.append(interval)
            }
        }
        previousFrameTimestamp = timestamp

        guard let startTimestamp,
              let sampleTimestamp,
              timestamp - sampleTimestamp >= 1 else {
            return
        }

        let elapsed = timestamp - sampleTimestamp
        let intervals = frameIntervalsMs
        let sorted = intervals.sorted()
        let cpuSeconds = processCpuSeconds()
        let liveBytes = liveMallocBytes()
        let sample = NexaBallsFrameSample(
            elapsedSeconds: timestamp - startTimestamp,
            frames: intervals.count,
            fps: Double(intervals.count) / elapsed,
            averageFrameMs: intervals.isEmpty ? 0 : intervals.reduce(0, +) / Double(intervals.count),
            p50FrameMs: Self.percentile(sorted, fraction: 0.50),
            p95FrameMs: Self.percentile(sorted, fraction: 0.95),
            frameIntervalsMs: intervals,
            cpuPercent: max(0, (cpuSeconds - previousCpuSeconds) / elapsed * 100),
            residentMemoryMb: residentMemoryBytes() / 1_000_000,
            liveMallocDeltaMbPerSecond: Double(liveBytes - previousLiveMallocBytes) / elapsed / 1_000_000
        )
        samples.append(sample)
        previousCpuSeconds = cpuSeconds
        previousLiveMallocBytes = liveBytes
        frameIntervalsMs.removeAll(keepingCapacity: true)
        self.sampleTimestamp = timestamp
        saveSamples()

        NSLog(
            "NexaBallsMetrics elapsed=%.1f fps=%.1f avgMs=%.2f p50Ms=%.2f p95Ms=%.2f cpuPercent=%.1f rssMb=%.1f liveMallocDeltaMbPerSecond=%.2f",
            sample.elapsedSeconds,
            sample.fps,
            sample.averageFrameMs,
            sample.p50FrameMs,
            sample.p95FrameMs,
            sample.cpuPercent,
            sample.residentMemoryMb,
            sample.liveMallocDeltaMbPerSecond
        )
    }

    private func saveSamples() {
        guard let data = try? JSONEncoder().encode(samples) else { return }
        try? data.write(to: outputURL, options: .atomic)
    }

    private func processCpuSeconds() -> Double {
        var usage = rusage()
        guard getrusage(RUSAGE_SELF, &usage) == 0 else { return 0 }
        let user = Double(usage.ru_utime.tv_sec) + Double(usage.ru_utime.tv_usec) / 1_000_000
        let system = Double(usage.ru_stime.tv_sec) + Double(usage.ru_stime.tv_usec) / 1_000_000
        return user + system
    }

    private func residentMemoryBytes() -> Double {
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(
            MemoryLayout<mach_task_basic_info>.size / MemoryLayout<natural_t>.size
        )
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        return result == KERN_SUCCESS ? Double(info.resident_size) : 0
    }

    private func liveMallocBytes() -> Int64 {
        var statistics = malloc_statistics_t()
        malloc_zone_statistics(nil, &statistics)
        return Int64(statistics.size_in_use)
    }

    private static func percentile(_ sorted: [Double], fraction: Double) -> Double {
        guard !sorted.isEmpty else { return 0 }
        return sorted[Int(Double(sorted.count - 1) * fraction)]
    }
}
