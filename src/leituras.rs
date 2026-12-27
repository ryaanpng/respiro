//! Leituras do macOS: CPU, GPU, memória, disco e processos.
//! Tudo vem de contadores do kernel e do IOKit, sem senha e sem abrir outros programas.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use crate::sensores::{self, Bateria, Ritmo, Smc};

unsafe extern "C" {
    fn mach_host_self() -> u32;
    fn mach_timebase_info(base: *mut [u32; 2]) -> c_int;
    fn mach_absolute_time() -> u64;
    static mach_task_self_: u32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(nome: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(porta: u32, filtro: *mut c_void, iter: *mut u32) -> c_int;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IOObjectRelease(objeto: u32) -> c_int;
    fn IORegistryEntryGetChildIterator(item: u32, plano: *const c_char, iter: *mut u32) -> c_int;
    fn IORegistryEntryGetRegistryEntryID(item: u32, id: *mut u64) -> c_int;
    fn IORegistryEntryCreateCFProperty(
        item: u32,
        chave: *const c_void,
        alocador: *const c_void,
        opcoes: u32,
    ) -> *mut AnyObject;
}

/// Intervalo máximo entre duas amostras para a diferença ainda valer como "agora".
const INTERVALO_MAX: f64 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Pressao {
    #[default]
    Normal,
    Alerta,
    Critica,
}

#[derive(Clone, Default, Debug)]
pub struct Memoria {
    pub total: u64,
    pub usada: u64,
    pub apps: u64,
    pub sistema: u64,
    pub comprimida: u64,
    pub cache: u64,
    pub livre: u64,
    pub swap: u64,
    /// Total de bytes que já foram e voltaram do swap.
    pub trocado: u64,
    pub pressao: Pressao,
}

#[derive(Clone, Default, Debug)]
pub struct Cpu {
    pub uso: f64,
    pub usuario: f64,
    pub sistema: f64,
    pub nucleos: Vec<f64>,
}

#[derive(Clone, Default, Debug)]
pub struct Gpu {
    pub uso: f64,
    pub render: f64,
    pub geometria: f64,
    pub memoria: u64,
}

#[derive(Clone, Default, Debug)]
pub struct Disco {
    pub total: u64,
    pub livre: u64,
}

/// Leituras de ritmo e sensores, juntas porque são refeitas ao mesmo tempo.
#[derive(Clone, Default, Debug)]
pub struct Movimento {
    /// Bytes por segundo: recebendo e enviando.
    pub rede: [f64; 2],
    /// Totais desde que o Mac ligou.
    pub trafego: [u64; 2],
    /// Bytes por segundo: lendo e gravando.
    pub disco: [f64; 2],
    /// Gravado no disco desde que o Mac ligou.
    pub gravado: u64,
    /// Bytes por segundo indo e voltando do swap.
    pub swap: f64,
    pub bateria: Option<Bateria>,
    pub watts: Option<f64>,
}

/// Só com o painel aberto.
#[derive(Clone, Default, Debug)]
pub struct Detalhes {
    pub temperatura: Option<f64>,
    pub ventoinha: Option<f64>,
    pub endereco: Option<String>,
    /// Segundos desde que o Mac ligou.
    pub ligado: u64,
}

/// Um aplicativo (ou ferramenta) com todos os seus processos somados.
#[derive(Clone, Debug)]
pub struct Grupo {
    pub nome: String,
    pub app: Option<PathBuf>,
    pub processos: u32,
    pub memoria: u64,
    /// Parte do total do Mac, de 0 a 100.
    pub cpu: f64,
    /// Tempo de GPU usado no intervalo, em %.
    pub gpu: f64,
    /// Energia gasta desde que os processos nasceram, em nanojoules. O gasto do momento não
    /// serve para comparar: num M1 parado são poucos miliwatts por app, e oscila demais.
    pub energia: u64,
    /// Bytes por segundo na rede. Só preenchido na aba Rede.
    pub rede: f64,
    pub pids: Vec<i32>,
}

#[derive(Clone, Debug)]
pub struct Identidade {
    pub nome: String,
    pub app: Option<PathBuf>,
}

pub struct Leitor {
    host: u32,
    ticks_ns: f64,
    memoria_total: u64,
    pub nucleos_eficientes: usize,
    ticks_cpu: Vec<[u32; 4]>,
    gpu: u32,
    ultima_lista: Option<Instant>,
    tempo_processo: HashMap<(i32, u64), u64>,
    tempo_gpu: HashMap<(u64, i32), u64>,
    identidades: HashMap<(i32, u64), Identidade>,
    smc: Option<Smc>,
    bateria: u32,
    discos: Vec<u32>,
    ritmos: [Ritmo; 3],
}

fn sysctl<T: Copy>(nome: &CStr) -> Option<T> {
    unsafe {
        let mut valor: T = zeroed();
        let mut tamanho = size_of::<T>();
        let r = libc::sysctlbyname(
            nome.as_ptr(),
            (&raw mut valor).cast(),
            &mut tamanho,
            null_mut(),
            0,
        );
        (r == 0 && tamanho == size_of::<T>()).then_some(valor)
    }
}

impl Leitor {
    pub fn novo() -> Self {
        Self {
            host: unsafe { mach_host_self() },
            ticks_ns: ticks_ns(),
            memoria_total: sysctl::<u64>(c"hw.memsize").unwrap_or(0),
            nucleos_eficientes: sysctl::<i32>(c"hw.perflevel1.logicalcpu").unwrap_or(0) as usize,
            ticks_cpu: Vec::new(),
            gpu: servicos(c"IOAccelerator").first().copied().unwrap_or(0),
            ultima_lista: None,
            tempo_processo: HashMap::new(),
            tempo_gpu: HashMap::new(),
            identidades: HashMap::new(),
            smc: Smc::novo(),
            bateria: servicos(c"AppleSmartBattery").first().copied().unwrap_or(0),
            discos: servicos(c"IOBlockStorageDriver"),
            ritmos: Default::default(),
        }
    }

    pub fn movimento(&mut self, m: &Memoria) -> Movimento {
        let trafego = sensores::trafego();
        let disco = sensores::movimento_do_disco(&self.discos);
        let [rede, discos, swap] = &mut self.ritmos;
        Movimento {
            rede: rede.medir(trafego),
            trafego,
            disco: discos.medir(disco),
            gravado: disco[1],
            swap: swap.medir([m.trocado, 0])[0],
            bateria: sensores::bateria(self.bateria)
                .map(|b| Bateria { graus: self.smc.as_ref().and_then(Smc::temperatura_da_bateria), ..b }),
            watts: self.smc.as_ref().and_then(Smc::consumo),
        }
    }

    pub fn detalhes(&self) -> Detalhes {
        let ligou = sysctl::<libc::timeval>(c"kern.boottime").map_or(0, |t| t.tv_sec as u64);
        let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Detalhes {
            temperatura: self.smc.as_ref().and_then(Smc::temperatura),
            ventoinha: self.smc.as_ref().and_then(Smc::ventoinha),
            endereco: sensores::endereco(),
            ligado: agora.saturating_sub(ligou),
        }
    }

    pub fn memoria(&self) -> Option<Memoria> {
        unsafe {
            let mut v: libc::vm_statistics64 = zeroed();
            let mut n = (size_of::<libc::vm_statistics64>() / size_of::<c_int>()) as u32;
            let r = libc::host_statistics64(
                self.host,
                libc::HOST_VM_INFO64,
                (&raw mut v).cast(),
                &mut n,
            );
            if r != 0 || self.memoria_total == 0 {
                return None;
            }
            let pagina = libc::sysconf(libc::_SC_PAGESIZE) as u64;
            let b = |n: u32| n as u64 * pagina;
            // Mesma conta do Monitor de Atividade: apps + sistema + comprimida.
            let apps = b(v.internal_page_count).saturating_sub(b(v.purgeable_count));
            let sistema = b(v.wire_count);
            let comprimida = b(v.compressor_page_count);
            let usada = (apps + sistema + comprimida).min(self.memoria_total);
            let cache = (b(v.external_page_count) + b(v.purgeable_count))
                .min(self.memoria_total - usada);
            let swap = sysctl::<libc::xsw_usage>(c"vm.swapusage").map_or(0, |s| s.xsu_used);
            let pressao = match sysctl::<i32>(c"kern.memorystatus_vm_pressure_level") {
                Some(2) => Pressao::Alerta,
                Some(4) => Pressao::Critica,
                _ => Pressao::Normal,
            };
            Some(Memoria {
                total: self.memoria_total,
                usada,
                apps,
                sistema,
                comprimida,
                cache,
                livre: self.memoria_total - usada - cache,
                swap,
                trocado: (v.swapins + v.swapouts) * pagina,
                pressao,
            })
        }
    }

    /// Uso desde a chamada anterior. A primeira chamada só marca o ponto de partida.
    pub fn cpu(&mut self) -> Option<Cpu> {
        let agora = self.ler_ticks()?;
        let antes = std::mem::replace(&mut self.ticks_cpu, agora.clone());
        if antes.len() != agora.len() {
            return None;
        }
        let mut soma = [0u64; 4];
        let mut nucleos = Vec::with_capacity(agora.len());
        for (a, d) in antes.iter().zip(&agora) {
            let dif: [u64; 4] = std::array::from_fn(|i| d[i].wrapping_sub(a[i]) as u64);
            let total: u64 = dif.iter().sum();
            nucleos.push(if total == 0 { 0.0 } else { 100.0 * (total - dif[2]) as f64 / total as f64 });
            for i in 0..4 {
                soma[i] += dif[i];
            }
        }
        let total = soma.iter().sum::<u64>();
        if total == 0 {
            return None;
        }
        let parte = |n: u64| 100.0 * n as f64 / total as f64;
        // Ordem do kernel: usuário, sistema, ocioso, prioridade baixa.
        let (usuario, sistema) = (parte(soma[0] + soma[3]), parte(soma[1]));
        Some(Cpu { uso: usuario + sistema, usuario, sistema, nucleos })
    }

    fn ler_ticks(&self) -> Option<Vec<[u32; 4]>> {
        unsafe {
            let (mut n, mut tam, mut dados) = (0u32, 0u32, null_mut::<c_int>());
            let r = libc::host_processor_info(
                self.host,
                libc::PROCESSOR_CPU_LOAD_INFO,
                &mut n,
                &mut dados,
                &mut tam,
            );
            if r != 0 || dados.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(dados, tam as usize);
            let ticks = v
                .chunks_exact(4)
                .take(n as usize)
                .map(|c| std::array::from_fn(|i| c[i] as u32))
                .collect();
            libc::vm_deallocate(mach_task_self_, dados as usize, tam as usize * size_of::<c_int>());
            Some(ticks)
        }
    }

    pub fn gpu(&self) -> Option<Gpu> {
        let est = propriedade(self.gpu, "PerformanceStatistics")?.downcast::<NSDictionary>().ok()?;
        let n = |chave: &str| {
            let valor = est.objectForKey(&NSString::from_str(chave))?;
            Some(valor.downcast::<NSNumber>().ok()?.as_f64())
        };
        Some(Gpu {
            uso: n("Device Utilization %")?,
            render: n("Renderer Utilization %").unwrap_or(0.0),
            geometria: n("Tiler Utilization %").unwrap_or(0.0),
            memoria: n("In use system memory").unwrap_or(0.0) as u64,
        })
    }

    pub fn disco(&self) -> Option<Disco> {
        unsafe {
            let mut s: libc::statfs = zeroed();
            if libc::statfs(c"/System/Volumes/Data".as_ptr(), &mut s) != 0 {
                return None;
            }
            let bloco = s.f_bsize as u64;
            Some(Disco { total: s.f_blocks * bloco, livre: s.f_bavail * bloco })
        }
    }

    /// Verdadeiro quando ainda não há uma lista anterior para comparar.
    pub fn lista_vazia(&self) -> bool {
        self.ultima_lista.is_none()
    }

    /// Esquece os pontos de partida, para a próxima lista não misturar um intervalo antigo.
    pub fn recomecar_lista(&mut self) {
        self.ultima_lista = None;
        self.tempo_processo.clear();
        self.tempo_gpu.clear();
        self.identidades.clear();
    }

    /// Processos somados por aplicativo. `uso_cpu` é o total do Mac, usado para calcular a
    /// parte dos processos do sistema, que o macOS não deixa medir um a um sem senha.
    pub fn grupos(&mut self, uso_cpu: Option<f64>) -> Vec<Grupo> {
        let agora = Instant::now();
        let intervalo = self
            .ultima_lista
            .replace(agora)
            .map(|t| agora.duration_since(t).as_secs_f64())
            .filter(|s| (0.05..INTERVALO_MAX).contains(s));
        let nucleos = self.ticks_cpu.len().max(1) as f64;

        let mut grupos: HashMap<String, Grupo> = HashMap::new();
        let mut tempos = HashMap::new();
        let mut identidades = HashMap::new();
        let mut chave_do_pid = HashMap::new();
        let mut cpu_medida = 0.0;

        for pid in pids() {
            let uso = uso_do_processo(pid);
            let chave = (pid, uso.map_or(0, |u| u.ri_proc_start_abstime));
            let Some(quem) = self.identidades.remove(&chave).or_else(|| identificar(pid)) else {
                continue;
            };
            let g = grupos.entry(quem.nome.clone()).or_insert_with(|| Grupo {
                nome: quem.nome.clone(),
                app: quem.app.clone(),
                processos: 0,
                memoria: 0,
                cpu: 0.0,
                gpu: 0.0,
                energia: 0,
                rede: 0.0,
                pids: Vec::new(),
            });
            g.pids.push(pid);
            chave_do_pid.insert(pid, quem.nome.clone());
            identidades.insert(chave, quem);
            g.processos += 1;
            if let Some(u) = uso {
                g.memoria += u.ri_phys_footprint;
                g.energia += u.ri_energy_nj;
                let tempo = u.ri_user_time + u.ri_system_time;
                tempos.insert(chave, tempo);
                if let (Some(s), Some(antes)) = (intervalo, self.tempo_processo.get(&chave)) {
                    let ns = tempo.saturating_sub(*antes) as f64 * self.ticks_ns;
                    let parte = ns / 1e9 / s / nucleos * 100.0;
                    g.cpu += parte;
                    cpu_medida += parte;
                }
            }
        }
        self.tempo_processo = tempos;
        self.identidades = identidades;

        if let (Some(total), Some(_), Some(g)) = (uso_cpu, intervalo, grupos.get_mut(SISTEMA)) {
            g.cpu += (total - cpu_medida).max(0.0);
        }

        let mut tempo_gpu = HashMap::new();
        for (cliente, pid, ns) in clientes_gpu(self.gpu) {
            tempo_gpu.insert((cliente, pid), ns);
            if let (Some(s), Some(antes)) = (intervalo, self.tempo_gpu.get(&(cliente, pid)))
                && ns >= *antes
                && let Some(g) = chave_do_pid.get(&pid).and_then(|k| grupos.get_mut(k))
            {
                g.gpu += (ns - antes) as f64 / 1e9 / s * 100.0;
            }
        }
        self.tempo_gpu = tempo_gpu;
        grupos.into_values().collect()
    }
}

// ---------------------------------------------------------------- processos

pub const SISTEMA: &str = "macOS";

/// Quanto vale, em nanossegundos, uma unidade do relógio do processador.
fn ticks_ns() -> f64 {
    let mut base = [0u32; 2];
    unsafe { mach_timebase_info(&mut base) };
    if base[1] == 0 { 1.0 } else { base[0] as f64 / base[1] as f64 }
}

/// O que cada processo desta conta gastou desde a medida anterior.
#[derive(Default)]
pub struct Pesos {
    antes: HashMap<(i32, u64), [u64; 2]>,
    /// Também no relógio do processador, o mesmo da hora de nascimento dos processos.
    quando: Option<(Instant, u64)>,
}

#[derive(Clone, Copy, Debug)]
pub struct Peso {
    pub pid: i32,
    pub nasceu: u64,
    pub memoria: u64,
    /// Núcleos ocupados, em média: 1,0 é um núcleo inteiro o tempo todo.
    pub nucleos: f64,
    pub watts: f64,
}

impl Pesos {
    /// A primeira medida só serve de ponto de partida e volta sem ritmo.
    pub fn medir(&mut self) -> Vec<Peso> {
        let agora = Instant::now();
        let anterior = self.quando.replace((agora, unsafe { mach_absolute_time() }));
        let ns = anterior.map_or(f64::INFINITY, |t| agora.duration_since(t.0).as_nanos().max(1) as f64);
        let base = ticks_ns();
        let mut novos = HashMap::new();
        let ler = |pid: i32| {
            let u = uso_do_processo(pid)?;
            let (chave, gasto) = ((pid, u.ri_proc_start_abstime), [u.ri_user_time + u.ri_system_time, u.ri_energy_nj]);
            // Nascido no meio do intervalo: tudo que gastou foi agora. Um antigo que só apareceu
            // desta vez não tem com o que comparar.
            let novato = anterior.is_some_and(|t| chave.1 >= t.1);
            let antes = self.antes.get(&chave).copied().unwrap_or(if novato { [0, 0] } else { gasto });
            novos.insert(chave, gasto);
            let [cpu, nj] = [0, 1].map(|i| gasto[i].saturating_sub(antes[i]) as f64);
            Some(Peso { pid, nasceu: chave.1, memoria: u.ri_phys_footprint, nucleos: cpu * base / ns, watts: nj / ns })
        };
        let v = pids().into_iter().filter_map(ler).collect();
        self.antes = novos;
        v
    }
}

pub fn pids() -> Vec<i32> {
    unsafe {
        let n = libc::proc_listallpids(null_mut(), 0);
        if n <= 0 {
            return Vec::new();
        }
        let mut v = vec![0i32; n as usize + 64];
        let n = libc::proc_listallpids(v.as_mut_ptr().cast(), (v.len() * size_of::<i32>()) as c_int);
        v.truncate(n.max(0) as usize);
        v.retain(|p| *p > 0);
        v
    }
}

/// rusage_info_v6 (sys/resource.h), a primeira versão com a energia. A libc só vai até a v4.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Uso {
    _uuid: [u8; 16],
    pub ri_user_time: u64,
    pub ri_system_time: u64,
    _v0: [u64; 5],
    pub ri_phys_footprint: u64,
    pub ri_proc_start_abstime: u64,
    _v1_a_v5: [u64; 31],
    pub ri_energy_nj: u64,
    _resto: [u64; 15],
}

