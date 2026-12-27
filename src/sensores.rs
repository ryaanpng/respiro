//! O que muda o tempo todo fora do processador: rede, disco, bateria, temperatura e ventoinha.
//! Tudo sem senha. Só a rede por aplicativo depende de um programa do macOS (nettop), e ele
//! roda apenas com a aba Rede aberta.

use std::collections::HashMap;
use std::ffi::{CStr, c_int, c_void};
use std::mem::{size_of, zeroed};
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::time::Instant;

use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use crate::leituras::{propriedade, servicos};

unsafe extern "C" {
    static mach_task_self_: u32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceOpen(servico: u32, tarefa: u32, tipo: u32, conexao: *mut u32) -> c_int;
    fn IOConnectCallStructMethod(c: u32, n: u32, e: *const c_void, te: usize, s: *mut c_void, ts: *mut usize) -> c_int;
    fn IOPMAssertionCreateWithName(tipo: *const AnyObject, nivel: u32, nome: *const AnyObject, id: *mut u32) -> c_int;
    fn IOPMAssertionRelease(id: u32) -> c_int;
}

// ------------------------------------------------------------------- ritmo

/// Transforma dois contadores que só crescem em bytes por segundo.
#[derive(Default)]
pub struct Ritmo(Option<(Instant, [u64; 2])>);

impl Ritmo {
    pub fn medir(&mut self, agora: [u64; 2]) -> [f64; 2] {
        let t = Instant::now();
        let Some((antes, v)) = self.0.replace((t, agora)) else { return [0.0; 2] };
        let s = t.duration_since(antes).as_secs_f64();
        // Leituras coladas exageram; contador que voltou é placa trocada ou reiniciada.
        std::array::from_fn(|i| if s < 0.05 { 0.0 } else { agora[i].saturating_sub(v[i]) as f64 / s })
    }
}

// -------------------------------------------------------------------- rede

/// Recebido e enviado desde que o Mac ligou, pelas placas de verdade (Wi-Fi e cabo). VPN e
/// pontes ficam de fora: o tráfego delas já passa por uma placa e contaria duas vezes.
pub fn trafego() -> [u64; 2] {
    let mut soma = [0; 2];
    unsafe {
        let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
        let mut tam = 0usize;
        if libc::sysctl(mib.as_mut_ptr(), 6, null_mut(), &mut tam, null_mut(), 0) != 0 {
            return soma;
        }
        let mut b = vec![0u8; tam + 1024];
        tam = b.len();
        if libc::sysctl(mib.as_mut_ptr(), 6, b.as_mut_ptr().cast(), &mut tam, null_mut(), 0) != 0 {
            return soma;
        }
        let mut i = 0;
        while i + 4 <= tam {
            let passo = u16::from_ne_bytes([b[i], b[i + 1]]) as usize;
            if passo == 0 {
                break;
            }
            if b[i + 3] as c_int == libc::RTM_IFINFO2 && i + size_of::<libc::if_msghdr2>() <= tam {
                let m: libc::if_msghdr2 = std::ptr::read_unaligned(b[i..].as_ptr().cast());
                let mut nome = [0; libc::IF_NAMESIZE];
                if !libc::if_indextoname(m.ifm_index as u32, nome.as_mut_ptr()).is_null()
                    && CStr::from_ptr(nome.as_ptr()).to_bytes().starts_with(b"en")
                {
                    let d = std::ptr::addr_of!(m.ifm_data).read_unaligned();
                    soma[0] += d.ifi_ibytes;
                    soma[1] += d.ifi_obytes;
                }
            }
            i += passo;
        }
    }
    soma
}

/// Endereço deste Mac na rede local.
pub fn endereco() -> Option<String> {
    unsafe {
        let mut lista = null_mut();
        if libc::getifaddrs(&mut lista) != 0 {
            return None;
        }
        let mut achado = None;
        let mut p = lista;
        while !p.is_null() && achado.is_none() {
            let a = &*p;
            if !a.ifa_addr.is_null()
                && (*a.ifa_addr).sa_family as c_int == libc::AF_INET
                && CStr::from_ptr(a.ifa_name).to_bytes().starts_with(b"en")
            {
                let s: libc::sockaddr_in = std::ptr::read_unaligned(a.ifa_addr.cast());
                let ip = std::net::Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr));
                achado = (!ip.is_link_local()).then(|| ip.to_string());
            }
            p = a.ifa_next;
        }
        libc::freeifaddrs(lista);
        achado
    }
}

