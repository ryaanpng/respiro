// Desenha o ícone do Respiro e gera icone/Respiro.icns.
// Uso: swift icone/gerar.swift   (na pasta do projeto)
import AppKit

func cor(_ hex: Int, _ alfa: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: alfa)
}

func desenhar(_ lado: Int) -> Data {
    let img = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: lado, pixelsHigh: lado, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: img)
    let k = CGFloat(lado) / 1024
    NSGraphicsContext.current!.cgContext.scaleBy(x: k, y: k)
    // Tamanhos pequenos pedem traço mais grosso para não sumir.
    let grosso: CGFloat = lado <= 32 ? 104 : 78

    let fundo = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    // Degradê em faixas de um pixel, cada uma de uma cor só. O NSGradient espalha um ruído
    // invisível que o PNG não consegue comprimir e deixa o arquivo várias vezes maior.
    NSGraphicsContext.saveGraphicsState()
    fundo.addClip()
    let (de, ate) = (cor(0x14241C), cor(0x2F6B48))
    for linha in 0..<lado {
        let y = CGFloat(linha) / k
        de.blended(withFraction: min(max((y - 100) / 824, 0), 1), of: ate)!.setFill()
        NSRect(x: 0, y: y, width: 1024, height: 1 / k).fill()
    }
    NSGraphicsContext.restoreGraphicsState()

    // O anel é o mesmo medidor do painel.
    let centro = NSPoint(x: 512, y: 512)
    let trilho = NSBezierPath()
    trilho.appendArc(withCenter: centro, radius: 262, startAngle: 0, endAngle: 360)
    trilho.lineWidth = grosso
    cor(0xFFFFFF, 0.13).setStroke()
    trilho.stroke()
    let uso = NSBezierPath()
    uso.appendArc(withCenter: centro, radius: 262, startAngle: 90, endAngle: 90 - 262, clockwise: true)
    uso.lineWidth = grosso
    uso.lineCapStyle = .round
    cor(0xB4EBA2).setStroke()
    uso.stroke()

    // A onda no meio é a respiração.
    let onda = NSBezierPath()
    onda.move(to: NSPoint(x: 392, y: 500))
    onda.curve(to: NSPoint(x: 512, y: 512), controlPoint1: NSPoint(x: 428, y: 584), controlPoint2: NSPoint(x: 476, y: 584))
    onda.curve(to: NSPoint(x: 632, y: 524), controlPoint1: NSPoint(x: 548, y: 440), controlPoint2: NSPoint(x: 596, y: 440))
    onda.lineWidth = grosso * 0.68
    onda.lineCapStyle = .round
    cor(0xFFFFFF).setStroke()
    onda.stroke()
    return img.representation(using: .png, properties: [:])!
}

let pasta = NSTemporaryDirectory() + "Respiro.iconset"
try? FileManager.default.createDirectory(atPath: pasta, withIntermediateDirectories: true)
// Cada tamanho uma vez só: 256 e 512 pixels já servem de 256 e 512 pontos, e repetir o mesmo
// desenho com outro nome dobraria o arquivo. O macOS escolhe o mais próximo.
for (nome, lado) in [("16x16", 16), ("16x16@2x", 32), ("32x32@2x", 64), ("128x128", 128), ("128x128@2x", 256), ("256x256@2x", 512)] {
    try! desenhar(lado).write(to: URL(fileURLWithPath: "\(pasta)/icon_\(nome).png"))
}
let p = Process()
p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", "-o", "icone/Respiro.icns", pasta]
try! p.run()
p.waitUntilExit()
try? FileManager.default.removeItem(atPath: pasta)
print(p.terminationStatus == 0 ? "Pronto: icone/Respiro.icns" : "iconutil falhou")
