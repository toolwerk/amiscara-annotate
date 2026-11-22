// Zählt Bilder und verpasste Bilder, solange der Stift zeichnet (docs/spikes/stift.md).
import Observation
import QuartzCore

/// Die beiden Modi der Versuchs-App.
enum SpikeMode: String, CaseIterable, Identifiable, Sendable {
    case plain = "Rein"
    case tiles = "Kacheln"

    var id: String { rawValue }
}

/// Bilder und verpasste Bilder eines Modus.
struct FrameStats: Equatable, Sendable {
    var frames = 0
    var missed = 0
}

@MainActor
@Observable
final class FrameMonitor {
    /// Stand je Modus, nach jedem Strich nachgezogen (nicht je Bild, damit SwiftUI
    /// beim Zeichnen nichts neu aufbaut).
    private(set) var stats: [SpikeMode: FrameStats] = [:]

    @ObservationIgnored private var running: [SpikeMode: FrameStats] = [:]
    @ObservationIgnored private var mode: SpikeMode?
    @ObservationIgnored private var link: CADisplayLink?
    @ObservationIgnored private var last: CFTimeInterval?

    /// Stift setzt auf: Zählen beginnt.
    func begin(_ mode: SpikeMode) {
        end()
        self.mode = mode
        last = nil
        let proxy = DisplayLinkProxy(monitor: self)
        let link = CADisplayLink(target: proxy, selector: #selector(DisplayLinkProxy.tick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    /// Stift hebt ab: Zählen endet, Stand wird sichtbar.
    func end() {
        link?.invalidate()
        link = nil
        if let mode { stats[mode] = running[mode] }
        mode = nil
        last = nil
    }

    func reset(_ mode: SpikeMode) {
        running[mode] = nil
        stats[mode] = nil
    }

    fileprivate func tick(_ link: CADisplayLink) {
        guard let mode else { return }
        var current = running[mode] ?? FrameStats()
        current.frames += 1
        let interval = link.targetTimestamp - link.timestamp
        if let last, interval > 0 {
            current.missed += FrameGap.missed(gap: link.timestamp - last, interval: interval)
        }
        last = link.timestamp
        running[mode] = current
    }
}

/// Ziel des Display-Links ohne starken Verweis auf den Monitor.
@MainActor
private final class DisplayLinkProxy: NSObject {
    weak var monitor: FrameMonitor?

    init(monitor: FrameMonitor) {
        self.monitor = monitor
    }

    @objc func tick(_ link: CADisplayLink) {
        monitor?.tick(link)
    }
}
