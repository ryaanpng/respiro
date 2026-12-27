//! Avisos do macOS, só quando há algo a fazer: memória no limite, disco no fim, bateria acabando
//! ou um app preso no processador. Cada motivo avisa uma vez e só volta depois de melhorar.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSBundle, NSError, NSString, ns_string};

// ---------------------------------------------------------------- regras

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motivo {
    Memoria,
    Disco,
    Bateria,
}

pub struct Estado {
    /// 0 normal, 1 alta, 2 no limite.
    pub pressao: u8,
    pub livre: u64,
    /// Carga em %, só fora da tomada.
    pub carga: Option<f64>,
}

#[derive(Default)]
struct Regra {
    desde: Option<Instant>,
    avisado: Option<Instant>,
}

impl Regra {
    /// Verdadeiro quando é hora de avisar: ruim há tempo bastante e melhor desde o último aviso.
    fn passo(&mut self, agora: Instant, ruim: bool, bom: bool, espera: u64, intervalo: u64) -> bool {
        let passou = |t: Instant, s: u64| agora.duration_since(t) >= Duration::from_secs(s);
        if bom && self.avisado.is_some_and(|t| passou(t, intervalo)) {
            self.avisado = None;
        }
        if !ruim {
            self.desde = None;
            return false;
        }
        let pronto = passou(*self.desde.get_or_insert(agora), espera) && self.avisado.is_none();
        if pronto {
            self.avisado = Some(agora);
        }
        pronto
    }
}

#[derive(Default)]
pub struct Regras {
    memoria: Regra,
    disco: Regra,
    bateria: Regra,
}

const GB: u64 = 1_000_000_000;

impl Regras {
    pub fn conferir(&mut self, agora: Instant, e: &Estado) -> Vec<Motivo> {
        let mut v = Vec::new();
        if self.memoria.passo(agora, e.pressao == 2, e.pressao == 0, 20, 2 * 3600) {
            v.push(Motivo::Memoria);
        }
        // Zero é leitura que falhou, não disco cheio.
        if self.disco.passo(agora, (1..10 * GB).contains(&e.livre), e.livre > 12 * GB, 60, 6 * 3600) {
            v.push(Motivo::Disco);
        }
        if self.bateria.passo(agora, e.carga.is_some_and(|c| c <= 15.0), e.carga.is_none_or(|c| c > 20.0), 0, 0) {
            v.push(Motivo::Bateria);
        }
        v
    }
}

/// Conta há quantos minutos seguidos cada processo ocupa um núcleo inteiro.
#[derive(Default)]
pub struct Presos {
    minutos: HashMap<(i32, u64), u32>,
    avisados: HashSet<(i32, u64)>,
}

impl Presos {
    /// Recebe, a cada minuto, quem está no talo. Devolve quem acabou de completar 10 minutos.
    pub fn passo(&mut self, no_talo: &[(i32, u64)]) -> Vec<(i32, u64)> {
        self.minutos.retain(|c, _| no_talo.contains(c));
        let mut v = Vec::new();
        for c in no_talo {
            let n = self.minutos.entry(*c).or_default();
            *n += 1;
            if *n >= 10 && self.avisados.insert(*c) {
                v.push(*c);
            }
        }
        v
    }
}

// ---------------------------------------------------------------- macOS

static NEGADO: AtomicBool = AtomicBool::new(false);

/// O macOS só entrega avisos de um app montado; pelo executável solto, a chamada o derruba.
/// O recurso é carregado aqui, e não na abertura, para não ocupar memória à toa.
fn centro() -> Option<Retained<AnyObject>> {
    if !NSBundle::mainBundle().bundlePath().to_string().ends_with(".app") {
        return None;
    }
    unsafe { NSBundle::bundleWithPath(ns_string!("/System/Library/Frameworks/UserNotifications.framework"))?.load() };
    unsafe { msg_send![AnyClass::get(c"UNUserNotificationCenter")?, currentNotificationCenter] }
}

/// Na primeira vez o macOS pergunta à pessoa; depois só devolve a resposta dela.
pub fn pedir() {
    let Some(c) = centro() else { return };
    let resposta = block2::RcBlock::new(|sim: Bool, _e: *mut NSError| NEGADO.store(!sim.as_bool(), Ordering::Relaxed));
    // 4 é o alerta na tela; sem som e sem número no ícone.
    unsafe { msg_send![&c, requestAuthorizationWithOptions: 4usize, completionHandler: &*resposta] }
}

