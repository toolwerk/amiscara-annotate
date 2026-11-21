// Fehler des Kerns ohne die erzeugten Typen, damit die Tests der Kachelansicht
// ohne den Kern auskommen; die Abbildung steht in CoreBridge.swift.

/// Fehler des Kerns, wie die App sie unterscheidet.
enum CoreError: Error, Equatable, Sendable {
    /// PDFium lässt sich nicht laden.
    case engineUnavailable(String)
    case fileNotReadable
    case notAPDF
    case passwordProtected
    /// Jeder andere Fehler, mit dem Text des Kerns.
    case other(String)
}
