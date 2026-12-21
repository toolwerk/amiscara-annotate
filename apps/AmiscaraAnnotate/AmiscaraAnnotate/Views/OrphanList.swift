// Neue Fassung einer Datei (#37, docs/app.md, Abschnitt „Neue Fassung“): der Hinweis oben im
// Dokument mit der Liste der verwaisten Markierungen, die Leiste beim Setzen von Hand und der
// Abschnitt „Verwaist“ im Reiter „Annotationen“.
import SwiftUI

/// Der Hinweis nach dem Neu-Verankern: wie viele Markierungen wiedergefunden sind, wie viele
/// verwaist, mit „Später“ und „Verwaiste zeigen“.
struct ReanchorNotice: View {
    let model: MarkupModel
    let summary: ReanchorSummary

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: 6) {
            if summary.newVersion {
                Text(changed)
            }
            Text(counts)
                .monospacedDigit()
            HStack {
                Spacer()
                Button("Später") { model.dismissReanchorNotice() }
                    .controlSize(.small)
                if !summary.orphans.isEmpty {
                    Button("Verwaiste zeigen") { model.showsOrphans = true }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .popover(isPresented: $model.showsOrphans, arrowEdge: PopoverEdge.belowOnPad) {
                            OrphanList(model: model)
                                .frame(width: 380)
                                .frame(maxHeight: 460)
                                .opaquePopover()
                        }
                }
            }
        }
        .font(.callout)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: 460, alignment: .leading)
        .overlaySurface(RoundedRectangle(cornerRadius: 10))
        .shadow(radius: 3, y: 1)
        .padding(.top, 10)
    }

    private var changed: String {
        if let before = summary.pagesBefore, before != summary.pagesNow {
            String(localized: "Die Datei wurde außerhalb der App geändert (\(summary.pagesNow) statt \(before) Seiten).")
        } else {
            String(localized: "Die Datei wurde außerhalb der App geändert.")
        }
    }

    private var counts: String {
        let orphaned = summary.orphans.count
        if summary.total == 0 {
            return String(localized: "\(orphaned) Annotationen verwaist.")
        }
        return String(localized: "\(summary.found) von \(summary.total) Markierungen wiedergefunden, \(orphaned) verwaist.")
    }
}

/// Die Leiste beim Setzen von Hand: welche Markierung eine Textstelle bekommt.
struct PlacingBar: View {
    let model: MarkupModel
    let orphan: OrphanItem

    var body: some View {
        HStack(spacing: 10) {
            Text("Textstelle wählen für „\(OrphanList.short(orphan.quote ?? ""))“")
                .lineLimit(1)
            Button("Abbrechen") { model.cancelPlacing() }
                .controlSize(.small)
        }
    }
}

/// Die verwaisten Markierungen mit „Hier verankern“, „Von Hand setzen“, „Als freie Notiz
/// behalten“ und „Löschen“.
struct OrphanList: View {
    let model: MarkupModel
    /// Mit Überschrift (im Popover); im Reiter steht sie als Abschnitt darüber.
    var titled = true

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if titled {
                Text("Verwaiste Annotationen (\(model.orphans.count))")
                    .font(.headline)
                    .padding(12)
                Divider()
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(model.orphans) { orphan in
                        OrphanRow(model: model, orphan: orphan)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                        Divider()
                    }
                }
            }
            if titled {
                Text("Verwaiste Annotationen bleiben erhalten, bis sie gelöscht werden.")
                    .font(.caption)
                    .foregroundStyle(Color.popoverSecondary)
                    .padding(12)
            }
        }
    }

    /// Ein Zitat gekürzt auf eine Zeile im Hinweis.
    static func short(_ text: String) -> String {
        text.count > 40 ? String(text.prefix(40)) + "…" : text
    }
}