pub fn uso_do_processo(pid: i32) -> Option<Uso> {
    unsafe {
        let mut u: Uso = zeroed();
        let r = libc::proc_pid_rusage(pid, 6, (&raw mut u).cast());
        (r == 0).then_some(u)
    }
}

/// Quem abriu o processo. Vale também para os do sistema, como o login que o Terminal põe entre
/// ele e o shell, e que não aparecem nas leituras desta conta.
pub fn pai(pid: i32) -> Option<i32> {
    unsafe {
        let mut i: libc::proc_bsdshortinfo = zeroed();
        let tam = size_of::<libc::proc_bsdshortinfo>() as i32;
        let n = libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut i).cast(), tam);
        (n == tam && i.pbsi_ppid > 0).then_some(i.pbsi_ppid as i32)
    }
}

pub fn caminho(pid: i32) -> Option<String> {
    let mut b = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, b.as_mut_ptr().cast(), b.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&b[..n as usize]).into_owned())
}

/// Argumentos do processo, lidos só para dar nome a scripts (Node, Python). Nada é guardado.
pub fn argumentos(pid: i32) -> String {
    unsafe {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut tam = 0usize;
        if libc::sysctl(mib.as_mut_ptr(), 3, null_mut(), &mut tam, null_mut(), 0) != 0 {
            return String::new();
        }
        let mut b = vec![0u8; tam];
        if libc::sysctl(mib.as_mut_ptr(), 3, b.as_mut_ptr().cast(), &mut tam, null_mut(), 0) != 0
            || tam < 4
        {
            return String::new();
        }
        let argc = i32::from_ne_bytes([b[0], b[1], b[2], b[3]]).max(0) as usize;
        // Depois do número de argumentos vem o executável, zeros de alinhamento e a lista.
        let resto = &b[4..tam];
        let fim = resto.iter().position(|c| *c == 0).unwrap_or(resto.len());
        let inicio = resto[fim..].iter().position(|c| *c != 0).map_or(resto.len(), |i| fim + i);
        resto[inicio..]
            .split(|c| *c == 0)
            .take(argc)
            .map(String::from_utf8_lossy)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Nome curto de um processo de terminal: "node server.js" em vez do caminho inteiro.
pub fn apelido(pid: i32) -> String {
    let args = argumentos(pid);
    let args = if args.is_empty() { caminho(pid).unwrap_or_default() } else { args };
    encurtar(&args)
}

fn encurtar(args: &str) -> String {
    // Números soltos são valor de opção ou pedaço de caminho; não dizem o que está rodando.
    let nomes = args.split_whitespace().map(|p| p.rsplit('/').next().unwrap_or(p));
    let nomes = nomes.filter(|p| !p.is_empty() && !p.starts_with('-') && p.parse::<f64>().is_err());
    let nome = nomes.take(3).collect::<Vec<_>>().join(" ");
    if nome.chars().count() > 38 { nome.chars().take(37).collect::<String>() + "…" } else { nome }
}

pub fn identificar(pid: i32) -> Option<Identidade> {
    let c = caminho(pid)?;
    let arquivo = c.rsplit('/').next().unwrap_or(&c);
    let script = matches!(arquivo, "node" | "bun" | "deno") || arquivo.starts_with("python") || arquivo == "Python";
    let args = if script { argumentos(pid) } else { String::new() };
    Some(dono_da_extensao(&c).unwrap_or_else(|| classificar(&c, &args)))
}

/// Extensões de sistema (VPN, por exemplo) moram fora do app, mas levam o nome dele na frente:
/// io.tailscale.ipn.macsys.network-extension é do io.tailscale.ipn.macsys.
fn dono_da_extensao(caminho: &str) -> Option<Identidade> {
    let mut nome = caminho.strip_prefix("/Library/SystemExtensions/")?.split('/').nth(1)?.strip_suffix(".systemextension")?;
    while let Some((dono, _)) = nome.rsplit_once('.') {
        let app = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(dono));
        if let Some(app) = app.and_then(|u| u.path()) {
            return Some(classificar(&format!("{app}/"), ""));
        }
        nome = dono;
    }
    None
}

fn classificar(caminho: &str, args: &str) -> Identidade {
    let simples = |nome: &str| Identidade { nome: nome.into(), app: None };
    let arquivo = caminho.rsplit('/').next().unwrap_or(caminho);
    let tudo = format!("{caminho} {args}");

    if caminho.contains("/claude/versions/") || arquivo == "claude" {
        return simples("Claude Code");
    }
    if caminho.contains("/.codex/") || arquivo == "codex" {
        return simples("Codex");
    }
    if matches!(arquivo, "node" | "bun" | "deno") || caminho.contains("/node_modules/") {
        for (marca, nome) in [
            ("playwright", "Playwright"),
            ("remotion", "Remotion"),
            ("hyperframes", "HyperFrames"),
            ("tsserver", "TypeScript"),
            ("typescript", "TypeScript"),
            ("/tsc", "TypeScript"),
            ("vite", "Vite"),
        ] {
            if tudo.contains(marca) {
                return simples(nome);
            }
        }
        return simples(if arquivo == "node" { "Node.js" } else { arquivo });
    }
    if arquivo == "chrome-headless-shell" {
        return simples(t!("Chrome sem janela"));
    }
    if arquivo == "Python" || arquivo.starts_with("python") {
        return simples("Python");
    }
    // Só é aplicativo o que mora numa pasta de aplicativos; o resto de /System é serviço.
    if let Some(fim) = caminho.find(".app/") {
        let app = &caminho[..fim + 4];
        let nome = app.rsplit('/').next().unwrap_or(app).trim_end_matches(".app");
        let do_sistema = app.starts_with("/System/") && !app.starts_with("/System/Applications/");
        if !do_sistema || nome == "Finder" {
            return Identidade { nome: nome.into(), app: Some(app.into()) };
        }
    }
    if ["/System/", "/usr/", "/sbin/", "/bin/", "/Library/Apple/"].iter().any(|p| caminho.starts_with(p)) {
        return simples(SISTEMA);
    }
    simples(arquivo)
}

// ---------------------------------------------------------------------- GPU

/// Serviços do IOKit de uma classe. Ficam abertos enquanto o Respiro roda.
pub fn servicos(classe: &CStr) -> Vec<u32> {
    let mut lista = Vec::new();
    unsafe {
        let mut iter = 0;
        let filtro = IOServiceMatching(classe.as_ptr());
        if filtro.is_null() || IOServiceGetMatchingServices(0, filtro, &mut iter) != 0 {
            return lista;
        }
        loop {
            match IOIteratorNext(iter) {
                0 => break,
                s => lista.push(s),
            }
        }
        IOObjectRelease(iter);
    }
    lista
}

pub fn propriedade(item: u32, chave: &str) -> Option<Retained<AnyObject>> {
    if item == 0 {
        return None;
    }
    let chave = NSString::from_str(chave);
    // NSString e CFString são o mesmo objeto; a função devolve o valor já retido.
    unsafe {
        Retained::from_raw(IORegistryEntryCreateCFProperty(
            item,
            (&raw const *chave).cast(),
            null(),
            0,
        ))
    }
}

/// Tempo de GPU acumulado por programa: (cliente do driver, pid, nanossegundos).
fn clientes_gpu(gpu: u32) -> Vec<(u64, i32, u64)> {
    let mut lista = Vec::new();
    let mut iter = 0;
    let plano = CString::new("IOService").unwrap();
    if gpu == 0 || unsafe { IORegistryEntryGetChildIterator(gpu, plano.as_ptr(), &mut iter) } != 0 {
        return lista;
    }
    loop {
        let filho = unsafe { IOIteratorNext(iter) };
        if filho == 0 {
            break;
        }
        if let Some((pid, ns)) = tempo_do_cliente(filho) {
            let mut id = 0;
            if unsafe { IORegistryEntryGetRegistryEntryID(filho, &mut id) } == 0 {
                lista.push((id, pid, ns));
            }
        }
        unsafe { IOObjectRelease(filho) };
    }
    unsafe { IOObjectRelease(iter) };
    lista
}

fn tempo_do_cliente(filho: u32) -> Option<(i32, u64)> {
    let criador = propriedade(filho, "IOUserClientCreator")?.downcast::<NSString>().ok()?.to_string();
    let pid = criador.strip_prefix("pid ")?.split(',').next()?.trim().parse().ok()?;
    let usos = propriedade(filho, "AppUsage")?.downcast::<NSArray>().ok()?;
    let chave = NSString::from_str("accumulatedGPUTime");
    let ns = usos
        .iter()
        .filter_map(|u| {
            let u = u.downcast::<NSDictionary>().ok()?;
            Some(u.objectForKey(&chave)?.downcast::<NSNumber>().ok()?.as_u64())
        })
        .sum();
    Some((pid, ns))
}

// ------------------------------------------------------------------- caches

/// Pastas da Apple ficam de fora: algumas são protegidas (a do Apple Music abre um pedido de
/// permissão e trava a leitura até a resposta) e quem cuida delas é o próprio macOS.
fn cache_da_apple(pasta: &str) -> bool {
    pasta.starts_with("com.apple.") || matches!(pasta, "CloudKit" | "FamilyCircle" | "GeoServices" | "PassKit")
}

/// Tamanho de cada pasta de ~/Library/Caches, da maior para a menor. Só lê metadados.
pub fn medir_caches() -> Vec<(String, u64)> {
    let Some(casa) = std::env::var_os("HOME") else { return Vec::new() };
    let Ok(itens) = std::fs::read_dir(Path::new(&casa).join("Library/Caches")) else {
        return Vec::new();
    };
    let mut lista: Vec<_> = itens
        .flatten()
        .map(|i| (i.file_name().to_string_lossy().into_owned(), i.path()))
        .filter(|(nome, _)| !cache_da_apple(nome))
        .map(|(nome, caminho)| (nome, tamanho(&caminho)))
        .filter(|(_, t)| *t > 0)
        .collect();
    lista.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    lista
}

fn tamanho(raiz: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = std::fs::symlink_metadata(raiz) else { return 0 };
    let mut soma = m.blocks() * 512;
    // Na fila só entram pastas; os arquivos são somados na passagem, sem guardar o caminho.
    let mut fila = if m.is_dir() { vec![raiz.to_path_buf()] } else { Vec::new() };
    while let Some(pasta) = fila.pop() {
        let Ok(itens) = std::fs::read_dir(&pasta) else { continue };
        for item in itens.flatten() {
            let Ok(m) = item.metadata() else { continue };
            soma += m.blocks() * 512;
            if m.is_dir() {
                fila.push(item.path());
            }
        }
    }
    soma
}

#[cfg(test)]
mod testes {
    use super::*;

    fn nome(c: &str, a: &str) -> String {
        classificar(c, a).nome
    }

    #[test]
    fn agrupa_por_aplicativo() {
        let c = "/Applications/Brave Browser.app/Contents/Frameworks/X.framework/Helpers/Brave Browser Helper (Renderer).app/Contents/MacOS/Y";
        let i = classificar(c, "");
        assert_eq!(i.nome, "Brave Browser");
        assert_eq!(i.app, Some("/Applications/Brave Browser.app".into()));
        assert_eq!(nome("/System/Applications/Notes.app/Contents/MacOS/Notes", ""), "Notes");
        assert_eq!(nome("/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", ""), "Finder");
    }

    #[test]
    fn junta_os_servicos_do_sistema() {
        for c in [
            "/usr/libexec/siriknowledged",
            "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock",
            "/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/Resources/WindowServer",
            "/bin/zsh",
        ] {
            assert_eq!(nome(c, ""), SISTEMA, "{c}");
        }
    }

    #[test]
    fn da_nome_as_ferramentas() {
        assert_eq!(nome("/Users/x/.local/share/claude/versions/2.1.348", ""), "Claude Code");
        assert_eq!(nome("/Users/x/.local/share/claude/versions/bundles/2.1@a/claude.app/Contents/MacOS/claude", ""), "Claude Code");
        assert_eq!(nome("/opt/homebrew/Cellar/node/25/bin/node", "node /x/.bin/playwright-mcp"), "Playwright");
        assert_eq!(nome("/opt/homebrew/Cellar/node/25/bin/node", "node server.js"), "Node.js");
        assert_eq!(nome("/x/node_modules/@remotion/compositor-darwin-arm64/ffmpeg", ""), "Remotion");
        assert_eq!(nome("/opt/homebrew/bin/ffmpeg", ""), "ffmpeg");
    }

    #[test]
    fn encurta_o_nome_do_processo() {
        assert_eq!(encurtar("/opt/homebrew/bin/node --inspect /x/y/server.js --port 3000"), "node server.js");
        assert_eq!(encurtar("claude"), "claude");
        assert_eq!(encurtar("node /x/Pasta 1/7 /y/next"), "node Pasta next");
        assert_eq!(encurtar(&"a".repeat(60)).chars().count(), 38);
    }

    #[test]
    fn nao_le_caches_da_apple() {
        assert!(cache_da_apple("com.apple.Music"));
        assert!(!cache_da_apple("com.brave.Browser"));
        assert!(medir_caches().iter().all(|(n, _)| !n.starts_with("com.apple.")));
    }

    #[test]
    fn soma_pastas_sem_seguir_atalhos() {
        let raiz = std::env::temp_dir().join(format!("respiro-teste-{}", std::process::id()));
        std::fs::create_dir_all(raiz.join("a/b")).unwrap();
        std::fs::write(raiz.join("a/b/dados"), vec![1u8; 200_000]).unwrap();
        std::os::unix::fs::symlink("/System", raiz.join("atalho")).unwrap();
        let t = tamanho(&raiz);
        std::fs::remove_dir_all(&raiz).unwrap();
        assert!((200_000..400_000).contains(&t), "{t}");
    }

    #[test]
    fn leituras_reais_fazem_sentido() {
        let mut l = Leitor::novo();
        let m = l.memoria().unwrap();
        assert_eq!(m.usada + m.cache + m.livre, m.total);
        assert!(m.usada > 0);
        l.cpu();
        l.grupos(None);
        std::thread::sleep(std::time::Duration::from_millis(400));
        let c = l.cpu().unwrap();
        assert!((0.0..=100.0).contains(&c.uso));
        let g = l.grupos(Some(c.uso));
        assert!(g.iter().any(|g| g.memoria > 0));
        let d = l.disco().unwrap();
        assert!(d.livre < d.total);
    }
}