/// Bytes recebidos e enviados por processo, somando as conexões abertas agora.
pub fn trafego_por_processo() -> HashMap<i32, [u64; 2]> {
    let saida = Command::new("/usr/bin/nettop")
        .args(["-P", "-x", "-L", "1", "-J", "bytes_in,bytes_out"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    saida.map(|s| ler_nettop(&String::from_utf8_lossy(&s.stdout))).unwrap_or_default()
}

/// Linhas como `Brave Browser H.854,1198682,498941,`. O nome pode ter vírgula e ponto.
fn ler_nettop(texto: &str) -> HashMap<i32, [u64; 2]> {
    let linha = |l: &str| {
        let mut partes = l.trim_end_matches(',').rsplitn(3, ',');
        let sai = partes.next()?.parse().ok()?;
        let entra = partes.next()?.parse().ok()?;
        let pid = partes.next()?.rsplit('.').next()?.parse().ok()?;
        Some((pid, [entra, sai]))
    };
    texto.lines().filter_map(linha).collect()
}

/// Diferença entre duas fotos do nettop, em bytes por segundo.
pub fn ritmo_por_processo(antes: &HashMap<i32, [u64; 2]>, agora: &HashMap<i32, [u64; 2]>, s: f64) -> HashMap<i32, f64> {
    let conta = |(pid, v): (&i32, &[u64; 2])| {
        let a = antes.get(pid)?;
        let n = v[0].saturating_sub(a[0]) + v[1].saturating_sub(a[1]);
        (n > 0 && s > 0.0).then(|| (*pid, n as f64 / s))
    };
    agora.iter().filter_map(conta).collect()
}

// ------------------------------------------------------------------- disco

/// Lido e gravado em todos os discos desde que o Mac ligou.
pub fn movimento_do_disco(drivers: &[u32]) -> [u64; 2] {
    let mut soma = [0; 2];
    for d in drivers {
        let Some(est) = propriedade(*d, "Statistics").and_then(|p| p.downcast::<NSDictionary>().ok()) else { continue };
        for (s, chave) in soma.iter_mut().zip(["Bytes (Read)", "Bytes (Write)"]) {
            let v = est.objectForKey(&NSString::from_str(chave)).and_then(|v| v.downcast::<NSNumber>().ok());
            *s += v.map_or(0, |v| v.as_u64());
        }
    }
    soma
}

// ----------------------------------------------------------------- bateria

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Bateria {
    pub carga: f64,
    pub na_tomada: bool,
    pub carregando: bool,
    pub cheia: bool,
    /// Até acabar ou até encher. Ausente enquanto o macOS ainda calcula.
    pub minutos: Option<u64>,
    pub ciclos: u64,
    pub graus: Option<f64>,
}

pub fn bateria(servico: u32) -> Option<Bateria> {
    let numero = |chave: &str| Some(propriedade(servico, chave)?.downcast::<NSNumber>().ok()?.as_i64());
    let sim = |chave: &str| numero(chave).unwrap_or(0) != 0;
    let maxima = numero("MaxCapacity").filter(|m| *m > 0)?;
    Some(Bateria {
        carga: 100.0 * numero("CurrentCapacity")? as f64 / maxima as f64,
        na_tomada: sim("ExternalConnected"),
        carregando: sim("IsCharging"),
        cheia: sim("FullyCharged"),
        minutos: numero("TimeRemaining").filter(|m| (1..65535).contains(m)).map(|m| m as u64),
        ciclos: numero("CycleCount").unwrap_or(0) as u64,
        graus: None,
    })
}

/// A saúde que aparece nos Ajustes. Leva quase um segundo; pedir uma vez só, fora da tela.
pub fn saude_da_bateria() -> Option<u32> {
    let s = Command::new("/usr/sbin/system_profiler").args(["SPPowerDataType", "-json"]).stdin(Stdio::null()).output().ok()?;
    ler_saude(&String::from_utf8_lossy(&s.stdout))
}

fn ler_saude(json: &str) -> Option<u32> {
    let resto = json.split("\"sppower_battery_health_maximum_capacity\"").nth(1)?;
    resto.split('"').nth(1)?.trim_end_matches('%').trim().parse().ok()
}

// -------------------------------------------- temperatura, ventoinha e consumo

/// Formato fixo do AppleSMC, o chip que cuida de energia e temperatura.
#[repr(C)]
#[derive(Clone, Copy)]
struct Mensagem {
    chave: u32,
    versao: [u8; 8],
    limites: [u8; 16],
    tamanho: u32,
    tipo: u32,
    atributos: [u8; 4],
    resultado: u8,
    estado: u8,
    comando: u8,
    _folga: u8,
    indice: u32,
    bytes: [u8; 32],
}

pub struct Smc {
    conexao: u32,
    nucleos: Vec<u32>,
}

const fn chave(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}

impl Smc {
    pub fn novo() -> Option<Self> {
        let servico = *servicos(c"AppleSMC").first()?;
        let mut conexao = 0;
        if unsafe { IOServiceOpen(servico, mach_task_self_, 0, &mut conexao) } != 0 {
            return None;
        }
        let mut s = Self { conexao, nucleos: Vec::new() };
        s.nucleos = s.achar_nucleos();
        Some(s)
    }

    fn chamar(&self, comando: u8, chave: u32, tamanho: u32, indice: u32) -> Option<Mensagem> {
        unsafe {
            let e = Mensagem { chave, tamanho, comando, indice, ..zeroed() };
            let mut s: Mensagem = zeroed();
            let mut n = size_of::<Mensagem>();
            let r = IOConnectCallStructMethod(self.conexao, 2, (&raw const e).cast(), n, (&raw mut s).cast(), &mut n);
            (r == 0 && s.resultado == 0).then_some(s)
        }
    }

    fn ler(&self, k: u32) -> Option<f64> {
        let info = self.chamar(9, k, 0, 0)?;
        if info.tipo != chave(b"flt ") {
            return None;
        }
        let v = self.chamar(5, k, info.tamanho, 0)?.bytes;
        Some(f32::from_ne_bytes([v[0], v[1], v[2], v[3]]) as f64).filter(|v| v.is_finite())
    }

    /// Sensores dos núcleos: "Tp" e "Te". Os nomes mudam a cada chip, por isso a procura. No
    /// final "b" vem a leitura do momento; "x" e "z" são picos e limites.
    fn achar_nucleos(&self) -> Vec<u32> {
        let Some(total) = self.chamar(9, chave(b"#KEY"), 0, 0).and_then(|i| self.chamar(5, chave(b"#KEY"), i.tamanho, 0)) else {
            return Vec::new();
        };
        let total = u32::from_be_bytes([total.bytes[0], total.bytes[1], total.bytes[2], total.bytes[3]]).min(5000);
        let todos: Vec<u32> = (0..total)
            .filter_map(|i| Some(self.chamar(8, 0, 0, i)?.chave))
            .filter(|k| matches!(k.to_be_bytes(), [b'T', b'p' | b'e', ..]))
            .collect();
        let agora: Vec<u32> = todos.iter().copied().filter(|k| k.to_be_bytes()[3] == b'b').collect();
        if agora.is_empty() { todos } else { agora }
    }

    /// O núcleo mais quente, em graus.
    pub fn temperatura(&self) -> Option<f64> {
        self.nucleos.iter().filter_map(|k| self.ler(*k)).filter(|g| (5.0..130.0).contains(g)).reduce(f64::max)
    }

    /// Rotações por minuto. Ausente em Mac sem ventoinha.
    pub fn ventoinha(&self) -> Option<f64> {
        self.ler(chave(b"F0Ac"))
    }

    pub fn temperatura_da_bateria(&self) -> Option<f64> {
        self.ler(chave(b"TB0T")).filter(|g| (-20.0..90.0).contains(g))
    }

    /// Consumo do Mac inteiro, em watts.
    pub fn consumo(&self) -> Option<f64> {
        self.ler(chave(b"PSTR")).filter(|w| (0.0..500.0).contains(w))
    }
}

// ---------------------------------------------------------- manter acordado

/// Enquanto existir, o Mac não dorme por falta de uso.
pub struct Acordado(u32);

impl Acordado {
    /// Com `tela`, ela também fica acesa.
    pub fn novo(tela: bool) -> Option<Self> {
        let tipo = NSString::from_str(if tela { "PreventUserIdleDisplaySleep" } else { "PreventUserIdleSystemSleep" });
        let nome = NSString::from_str(if tela { "Respiro: manter o Mac acordado" } else { "Respiro: modo render" });
        let mut id = 0;
        let r = unsafe { IOPMAssertionCreateWithName((&raw const *tipo).cast(), 255, (&raw const *nome).cast(), &mut id) };
        (r == 0).then_some(Self(id))
    }
}

impl Drop for Acordado {
    fn drop(&mut self) {
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_o_nettop() {
        let m = ler_nettop(",bytes_in,bytes_out,\nlaunchd.1,0,0,\nBrave Browser H.854,1198682,498941,\ncom.apple.x, y.77,5,6,\n");
        assert_eq!(m.len(), 3);
        assert_eq!(m[&854], [1198682, 498941]);
        assert_eq!(m[&77], [5, 6]);
    }

    #[test]
    fn ritmo_da_rede_ignora_conexao_que_fechou() {
        let antes = HashMap::from([(1, [1000, 0]), (2, [9000, 0]), (4, [5, 5])]);
        let agora = HashMap::from([(1, [3000, 1000]), (2, [10, 0]), (3, [700, 0]), (4, [5, 5])]);
        assert_eq!(ritmo_por_processo(&antes, &agora, 2.0), HashMap::from([(1, 1500.0)]));
    }

    #[test]
    fn le_a_saude_da_bateria() {
        assert_eq!(ler_saude("{\"x\":1,\"sppower_battery_health_maximum_capacity\" : \"85%\"}"), Some(85));
        assert_eq!(ler_saude("{}"), None);
    }

    #[test]
    fn mensagem_do_smc_tem_o_tamanho_do_chip() {
        assert_eq!(size_of::<Mensagem>(), 80);
    }

    #[test]
    fn sensores_reais_fazem_sentido() {
        let [entrou, _] = trafego();
        assert!(entrou > 0);
        if let Some(s) = Smc::novo() {
            assert!(s.temperatura().is_none_or(|g| (5.0..130.0).contains(&g)));
            assert!(s.consumo().is_none_or(|w| w > 0.0));
        }
        if let Some(b) = servicos(c"AppleSmartBattery").first().and_then(|s| bateria(*s)) {
            assert!((0.0..=100.0).contains(&b.carga), "{b:?}");
        }
    }
}
