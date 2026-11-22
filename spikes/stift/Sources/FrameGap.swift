// Verpasste Bilder aus dem Abstand zweier Bilder, ohne UIKit, damit die Tests auf
// dem Mac sie prüfen können.
import Foundation

enum FrameGap {
    /// Verpasste Bilder in einer Lücke: keins bis 1,5 Bilder, sonst die ausgefallenen
    /// Bilder dazwischen (eine Lücke von drei Bildern sind zwei verpasste).
    static func missed(gap: TimeInterval, interval: TimeInterval) -> Int {
        guard interval > 0, gap.isFinite, gap > 1.5 * interval else { return 0 }
        return max(1, Int((gap / interval).rounded()) - 1)
    }
}
