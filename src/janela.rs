//! A janela do painel. Substitui o NSPopover, que sozinho ocupa dezenas de MB em superfícies
//! de vídeo cada vez que abre e fecha.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;

use crate::painel::{CANTO, LARGURA, Painel, ret};

/// Distância da barra de menus e das bordas da tela.
const VAO: f64 = 6.0;
/// Faixa transparente em volta do vidro, para a sombra dele não ser cortada. Não recebe cliques.
const SOMBRA: f64 = 16.0;

define_class!(
    // SAFETY: NSPanel aceita subclasses e esta não implementa Drop.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "RespiroJanela"]
    pub struct Janela;

    unsafe impl NSObjectProtocol for Janela {}

    impl Janela {
        /// Sem barra de título, o macOS negaria o teclado.
        #[unsafe(method(canBecomeKeyWindow))]
        fn aceita_teclado(&self) -> bool {
            true
        }

        #[unsafe(method(cancelOperation:))]
        fn esc(&self, _quem: Option<&AnyObject>) {
            let app = NSApplication::sharedApplication(self.mtm());
            unsafe { app.sendAction_to_from(sel!(fecharPainel:), None, Some(self)) };
        }
    }
);

impl Janela {
    pub fn nova(mtm: MainThreadMarker, painel: &Painel, altura: f64, icone: NSRect, tela: NSRect) -> Retained<Self> {
        let tamanho = NSSize::new(LARGURA, altura);
        let canto = posicao(icone, tela, tamanho);
        let area = ret(canto.x - SOMBRA, canto.y - SOMBRA, LARGURA + 2.0 * SOMBRA, altura + 2.0 * SOMBRA);
        let estilo = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let este: Retained<Self> = unsafe {
            msg_send![
                Self::alloc(mtm),
                initWithContentRect: area,
                styleMask: estilo,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        unsafe { este.setReleasedWhenClosed(false) };
        este.setTitle(ns_string!("Respiro"));
        este.setLevel(NSStatusWindowLevel);
        este.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // Quem decide fechar ao perder a vez é o App.
        este.setHidesOnDeactivate(false);
        este.setAnimationBehavior(NSWindowAnimationBehavior::UtilityWindow);
        este.setOpaque(false);
        este.setBackgroundColor(Some(&NSColor::clearColor()));
        // O vidro tem a sombra dele; a da janela não segue os cantos e sai quadrada.
        este.setHasShadow(false);

        let fundo = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, area.size));
        let vidro = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), ret(SOMBRA, SOMBRA, LARGURA, altura));
        vidro.setCornerRadius(CANTO);
        vidro.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        painel.setFrame(ret(0.0, 0.0, LARGURA, altura));
        vidro.setContentView(Some(painel));
        fundo.addSubview(&vidro);
        este.setContentView(Some(&fundo));
        este
    }

    /// Cresce ou encolhe para baixo; o topo fica preso à barra de menus.
    pub fn ajustar(&self, altura: f64) {
        let altura = altura + 2.0 * SOMBRA;
        let mut q = self.frame();
        if q.size.height == altura {
            return;
        }
        q.origin.y += q.size.height - altura;
        q.size.height = altura;
        self.setFrame_display(q, true);
    }
}

/// Embaixo do ícone e centralizada nele, sem sair da tela. `tela` já vem sem a barra de menus.
fn posicao(icone: NSRect, tela: NSRect, tamanho: NSSize) -> NSPoint {
    let meio = icone.origin.x + icone.size.width / 2.0 - tamanho.width / 2.0;
    let (inicio, fim) = (tela.origin.x + VAO, tela.origin.x + tela.size.width - tamanho.width - VAO);
    let topo = icone.origin.y.min(tela.origin.y + tela.size.height) - VAO;
    NSPoint::new(meio.min(fim).max(inicio).round(), (topo - tamanho.height).max(tela.origin.y))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn abre_embaixo_do_icone_sem_sair_da_tela() {
        let tela = ret(0.0, 0.0, 1440.0, 870.0);
        let t = NSSize::new(340.0, 546.0);
        let em = |x| posicao(ret(x, 874.0, 50.0, 24.0), tela, t);
        assert_eq!((em(900.0).x, em(900.0).y), (755.0, 318.0));
        assert_eq!(em(1400.0).x, 1094.0);
        assert_eq!(em(0.0).x, 6.0);
        // Mais alta que a tela: não passa do pé.
        assert_eq!(posicao(ret(900.0, 874.0, 50.0, 24.0), tela, NSSize::new(340.0, 900.0)).y, 0.0);
    }
}
