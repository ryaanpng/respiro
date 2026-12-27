//! Abrir junto com o Mac, pelo mecanismo oficial (Ajustes, Geral, Itens de Início).

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::msg_send;
use objc2_foundation::{NSBundle, NSError};

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Estado {
    Desligado,
    Ligado,
    /// Foi pedido, mas a pessoa desligou nos Ajustes; só ela pode religar por lá.
    EsperandoAjustes,
}

fn classe() -> Option<&'static AnyClass> {
    AnyClass::get(c"SMAppService")
}

fn servico() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![classe()?, mainAppService] }
}

/// Só faz sentido para a cópia instalada: a da pasta de montagem muda de lugar e some.
pub fn instalado() -> bool {
    NSBundle::mainBundle().bundlePath().to_string().starts_with("/Applications/")
}

pub fn estado() -> Estado {
    let Some(s) = servico() else { return Estado::Desligado };
    let n: isize = unsafe { msg_send![&s, status] };
    match n {
        1 => Estado::Ligado,
        2 => Estado::EsperandoAjustes,
        _ => Estado::Desligado,
    }
}

pub fn definir(ligar: bool) -> Result<(), String> {
    let s = servico().ok_or("recurso indisponível neste macOS")?;
    let r: Result<(), Retained<NSError>> =
        unsafe { if ligar { msg_send![&s, registerAndReturnError: _] } else { msg_send![&s, unregisterAndReturnError: _] } };
    r.map_err(|e| e.localizedDescription().to_string())
}

pub fn abrir_ajustes() {
    if let Some(c) = classe() {
        let _: () = unsafe { msg_send![c, openSystemSettingsLoginItems] };
    }
}
