// Desenha os símbolos do painel em src/simbolos.bin. Rodar só ao trocar ou incluir um símbolo:
//   swift icone/simbolos.swift
//
// Pedir o símbolo ao macOS na hora também funciona, mas o SVG dele fica aberto na memória
// (4 MB somados). Aqui vai só a transparência, em 16 níveis; a cor entra na hora de desenhar.
//
// Formato, repetido até o fim: tamanho do nome, nome, corpo em décimos, largura, altura (em
// pixels de tela retina) e um nível a cada 4 bits.
import AppKit

let lista: [(Double, String)] = [
    (13, "memorychip cpu square.stack.3d.up internaldrive network bolt.fill"),
    (13, "battery.0percent battery.25percent battery.50percent battery.75percent battery.100percent"),
    (13, "gauge.with.needle externaldrive arrow.left.arrow.right thermometer.medium fanblades.fill clock"),
    (13, "paintbrush.fill cube arrow.down.circle.fill arrow.up.circle.fill laptopcomputer heart.fill"),
    (13, "arrow.triangle.2.circlepath wind sparkles chart.xyaxis.line gearshape doc.on.doc cup.and.saucer.fill"),
    (13, "server.rack film folder.badge.minus play.fill"),
    (12, "apple.logo terminal.fill folder.fill"),
    (11, "cup.and.saucer.fill"),
    (9, "chevron.down"),
    (8.5, "square.grid.2x2.fill gearshape.fill archivebox.fill clock.fill circle.dashed doc.fill"),
    (8.5, "shippingbox.fill externaldrive.fill leaf.fill bolt.fill cpu"),
]

var saida = Data()
for (corpo, nomes) in lista {
    for nome in nomes.split(separator: " ").map(String.init) {
        let ajuste = NSImage.SymbolConfiguration(pointSize: corpo, weight: .medium)
            .applying(.init(hierarchicalColor: .black))
        guard let img = NSImage(systemSymbolName: nome, accessibilityDescription: nil)?.withSymbolConfiguration(ajuste) else {
            fatalError("O macOS não tem o símbolo \(nome).")
        }
        let (l, a) = (Int(ceil(img.size.width * 2)), Int(ceil(img.size.height * 2)))
        let mapa = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: l, pixelsHigh: a, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
            isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: l * 4, bitsPerPixel: 32)!
        mapa.size = NSSize(width: Double(l) / 2, height: Double(a) / 2)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: mapa)
        img.draw(in: NSRect(origin: .zero, size: mapa.size))
        NSGraphicsContext.restoreGraphicsState()

        saida.append(UInt8(nome.utf8.count))
        saida.append(contentsOf: nome.utf8)
        saida.append(contentsOf: [UInt8(corpo * 10), UInt8(l), UInt8(a)])
        let niveis = (0..<l * a).map { UInt8((Int(mapa.bitmapData![$0 * 4 + 3]) + 8) / 17) }
        for i in stride(from: 0, to: niveis.count, by: 2) {
            saida.append(niveis[i] << 4 | (i + 1 < niveis.count ? niveis[i + 1] : 0))
        }
    }
}
let destino = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../src/simbolos.bin")
try! saida.write(to: destino)
print("\(saida.count) bytes")
