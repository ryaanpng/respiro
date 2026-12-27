// Monta as ilustrações do README a partir das fotos do painel. Quem chama é docs/imagens.sh:
//   swift docs/imagens.swift PASTA_DAS_FOTOS PASTA_DE_SAIDA
import AppKit

let fotos = CommandLine.arguments[1], saida = CommandLine.arguments[2]
typealias Cor = NSColor
func cor(_ hex: Int, _ a: Double = 1) -> Cor {
    Cor(srgbRed: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255, alpha: a)
}
func foto(_ idioma: String, _ nome: String) -> NSImage {
    guard let i = NSImage(contentsOfFile: "\(fotos)/\(idioma)/\(nome).png") else { fatalError("falta \(idioma)/\(nome)") }
    let r = i.representations[0]
    // As fotos saem em tela retina: cada ponto tem dois pixels.
    i.size = NSSize(width: r.pixelsWide / 2, height: r.pixelsHigh / 2)
    return i
}

/// Desenha com o topo em cima e salva em 2x.
func imagem(_ arquivo: String, _ l: Double, _ a: Double, _ desenhar: () -> Void) {
    let mapa = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(l * 2), pixelsHigh: Int(a * 2), bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    mapa.size = NSSize(width: l, height: a)
    let c = NSGraphicsContext(bitmapImageRep: mapa)!
    let virado = NSGraphicsContext(cgContext: c.cgContext, flipped: true)
    NSGraphicsContext.current = virado
    c.cgContext.translateBy(x: 0, y: a)
    c.cgContext.scaleBy(x: 1, y: -1)
    desenhar()
    virado.flushGraphics()
    try! mapa.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: "\(saida)/\(arquivo)"))
}

func caixa(_ q: NSRect, _ raio: Double) -> NSBezierPath { NSBezierPath(roundedRect: q, xRadius: raio, yRadius: raio) }

/// Fundo da ilustração: verde do ícone, com duas luzes.
func fundo(_ l: Double, _ a: Double) {
    let q = NSRect(x: 0, y: 0, width: l, height: a)
    caixa(q, 22).addClip()
    NSGradient(colors: [cor(0x2F6E4B), cor(0x1D4433), cor(0x12241D)])!.draw(in: q, angle: 60)
    for (x, y, r, c) in [(0.12, 0.05, 0.55, cor(0xB4EDA2, 0.28)), (0.95, 0.9, 0.5, cor(0x4FB3A5, 0.22))] {
        let p = NSPoint(x: l * x, y: a * y)
        NSGradient(starting: c, ending: c.withAlphaComponent(0))!.draw(fromCenter: p, radius: 0, toCenter: p, radius: l * r, options: [])
    }
}

func painel(_ i: NSImage, _ x: Double, _ y: Double, claro: Bool = false, escala e: Double = 1) {
    let q = NSRect(x: x, y: y, width: i.size.width * e, height: i.size.height * e)
    NSGraphicsContext.saveGraphicsState()
    let s = NSShadow()
    (s.shadowColor, s.shadowBlurRadius, s.shadowOffset) = (cor(0, 0.45), 26, NSSize(width: 0, height: -12))
    s.set()
    (claro ? cor(0xF3F4F4) : cor(0x1F2123)).setFill()
    caixa(q, 18 * e).fill()
    NSGraphicsContext.restoreGraphicsState()
    i.draw(in: q, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: [.interpolation: NSImageInterpolation.high.rawValue])
    (claro ? cor(0, 0.10) : cor(0xFFFFFF, 0.14)).setStroke()
    let borda = caixa(q.insetBy(dx: 0.5, dy: 0.5), 18 * e)
    borda.lineWidth = 1
    borda.stroke()
}

func texto(_ t: String, _ x: Double, _ y: Double, _ tam: Double, _ peso: NSFont.Weight, _ c: Cor, largura: Double = 2000, centro: Bool = false, direita: Bool = false) {
    let p = NSMutableParagraphStyle()
    p.alignment = centro ? .center : direita ? .right : .left
    p.lineSpacing = tam * 0.18
    let f = NSFont.monospacedDigitSystemFont(ofSize: tam, weight: peso)
    (t as NSString).draw(with: NSRect(x: x, y: y, width: largura, height: 1000), options: [.usesLineFragmentOrigin], attributes: [.font: f, .foregroundColor: c, .paragraphStyle: p])
}

/// Barra de menus com os medidores e o relógio.
func barra(_ i: NSImage, _ x: Double, _ y: Double, _ l: Double, claro: Bool, relogio: String) {
    let q = NSRect(x: x, y: y, width: l, height: 32)
    (claro ? cor(0xFFFFFF, 0.86) : cor(0x000000, 0.42)).setFill()
    caixa(q, 9).fill()
    let c = claro ? cor(0x1B1B1D) : cor(0xFFFFFF, 0.92)
    texto(relogio, x, y + 8, 12.5, .medium, c, largura: l - 14, direita: true)
    let fim = x + l - 14 - (relogio as NSString).size(withAttributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: 12.5, weight: .medium)]).width - 18
    i.draw(in: NSRect(x: fim - i.size.width, y: y + 7, width: i.size.width, height: i.size.height), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
}

