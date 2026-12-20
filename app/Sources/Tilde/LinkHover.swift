import Foundation
import WebKit

/// Tells where the link under the pointer leads, so that the TUI can show
/// the address in its status line, as a browser's own window would.
///
/// WebKit has no public call for this on the Mac, so a small script in every
/// page listens for the pointer coming over and leaving elements, and
/// reports the address of the link it is on, or an empty one when it is on
/// none. The script runs apart from the page's own, in every frame.
final class LinkHover: NSObject, WKScriptMessageHandler {
    private static let handlerName = "tildeHover"
    /// Longer addresses are cut: the status line could not show them anyway.
    private static let maxLength = 2000

    /// The pointer came over a link in a web view, or left it (an empty address).
    var onChange: ((WKWebView, String) -> Void)?

    private let script = WKUserScript(source: LinkHover.source, injectionTime: .atDocumentStart,
                                      forMainFrameOnly: false, in: .defaultClient)

    /// Called once for the pages of each profile.
    func install(on controller: WKUserContentController) {
        guard !controller.userScripts.contains(where: { $0 === script }) else { return }
        controller.addUserScript(script)
        controller.add(self, contentWorld: .defaultClient, name: Self.handlerName)
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let webView = message.webView, let address = message.body as? String else { return }
        onChange?(webView, String(address.prefix(Self.maxLength)))
    }

    private static let source = #"""
    (() => {
      'use strict';
      const handler = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.tildeHover;
      if (!handler) return;
      let last = '';
      const say = (address) => {
        if (address === last) return;
        last = address;
        try { handler.postMessage(address); } catch (e) {}
      };
      // The link the pointer is on: the nearest one around what it is over,
      // through shadow roots too.
      const linkOf = (event) => {
        for (const node of event.composedPath()) {
          const tag = node.tagName && String(node.tagName).toLowerCase();
          if (tag !== 'a' && tag !== 'area') continue;
          const href = node.href;
          const address = typeof href === 'string' ? href : (href && href.baseVal) || '';
          if (address) {
            try { return new URL(address, document.baseURI).href; } catch (e) { return address; }
          }
        }
        return '';
      };
      addEventListener('mouseover', (event) => say(linkOf(event)), true);
      // Out of the frame or the window altogether.
      addEventListener('mouseout', (event) => { if (!event.relatedTarget) say(''); }, true);
      addEventListener('pagehide', () => say(''));
    })();
    """#
}