/// Pergunta ao macOS se os avisos estão liberados. A resposta chega depois, noutra thread.
/// Com a pergunta ainda na tela, sem resposta da pessoa, o macOS já responde "negado".
pub fn consultar(responder: impl Fn(&'static str) + 'static) {
    let Some(c) = centro() else { return responder("só funcionam na cópia montada (.app)") };
    let bloco = block2::RcBlock::new(move |ajustes: std::ptr::NonNull<AnyObject>| {
        let estado: isize = unsafe { msg_send![ajustes.as_ptr(), authorizationStatus] };
        responder(match estado {
            0 => "ainda não pedidos",
            1 => "negados, ou com a pergunta do macOS à espera de resposta",
            _ => "liberados",
        })
    });
    unsafe { msg_send![&c, getNotificationSettingsWithCompletionHandler: &*bloco] }
}

pub fn negado() -> bool {
    NEGADO.load(Ordering::Relaxed)
}

/// `assunto` identifica o aviso: um novo do mesmo assunto toma o lugar do anterior.
pub fn mandar(delegado: &AnyObject, assunto: &str, titulo: &str, texto: &str) {
    let (Some(c), Some(conteudo), Some(pedido)) =
        (centro(), AnyClass::get(c"UNMutableNotificationContent"), AnyClass::get(c"UNNotificationRequest"))
    else {
        return;
    };
    unsafe {
        let _: () = msg_send![&c, setDelegate: delegado];
        let k: Retained<AnyObject> = msg_send![conteudo, new];
        let _: () = msg_send![&k, setTitle: &*NSString::from_str(titulo)];
        let _: () = msg_send![&k, setBody: &*NSString::from_str(texto)];
        let nada: Option<&AnyObject> = None;
        let p: Retained<AnyObject> =
            msg_send![pedido, requestWithIdentifier: &*NSString::from_str(assunto), content: &*k, trigger: nada];
        let falhou = block2::RcBlock::new(|e: *mut NSError| {
            if !e.is_null() {
                NEGADO.store(true, Ordering::Relaxed);
            }
        });
        let _: () = msg_send![&c, addNotificationRequest: &*p, withCompletionHandler: &*falhou];
    }
}

/// Assunto do aviso em que a pessoa clicou.
pub fn assunto_da_resposta(resposta: &AnyObject) -> Option<Retained<NSString>> {
    unsafe {
        let aviso: Option<Retained<AnyObject>> = msg_send![resposta, notification];
        let pedido: Option<Retained<AnyObject>> = msg_send![&*aviso?, request];
        msg_send![&*pedido?, identifier]
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn e(pressao: u8, gb: u64, carga: Option<f64>) -> Estado {
        Estado { pressao, livre: gb * GB, carga }
    }

    #[test]
    fn avisa_uma_vez_e_so_volta_depois_de_melhorar() {
        let mut r = Regras::default();
        let t0 = Instant::now();
        let em = |s: u64| t0 + Duration::from_secs(s);
        assert!(r.conferir(em(0), &e(2, 50, None)).is_empty());
        assert!(r.conferir(em(10), &e(2, 50, None)).is_empty());
        assert_eq!(r.conferir(em(20), &e(2, 50, None)), [Motivo::Memoria]);
        assert!(r.conferir(em(9000), &e(2, 50, None)).is_empty());
        // Melhorou e piorou de novo: conta o tempo do zero.
        assert!(r.conferir(em(9010), &e(0, 50, None)).is_empty());
        assert!(r.conferir(em(9020), &e(2, 50, None)).is_empty());
        assert_eq!(r.conferir(em(9040), &e(2, 50, None)), [Motivo::Memoria]);
        // Um pico curto não avisa, nem um vaivém logo depois do aviso.
        assert!(r.conferir(em(9050), &e(0, 50, None)).is_empty());
        assert!(r.conferir(em(9060), &e(2, 50, None)).is_empty());
        assert!(r.conferir(em(9100), &e(2, 50, None)).is_empty());
    }

    #[test]
    fn disco_e_bateria() {
        let mut r = Regras::default();
        let t0 = Instant::now();
        let em = |s: u64| t0 + Duration::from_secs(s);
        assert!(r.conferir(em(0), &e(0, 0, Some(60.0))).is_empty());
        assert!(r.conferir(em(100), &e(0, 9, Some(60.0))).is_empty());
        assert_eq!(r.conferir(em(161), &e(0, 9, Some(15.0))), [Motivo::Disco, Motivo::Bateria]);
        assert!(r.conferir(em(170), &e(0, 11, Some(14.0))).is_empty());
        // Na tomada rearma; a próxima descarga avisa de novo.
        assert!(r.conferir(em(180), &e(0, 11, None)).is_empty());
        assert_eq!(r.conferir(em(190), &e(0, 11, Some(15.0))), [Motivo::Bateria]);
    }

    #[test]
    fn preso_so_depois_de_dez_minutos_seguidos() {
        let mut p = Presos::default();
        let (a, b) = ((10, 1), (11, 1));
        (0..9).for_each(|_| assert!(p.passo(&[a, b]).is_empty()));
        assert_eq!(p.passo(&[a]), [a]);
        assert!(p.passo(&[a, b]).is_empty());
        (0..8).for_each(|_| assert!(p.passo(&[b]).is_empty()));
        assert_eq!(p.passo(&[b]), [b]);
    }
}