let relogios = ["en": "Sun Dec 27  9:41 AM", "pt": "dom. 27 dez.  09:41"]
let frases = [
    "en": ("Your Mac, at a glance.", "RAM, CPU, GPU, disk, network and battery\nin the menu bar. Frees memory and disk space\nwhen you ask. About 1 MB, native, no tracking."),
    "pt": ("O seu Mac num relance.", "RAM, CPU, GPU, disco, rede e bateria na\nbarra de menus. Libera memória e disco quando\nvocê manda. Cerca de 1 MB, nativo, sem rastreio."),
]
let abas = ["ram", "cpu", "gpu", "disco", "rede", "bateria"]

for i in ["en", "pt"] {
    let um = foto(i, "escuro-ram").size
    let (L, A) = (um.width, um.height)

    imagem("\(i)-capa.png", 1200, 700) {
        fundo(1200, 700)
        barra(foto(i, "escuro-barra-tres"), 16, 14, 1168, claro: false, relogio: relogios[i]!)
        painel(foto(i, "claro-disco"), 1200 - 2 * L - 10, 104, claro: true)
        painel(foto(i, "escuro-ram"), 1200 - L - 60, 62)
        let icone = NSImage(contentsOfFile: "icone/Respiro.icns")!
        icone.draw(in: NSRect(x: 52, y: 168, width: 112, height: 112), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        texto("Respiro", 62, 292, 58, .bold, .white)
        texto(frases[i]!.0, 64, 372, 21, .semibold, cor(0xB9F0A8))
        texto(frases[i]!.1, 64, 412, 15.5, .regular, cor(0xFFFFFF, 0.82), largura: 420)
    }

    imagem("\(i)-abas.png", 3 * L + 4 * 32, 2 * A + 3 * 32) {
        fundo(3 * L + 4 * 32, 2 * A + 3 * 32)
        for (n, a) in abas.enumerated() {
            painel(foto(i, "escuro-\(a)"), 32 + Double(n % 3) * (L + 32), 32 + Double(n / 3) * (A + 32))
        }
    }

    for (nome, a, b) in [
        ("ram", "escuro-ram-lista", "escuro-ram-confirmar"), ("disco", "escuro-caches-lista", "escuro-pastas-lista"),
        ("servidores", "escuro-servidores", "claro-servidores"), ("render", "escuro-render-lista", "escuro-render-ligado"),
        ("historico", "escuro-dia-ram", "escuro-dia-cpu"),
    ] {
        let (x, y) = (foto(i, a), foto(i, b))
        let alto = max(x.size.height, y.size.height)
        let (l, h) = (2 * L + 3 * 40, alto + 80)
        imagem("\(i)-\(nome).png", l, h) {
            fundo(l, h)
            painel(x, 40, 40, claro: a.hasPrefix("claro"))
            painel(y, 80 + L, 40, claro: b.hasPrefix("claro"))
        }
    }

    let combinacoes = ["uma", "tres", "rede", "todas", "nenhuma", "alerta"]
    imagem("\(i)-barra.png", 1000, 3 * 46 + 34) {
        fundo(1000, 3 * 46 + 34)
        for (n, c) in combinacoes.enumerated() {
            let claro = n % 2 == 1
            barra(foto(i, "\(claro ? "claro" : "escuro")-barra-\(c)"), 20 + Double(n % 2) * 485, 24 + Double(n / 2) * 46, 475, claro: claro, relogio: String(relogios[i]!.suffix(i == "en" ? 7 : 5)))
        }
    }
}

let nomes = [("en", "English"), ("pt", "Português"), ("es", "Español"), ("fr", "Français"), ("de", "Deutsch"), ("it", "Italiano")]
let L = foto("en", "escuro-ram").size.width
imagem("idiomas.png", 3 * L + 4 * 28, 2 * 282 + 24) {
    fundo(3 * L + 4 * 28, 2 * 282 + 24)
    for (n, (i, nome)) in nomes.enumerated() {
        let (x, y) = (28 + Double(n % 3) * (L + 28), 28 + Double(n / 3) * 282)
        NSGraphicsContext.saveGraphicsState()
        caixa(NSRect(x: x, y: y, width: L, height: 222), 18).addClip()
        painel(foto(i, "escuro-ram"), x, y)
        NSGraphicsContext.restoreGraphicsState()
        texto(nome, x, y + 230, 13, .semibold, cor(0xB9F0A8), largura: L, centro: true)
    }
}

// Quadros da animação: cada aba parada e uma passagem curta para a próxima.
let A = foto("en", "escuro-ram").size.height
for (n, a) in abas.enumerated() {
    let (daqui, dali) = (foto("en", "escuro-\(a)"), foto("en", "escuro-\(abas[(n + 1) % 6])"))
    for passo in 0..<5 {
        imagem(String(format: "quadro-%02d.png", n * 5 + passo), L + 60, A + 60) {
            fundo(L + 60, A + 60)
            painel(daqui, 30, 30)
            if passo > 0 {
                NSGraphicsContext.current!.cgContext.setAlpha(Double(passo) / 5)
                painel(dali, 30, 30)
            }
        }
    }
}