private struct OrphanRow: View {
    let model: MarkupModel
    let orphan: OrphanItem

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Capsule()
                .fill(Color(cgColor: MarkupColor.cgColor(hex: orphan.color)))
                .frame(width: 4)
                .frame(maxHeight: .infinity)
            VStack(alignment: .leading, spacing: 4) {
                if let quote = orphan.quote {
                    Text(verbatim: "„\(quote)“")
                        .lineLimit(3)
                } else {
                    Text(AnnotationKind(orphan.type).title)
                }
                Text(verbatim: details)
                    .font(.caption)
                    .foregroundStyle(Color.popoverSecondary)
                if let suggestion = orphan.suggestion {
                    let percent = "\(Int((suggestion.similarity * 100).rounded())) %"
                    Text("Ähnliche Stelle auf S. \(suggestion.page + 1): „\(suggestion.text)“, \(percent) Übereinstimmung")
                    .font(.caption)
                    .lineLimit(3)
                }
                // Passen nicht alle Knöpfe in eine Zeile, stehen Behalten und Löschen darunter; in
                // der schmalen Seitenleiste des iPads steht jeder Knopf für sich (#323).
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) {
                        placeButtons
                        keepButtons
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) { placeButtons }
                        HStack(spacing: 6) { keepButtons }
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        placeButtons
                        keepButtons
                    }
                    // Lange Beschriftungen brechen am Wort um, statt mit „…“ zu enden.
                    .fixedSize(horizontal: false, vertical: true)
                }
                .controlSize(.small)
                .disabled(!model.canMark)
            }
        }
        .accessibilityElement(children: .contain)
    }

    /// „Hier verankern“ und „Von Hand setzen“.
    @ViewBuilder private var placeButtons: some View {
        if orphan.suggestion != nil {
            Button("Hier verankern") { Task { await model.acceptSuggestion(orphan) } }
                .buttonStyle(.borderedProminent)
        }
        if orphan.quote != nil {
            Button("Von Hand setzen") { model.startPlacing(orphan) }
        }
    }

    /// „Als freie Notiz behalten“ (#221) und „Löschen“.
    @ViewBuilder private var keepButtons: some View {
        if orphan.quote != nil {
            Button {
                Task { await model.keepAsNote(orphan) }
            } label: {
                // Bricht in der Seitenleiste um; ohne die Angabe stünde sie dort mittig.
                Text("Als freie Notiz behalten")
                    .multilineTextAlignment(.leading)
            }
        }
        Button("Löschen", role: .destructive) {
            Task { await model.deleteAnnotation(orphan.id) }
        }
    }

    private var details: String {
        var parts = [String(localized: "Vorher S. \(orphan.page + 1)")]
        let key = orphan.color.uppercased()
        if let meaning = model.colors.first(where: { $0.id == key })?.meaning?
            .trimmingCharacters(in: .whitespacesAndNewlines), !meaning.isEmpty
        {
            parts.append(meaning)
        }
        if orphan.note { parts.append(String(localized: "mit Notiz")) }
        switch orphan.reason {
        case .pageMissing: parts.append(String(localized: "Seite fehlt"))
        case .notFound where orphan.suggestion == nil: parts.append(String(localized: "Keine passende Stelle gefunden"))
        case .notFound: break
        }
        return parts.joined(separator: " · ")
    }
}

/// Der Abschnitt „Verwaist (n)“ über der Liste im Reiter „Annotationen“, aufklappbar.
struct OrphanSection: View {
    let model: MarkupModel
    @State private var expanded = true

    /// Auf dem iPad höher, damit ein Eintrag mit Vorschlag und Knöpfen untereinander bei
    /// normaler Schriftgröße hineinpasst (#323); höhere scrollen.
    private static var maxHeight: CGFloat {
        #if os(iOS)
        300
        #else
        260
        #endif
    }

    var body: some View {
        if !model.orphans.isEmpty {
            DisclosureGroup(isExpanded: $expanded) {
                OrphanList(model: model, titled: false)
                    .frame(maxHeight: Self.maxHeight)
            } label: {
                Text("Verwaist (\(model.orphans.count))")
                    .font(.callout.weight(.semibold))
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            Divider()
        }
    }
}
