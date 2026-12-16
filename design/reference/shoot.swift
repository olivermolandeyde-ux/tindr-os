// SPDX-License-Identifier: Apache-2.0
// Renders Oliver's ZELQA desktop simulation at 1440x900 with WebKit and saves PNGs.
// Usage (from the repo root):
//   mkdir -p build/design-ref && cp design/reference/zelqa-os-elfanto.html build/design-ref/index.html
//   (add @font-face rules for assets/fonts/fjord-sans/*.otf, see design/reference/README.md)
//   python3 -m http.server 8771 --bind 127.0.0.1 --directory build/design-ref &
//   swiftc -O design/reference/shoot.swift -o build/shoot && build/shoot http://127.0.0.1:8771/ build/design-ref
//   sips -z 900 1440 <each>.png   (WebKit snapshots at 2x on a Retina Mac)
import AppKit
import WebKit

let args = CommandLine.arguments
let url = URL(string: args[1])!
let outDir = URL(fileURLWithPath: args[2])
let size = NSSize(width: 1440, height: 900)

// Each shot: JS to run first (fresh state each time), then wait for the open animation.
let shots: [(String, String)] = [
    ("desktop", ""),
    ("files", "document.querySelector('.di[data-open=files]').click();"),
    ("terminal", "document.querySelector('.di[data-open=terminal]').click();"),
    ("system", "document.querySelector('.di[data-open=settings]').click();"),
    ("about", "document.querySelector('.di[data-open=about]').click();"),
    ("metal-honey-close", "HONEY:800"),
]

final class Shooter: NSObject, WKNavigationDelegate {
    let web: WKWebView
    var index = 0
    init(web: WKWebView) { self.web = web }

    func start() { load() }

    func load() {
        guard index < shots.count else { NSApp.terminate(nil); return }
        web.load(URLRequest(url: url))
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        let (name, js) = shots[index]
        // Fresh simulated file system and settings, then let fonts and the background settle.
        let prep = "try{localStorage.clear()}catch(e){}; document.fonts.ready.then(()=>{});"
        webView.evaluateJavaScript(prep) { _, _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                if js.hasPrefix("HONEY:") {
                    // Open Filer, let it settle, press close, and snap part-way through
                    // the 1.5 s Metal Honey close animation (viscosity 1.0).
                    let ms = Double(js.dropFirst(6))! / 1000
                    webView.evaluateJavaScript("document.querySelector('.di[data-open=files]').click();") { _, _ in
                        DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) {
                            webView.evaluateJavaScript("document.querySelector('.win .wc button[data-a=x]').click();") { _, _ in
                                DispatchQueue.main.asyncAfter(deadline: .now() + ms) { self.snap(name) }
                            }
                        }
                    }
                    return
                }
                webView.evaluateJavaScript(js.isEmpty ? "0" : js) { _, _ in
                    // The Metal Honey open animation lasts 1.3 s at viscosity 1.0.
                    DispatchQueue.main.asyncAfter(deadline: .now() + (js.isEmpty ? 0.5 : 2.5)) {
                        self.snap(name)
                    }
                }
            }
        }
    }

    func snap(_ name: String) {
        let cfg = WKSnapshotConfiguration()
        cfg.rect = NSRect(origin: .zero, size: size)
        cfg.snapshotWidth = NSNumber(value: Double(size.width))
        web.takeSnapshot(with: cfg) { image, error in
            guard let image, let tiff = image.tiffRepresentation,
                  let rep = NSBitmapImageRep(data: tiff),
                  let png = rep.representation(using: .png, properties: [:]) else {
                FileHandle.standardError.write("snapshot failed: \(String(describing: error))\n".data(using: .utf8)!)
                exit(1)
            }
            let out = outDir.appendingPathComponent("\(name).png")
            try! png.write(to: out)
            print("\(name): \(rep.pixelsWide)x\(rep.pixelsHigh) -> \(out.path)")
            self.index += 1
            self.load()
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless],
                      backing: .buffered, defer: false)
let web = WKWebView(frame: NSRect(origin: .zero, size: size))
window.contentView = web
window.orderBack(nil)
let shooter = Shooter(web: web)
web.navigationDelegate = shooter
shooter.start()
DispatchQueue.main.asyncAfter(deadline: .now() + 60) {
    FileHandle.standardError.write("timeout\n".data(using: .utf8)!)
    exit(2)
}
app.run()
