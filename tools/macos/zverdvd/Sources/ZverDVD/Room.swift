import AppKit
import SwiftUI

/// The height a window may have, so that all of it is seen on a small screen (a 13-inch Air: 900 points, less the menu bar and
/// the Dock).
enum Room {
    /// Of the lowest screen there is, as a window may be moved to it: less its title and a little air.
    @MainActor static var height: CGFloat { (NSScreen.screens.map(\.visibleFrame.height).min() ?? 800) - 40 }
}

/// Its content at its own height, but no higher than `most`: what can scroll or shrink in it then does.
struct Within: Layout {
    var most: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let v = subviews.first else { return .zero }
        let own = v.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil))
        return CGSize(width: own.width, height: min(own.height, most))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let v = subviews.first else { return }
        let own = v.sizeThatFits(ProposedViewSize(width: bounds.width, height: nil))
        v.place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: own.height > bounds.height + 0.5 ? bounds.height : nil))
    }
}
