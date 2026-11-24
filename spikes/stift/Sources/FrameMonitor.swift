// Zählt Bilder und verpasste Bilder, solange der Stift zeichnet (docs/spikes/stift.md).
import Observation
import QuartzCore

/// Bilder und verpasste Bilder.
struct FrameStats: Equatable, Sendable {
    var frames = 0
    var missed = 0
}

@MainActor
@Observable
final class FrameMonitor {
    /// Stand, nach jedem Strich nachgezogen (nicht je Bild, damit SwiftUI beim Zeichnen
    /// nichts neu aufbaut).
    private(set) var stats = FrameStats()

    @ObservationIgnored private var running = FrameStats()
    @ObservationIgnored private var counting = false
    @ObservationIgnored private var link: CADisplayLink?
    @ObservationIgnored private var last: CFTimeInterval?

    /// Stift setzt auf: Zählen beginnt.
    func begin() {
        end()
        counting = true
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
        if counting { stats = running }
        counting = false
        last = nil
    }

    func reset() {
        running = FrameStats()
        stats = FrameStats()
    }

    fileprivate func tick(_ link: CADisplayLink) {
        guard counting else { return }
        var current = running
        current.frames += 1
        let interval = link.targetTimestamp - link.timestamp
        if let last, interval > 0 {
            current.missed += FrameGap.missed(gap: link.timestamp - last, interval: interval)
        }
        last = link.timestamp
        running = current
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
