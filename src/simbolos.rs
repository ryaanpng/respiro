//! Símbolos do painel, já desenhados por icone/simbolos.swift.

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::{NSSize, NSString};

static PRONTOS: &[u8] = include_bytes!("simbolos.bin");

struct Simbolo {
    nome: &'static [u8],
    /// Tamanho da letra que ele acompanha, em décimos de ponto.
    corpo: u8,
    largura: usize,
    altura: usize,
    niveis: &'static [u8],
}

fn todos() -> impl Iterator<Item = Simbolo> {
    let mut resto = PRONTOS;
    std::iter::from_fn(move || {
        let (n, r) = resto.split_first()?;
        let (nome, r) = r.split_at_checked(*n as usize)?;
        let (&[corpo, l, a], r) = r.split_first_chunk::<3>()?;
        let (largura, altura) = (l as usize, a as usize);
        let (niveis, r) = r.split_at_checked((largura * altura).div_ceil(2))?;
        resto = r;
        Some(Simbolo { nome, corpo, largura, altura, niveis })
    })
}

/// Sem cor, a imagem serve de molde: quem pinta é o botão.
pub fn simbolo(nome: &str, corpo: f64, cor: Option<&NSColor>) -> Retained<NSImage> {
    let decimos = (corpo * 10.0) as u8;
    let pronto = todos().find(|s| s.corpo == decimos && s.nome == nome.as_bytes());
    pronto.and_then(|s| pintar(&s, cor)).unwrap_or_else(|| do_sistema(nome, corpo, cor))
}

fn pintar(s: &Simbolo, cor: Option<&NSColor>) -> Option<Retained<NSImage>> {
    let espaco = NSColorSpace::sRGBColorSpace();
    let c = match cor {
        // Também resolve as cores do sistema no tema em que se está desenhando.
        Some(c) => c.colorUsingColorSpace(&espaco)?,
        None => NSColor::blackColor().colorUsingColorSpace(&espaco)?,
    };
    let c = [c.redComponent(), c.greenComponent(), c.blueComponent(), c.alphaComponent()];
    let mapa = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            s.largura as isize,
            s.altura as isize,
            8,
            4,
            true,
            false,
            NSCalibratedRGBColorSpace,
            s.largura as isize * 4,
            32,
        )
    }?;
    let pontos = unsafe { std::slice::from_raw_parts_mut(mapa.bitmapData(), s.largura * s.altura * 4) };
    for (i, p) in pontos.chunks_exact_mut(4).enumerate() {
        let par = s.niveis[i / 2];
        let nivel = if i % 2 == 0 { par >> 4 } else { par & 15 };
        let alfa = nivel as f64 / 15.0 * c[3];
        // As cores vão multiplicadas pela transparência, como o AppKit espera.
        let cheio = [c[0] * alfa, c[1] * alfa, c[2] * alfa, alfa];
        p.iter_mut().zip(cheio).for_each(|(p, v)| *p = (v * 255.0).round() as u8);
    }
    let mapa = mapa.bitmapImageRepByRetaggingWithColorSpace(&espaco)?;
    let tamanho = NSSize::new(s.largura as f64 / 2.0, s.altura as f64 / 2.0);
    mapa.setSize(tamanho);
    let img = NSImage::initWithSize(NSImage::alloc(), tamanho);
    img.addRepresentation(&mapa);
    img.setTemplate(cor.is_none());
    Some(img)
}

/// Para um símbolo que ainda não foi incluído no arquivo.
fn do_sistema(nome: &str, corpo: f64, cor: Option<&NSColor>) -> Retained<NSImage> {
    let base = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(nome), None)
        .unwrap_or_else(NSImage::new);
    let mut ajuste = NSImageSymbolConfiguration::configurationWithPointSize_weight(corpo, unsafe { NSFontWeightMedium });
    if let Some(c) = cor {
        ajuste = ajuste.configurationByApplyingConfiguration(&NSImageSymbolConfiguration::configurationWithHierarchicalColor(c));
    }
    base.imageWithSymbolConfiguration(&ajuste).unwrap_or(base)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn arquivo_de_simbolos_inteiro() {
        let lidos: usize = todos().map(|s| s.nome.len() + 4 + s.niveis.len()).sum();
        assert_eq!(lidos, PRONTOS.len());
        assert!(todos().all(|s| s.niveis.iter().any(|n| *n != 0)));
    }

    /// Procura no código os textos que são nome de símbolo: todos têm de estar no arquivo.
    #[test]
    fn nenhum_simbolo_do_painel_faltando() {
        let rodape = include_str!("app.rs").split("fn rotulo(self)").nth(1).unwrap().split("\n    }\n").next().unwrap();
        let mut achados = 0;
        for fonte in [include_str!("painel.rs"), rodape] {
            for nome in fonte.split('"').filter(|t| t.len() > 2 && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')) {
                if NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(nome), None).is_some() {
                    assert!(todos().any(|s| s.nome == nome.as_bytes()), "falta {nome} em icone/simbolos.swift");
                    achados += 1;
                }
            }
        }
        assert!(achados > 40, "{achados}");
    }
}
