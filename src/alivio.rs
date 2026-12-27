//! Alívio de RAM: descobre o que está parado, fecha com educação e conta o que saiu de verdade.
//! Só usa pedidos que o programa pode recusar (SIGTERM ou "Encerrar" do macOS), nunca força.

use std::collections::{HashMap, HashSet};
use std::mem::{size_of, zeroed};
use std::process::Command;
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSJSONReadingOptions, NSJSONSerialization, NSNumber, NSString};

use crate::leituras::{argumentos, caminho, pids, uso_do_processo};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(opcoes: u32, relativa: u32) -> *mut AnyObject;
}
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMCopyAssertionsByProcess(saida: *mut *mut AnyObject) -> i32;
}

const HORA: u64 = 3600;
/// Navegadores que voltam com as abas quando abertos com --restore-last-session.
const NAVEGADORES: [&str; 5] = ["com.brave.Browser", "com.google.Chrome", "com.microsoft.edgemac", "com.vivaldi.Vivaldi", "org.chromium.Chromium"];
const EGO: &str = "com.citrolabs.ego.lite";

/// Modo de teste (`--apenas texto`): só enxerga processos com esse texto e ignora a idade mínima.
pub static FILTRO: OnceLock<String> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Servidor,
    App,
    Ego,
    Navegador,
    Sessao,
    /// App que o modo render fecha agora e reabre no fim.
    Render,
}

/// Um processo com a hora em que nasceu: PID sozinho pode ser reaproveitado por outro programa.
#[derive(Clone, Copy, Debug)]
pub struct Alvo {
    pub pid: i32,
    nasceu: u64,
    memoria: u64,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub tipo: Tipo,
    pub nome: String,
    pub detalhe: String,
    pub memoria: u64,
    /// Caminho do app, para quem precisa ser aberto de novo.
    pub app: Option<String>,
    /// O principal vem primeiro; depois, os filhos dele.
    pub familia: Vec<Alvo>,
}

#[derive(Default, Debug)]
pub struct Plano {
    /// Pode fechar sem perguntar: ninguém está usando.
    pub livres: Vec<Item>,
    /// Alivia mais, mas a escolha é da pessoa.
    pub escolhas: Vec<Item>,
}

#[derive(Default)]
pub struct Resultado {
    pub feitos: Vec<(Item, u64)>,
    pub avisos: Vec<String>,
}

// -------------------------------------------------------------- processos

pub struct Processo {
    pub pai: i32,
    pub nasceu: u64,
    pub idade: u64,
    pub memoria: u64,
    pub cpu: u64,
    pub caminho: String,
}

pub type Tabela = HashMap<i32, Processo>;

fn agora() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Só processos desta conta: os do sistema nem entram na lista de candidatos.
pub fn tabela() -> Tabela {
    let eu = unsafe { libc::getuid() };
    let agora = agora();
    let ler = |pid: i32| {
        let mut i: libc::proc_bsdinfo = unsafe { zeroed() };
        let tam = size_of::<libc::proc_bsdinfo>() as i32;
        let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut i).cast(), tam) };
        if n != tam || i.pbi_uid != eu {
            return None;
        }
        let u = uso_do_processo(pid)?;
        Some((pid, Processo {
            pai: i.pbi_ppid as i32,
            nasceu: u.ri_proc_start_abstime,
            idade: agora.saturating_sub(i.pbi_start_tvsec),
            memoria: u.ri_phys_footprint,
            cpu: u.ri_user_time + u.ri_system_time,
            caminho: caminho(pid)?,
        }))
    };
    pids().into_iter().filter_map(ler).collect()
}

pub fn familia(t: &Tabela, raiz: i32) -> Vec<Alvo> {
    let mut lista = vec![raiz];
    let mut i = 0;
    while i < lista.len() {
        let pai = lista[i];
        lista.extend(t.iter().filter(|(p, x)| x.pai == pai && **p != pai).map(|(p, _)| *p));
        i += 1;
    }
    lista
        .into_iter()
        .filter_map(|pid| t.get(&pid).map(|x| Alvo { pid, nasceu: x.nasceu, memoria: x.memoria }))
        .collect()
}

fn vivo(a: &Alvo) -> bool {
    uso_do_processo(a.pid).is_some_and(|u| u.ri_proc_start_abstime == a.nasceu)
}

pub fn novo(tipo: Tipo, nome: String, detalhe: String, familia: Vec<Alvo>) -> Item {
    Item { tipo, nome, detalhe, memoria: familia.iter().map(|a| a.memoria).sum(), app: None, familia }
}

pub fn arquivo(caminho: &str) -> &str {
    caminho.rsplit('/').next().unwrap_or(caminho)
}

pub fn passa(texto: &str) -> bool {
    FILTRO.get().is_none_or(|f| texto.contains(f.as_str()))
}

fn idade_minima(segundos: u64) -> u64 {
    if FILTRO.get().is_some() { 0 } else { segundos }
}

pub fn tempo(segundos: u64) -> String {
    match segundos / HORA {
        0 => format!("{} min", (segundos / 60).max(1)),
        1 => t!("1 hora").into(),
        h @ 2..48 => t!("{} horas", h),
        h => t!("{} dias", h / 24),
    }
}

// -------------------------------------------------------------- planejar

/// `recentes` são os apps usados há pouco, que ficam de fora.
pub fn planejar(recentes: &HashSet<i32>) -> Plano {
    let antes = tabela();
    let inicio = Instant::now();
    sleep(Duration::from_millis(700));
    let t = tabela();
    // Parte de um núcleo usada no intervalo; o relógio do kernel vem em unidades de 1/24 µs.
    let ns = inicio.elapsed().as_nanos() as f64;
    let cpu = |pid: i32| match (antes.get(&pid), t.get(&pid)) {
        (Some(a), Some(d)) => d.cpu.saturating_sub(a.cpu) as f64 * 125.0 / 3.0 / ns,
        _ => 1.0,
    };

    let mut plano = Plano::default();
    servidores(&t, &mut plano);
    apps(&t, cpu, recentes, &mut plano);
    sessoes(&t, &mut plano);
    let maior_antes = |a: &Item, b: &Item| b.memoria.cmp(&a.memoria);
    plano.livres.sort_by(maior_antes);
    plano.escolhas.sort_by(|a, b| (a.tipo == Tipo::Sessao).cmp(&(b.tipo == Tipo::Sessao)).then(maior_antes(a, b)));
    plano
}

// Servidores de prévia ------------------------------------------------------

pub fn nome_do_servidor(args: &str) -> Option<&'static str> {
    [
        ("hyperframes preview", "HyperFrames"),
        ("remotion studio", "Remotion"),
        ("storybook", "Storybook"),
        ("next dev", "Next.js"),
        ("next-server", "Next.js"),
        ("astro dev", "Astro"),
        ("nuxt", "Nuxt"),
        ("webpack", "Webpack"),
        ("live-server", "Live Server"),
        ("http.server", t!("Servidor Python")),
        ("vite", "Vite"),
    ]
    .into_iter()
    .find(|(marca, _)| args.contains(marca))
    .map(|(_, nome)| nome)
}

/// Porta que cada processo atende e se há alguém ligado nela agora.
pub fn portas(lsof: &str) -> HashMap<i32, (u16, bool)> {
    let mut mapa: HashMap<i32, (u16, bool)> = HashMap::new();
    let mut ligadas = HashSet::new();
    let (mut pid, mut nome) = (0, "");
    for l in lsof.lines() {
        match l.split_at_checked(1) {
            Some(("p", n)) => pid = n.parse().unwrap_or(0),
            Some(("n", n)) => nome = n,
            Some(("T", "ST=LISTEN")) => {
                if let Some(p) = nome.rsplit(':').next().and_then(|p| p.parse().ok()) {
                    mapa.entry(pid).or_insert((p, false));
                }
            }
            Some(("T", "ST=ESTABLISHED")) => {
                let local = nome.split("->").next().and_then(|n| n.rsplit(':').next()?.parse::<u16>().ok());
                ligadas.extend(local.map(|p| (pid, p)));
            }
            _ => {}
        }
    }
    for (pid, (porta, ligada)) in &mut mapa {
        *ligada = ligadas.contains(&(*pid, *porta));
    }
    mapa
}

/// Sobe até a origem: se só há ferramentas de linha de comando no caminho, ninguém é dono dele.
fn orfao(t: &Tabela, mut pid: i32) -> bool {
    while let Some(p) = t.get(&pid) {
        let nome = arquivo(&p.caminho);
        let ferramenta = matches!(nome, "node" | "bun" | "deno" | "npm" | "zsh" | "bash" | "sh" | "Python") || nome.starts_with("python");
        if !ferramenta {
            return false;
        }
        if p.pai <= 1 {
            return true;
        }
        pid = p.pai;
    }
    false
}

fn servidores(t: &Tabela, plano: &mut Plano) {
    let uid = unsafe { libc::getuid() }.to_string();
    let Ok(saida) = Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-a", "-u", &uid, "-FpnT"]).output() else {
        return;
    };
    for (pid, (porta, ligada)) in portas(&String::from_utf8_lossy(&saida.stdout)) {
        let Some(p) = t.get(&pid) else { continue };
        let args = argumentos(pid);
        let (Some(nome), true) = (nome_do_servidor(&args), passa(&args)) else { continue };
        if ligada || p.idade < idade_minima(6 * HORA) {
            continue;
        }
        let item = novo(Tipo::Servidor, t!("{}, porta {}", nome, porta), tempo(p.idade), familia(t, pid));
        // Com um terminal aberto por trás, alguém ligou de propósito: vira escolha.
        if orfao(t, pid) { plano.livres.push(item) } else { plano.escolhas.push(item) }
    }
}

// Aplicativos ----------------------------------------------------------------

/// Apps que trabalham sem janela: conversa, música, correio, agenda.
fn trabalha_sem_janela(id: &str, categoria: &str) -> bool {
    let id = id.to_lowercase();
    ["social-networking", "music"].iter().any(|c| categoria.ends_with(c))
        || ["finder", "mail", "ical", "messages", "mobilesms", "facetime", "reminders", "music", "podcasts", "telegram", "whatsapp",
            "discord", "slack", "spotify", "teams", "zoom", "signal", "docker", "obs", "download", "torrent", "backup", "vpn",
            "terminal", "iterm", "warp", "superlogical"]
            .iter()
            .any(|p| id.contains(p))
}

fn numero(d: &NSDictionary, chave: &str) -> Option<f64> {
    Some(d.objectForKey(&NSString::from_str(chave))?.downcast::<NSNumber>().ok()?.as_f64())
}

/// Quem tem alguma janela de tamanho útil, em qualquer mesa, mesmo minimizada.
fn donos_de_janela() -> Option<HashSet<i32>> {
    let lista = unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(0, 0)) }?.downcast::<NSArray>().ok()?;
    let dono = |j: Retained<AnyObject>| {
        let j = j.downcast::<NSDictionary>().ok()?;
        let q = j.objectForKey(&NSString::from_str("kCGWindowBounds"))?.downcast::<NSDictionary>().ok()?;
        let util = numero(&j, "kCGWindowLayer")? == 0.0 && numero(&q, "Width")? > 120.0 && numero(&q, "Height")? > 90.0;
        util.then_some(numero(&j, "kCGWindowOwnerPID")? as i32)
    };
    Some(lista.iter().filter_map(dono).collect())
}

/// Quem pediu para o Mac não dormir: tocando, gravando, baixando ou processando.
fn ocupados() -> Option<HashSet<i32>> {
    let mut saida = std::ptr::null_mut();
    if unsafe { IOPMCopyAssertionsByProcess(&mut saida) } != 0 {
        return None;
    }
    let mapa = unsafe { Retained::from_raw(saida) }?.downcast::<NSDictionary>().ok()?;
    Some(mapa.allKeys().iter().filter_map(|k| k.downcast::<NSNumber>().ok()).map(|n| n.as_i32()).collect())
}

fn apps(t: &Tabela, cpu: impl Fn(i32) -> f64, recentes: &HashSet<i32>, plano: &mut Plano) {
    // Sem conseguir ler janelas ou trabalho em andamento, não arrisca fechar nenhum app.
    let (Some(janelas), Some(ocupados)) = (donos_de_janela(), ocupados()) else { return };
    for app in NSWorkspace::sharedWorkspace().runningApplications().iter() {
        let pid = app.processIdentifier();
        let (Some(p), Some(id)) = (t.get(&pid), app.bundleIdentifier()) else { continue };
        let (id, nome) = (id.to_string(), app.localizedName().map_or(String::new(), |n| n.to_string()));
        if !passa(&id) || app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        match id.as_str() {
            id if e_navegador(id) => {
                let Some(app) = app.bundleURL().and_then(|u| u.path()) else { continue };
                let item = novo(Tipo::Navegador, t!("{}, fechar e reabrir", nome), String::new(), familia(t, pid));
                plano.escolhas.push(Item { app: Some(app.to_string()), ..item });
            }
            EGO => plano.escolhas.push(novo(Tipo::Ego, nome, tempo(p.idade), familia(t, pid))),
            _ => {
                let em_uso = app.isActive() || recentes.contains(&pid) || p.idade < idade_minima(600);
                let categoria = categoria(&app);
                if !em_uso
                    && !janelas.contains(&pid)
                    && !ocupados.contains(&pid)
                    && cpu(pid) < 0.01
                    && !trabalha_sem_janela(&id, &categoria)
                {
                    plano.livres.push(novo(Tipo::App, nome, t!("sem janela").into(), familia(t, pid)));
                }
            }
        }
    }
}

fn categoria(app: &NSRunningApplication) -> String {
    let ler = || {
        let info = objc2_foundation::NSBundle::bundleWithURL(&*app.bundleURL()?)?.infoDictionary()?;
        Some(info.objectForKey(&NSString::from_str("LSApplicationCategoryType"))?.downcast::<NSString>().ok()?.to_string())
    };
    ler().unwrap_or_default()
}

// Sessões do Claude -----------------------------------------------------------

struct Registro {
    nome: String,
    estado: String,
    parada: u64,
}

/// O Claude Code mantém um registro por sessão aberta, com nome e estado.
fn registro(pid: i32) -> Option<Registro> {
    let casa = std::env::var("HOME").ok()?;
    let texto = std::fs::read(format!("{casa}/.claude/sessions/{pid}.json")).ok()?;
    let d = NSJSONSerialization::JSONObjectWithData_options_error(&NSData::with_bytes(&texto), NSJSONReadingOptions(0))
        .ok()?
        .downcast::<NSDictionary>()
        .ok()?;
    let texto = |c: &str| Some(d.objectForKey(&NSString::from_str(c))?.downcast::<NSString>().ok()?.to_string());
    let mudou = ["statusUpdatedAt", "updatedAt", "promptedAt"].iter().filter_map(|c| numero(&d, c)).fold(0.0, f64::max);
    Some(Registro {
        nome: texto("name").unwrap_or_else(|| t!("Sessão sem nome").into()),
        estado: texto("status")?,
        parada: agora().saturating_sub((mudou / 1000.0) as u64),
    })
}

/// Parada de verdade: avisou que está livre, faz horas, e não deixou comando rodando.
fn sessao_parada(r: &Registro, filhos: &[&str], minimo: u64) -> bool {
    r.estado == "idle" && r.parada >= minimo && !filhos.iter().any(|f| matches!(*f, "zsh" | "bash" | "sh" | "caffeinate"))
}

fn sessoes(t: &Tabela, plano: &mut Plano) {
    for (pid, p) in t {
        if !(p.caminho.contains("/claude/versions/") || arquivo(&p.caminho) == "claude") {
            continue;
        }
        let Some(r) = registro(*pid) else { continue };
        let filhos: Vec<&str> = t.values().filter(|f| f.pai == *pid).map(|f| arquivo(&f.caminho)).collect();
        if passa(&r.nome) && sessao_parada(&r, &filhos, idade_minima(6 * HORA)) {
            plano.escolhas.push(novo(Tipo::Sessao, r.nome, tempo(r.parada), familia(t, *pid)));
        }
    }
}

// ---------------------------------------------------------------- fechar

pub fn fechar(itens: Vec<Item>) -> Resultado {
    let mut r = Resultado::default();
    if itens.is_empty() {
        return r;
    }
    let mut esperando = Vec::new();
    for item in itens {
        let principal = item.familia[0];
        if !vivo(&principal) {
            continue; // Já saiu sozinho.
        }
        // A sessão pode ter voltado a trabalhar enquanto a lista estava na tela.
        if item.tipo == Tipo::Sessao && registro(principal.pid).is_none_or(|x| x.estado != "idle") {
            r.avisos.push(t!("{} voltou a trabalhar e ficou aberta.", item.nome));
            continue;
        }
        let pedido = match item.tipo {
            Tipo::Servidor | Tipo::Sessao => unsafe { libc::kill(principal.pid, libc::SIGTERM) == 0 },
            _ => NSRunningApplication::runningApplicationWithProcessIdentifier(principal.pid).is_some_and(|a| a.terminate()),
        };
        if pedido { esperando.push(item) } else { r.avisos.push(t!("{} não aceitou o pedido.", item.nome)) }
    }

    let inicio = Instant::now();
    let limite = |i: &Item| Duration::from_secs(if matches!(i.tipo, Tipo::Navegador | Tipo::Render) { 25 } else { 8 });
    while esperando.iter().any(|i| vivo(&i.familia[0]) && inicio.elapsed() < limite(i)) {
        sleep(Duration::from_millis(150));
    }
    // Filhos costumam sair junto; quem sobrou recebe o mesmo pedido.
    sleep(Duration::from_millis(400));
    for item in esperando.iter().filter(|i| matches!(i.tipo, Tipo::Servidor | Tipo::Sessao) && !vivo(&i.familia[0])) {
        for a in item.familia[1..].iter().filter(|a| vivo(a)) {
            unsafe { libc::kill(a.pid, libc::SIGTERM) };
        }
    }
    sleep(Duration::from_millis(600));

    for item in esperando {
        if vivo(&item.familia[0]) {
            r.avisos.push(t!("{} segue aberto; veja se ele pergunta algo.", item.nome));
            continue;
        }
        let mut livre: u64 = item.familia.iter().filter(|a| !vivo(a)).map(|a| a.memoria).sum();
        if let (Tipo::Navegador, Some(app)) = (item.tipo, &item.app) {
            match reabrir(app) {
                Some(voltou) => livre = livre.saturating_sub(voltou),
                None => r.avisos.push(t!("O {} não reabriu. Abra e use Histórico, Restaurar.", crate::render::nome_do_caminho(app))),
            }
        }
        r.feitos.push((item, livre));
    }
    r
}

/// Abre o navegador de volta e devolve quanto ele voltou a ocupar.
fn reabrir(app: &str) -> Option<u64> {
    abrir(app, true).then(|| {
        sleep(Duration::from_secs(8));
        memoria_do_app(app)
    })
}

fn memoria_do_app(app: &str) -> u64 {
    tabela().values().filter(|p| p.caminho.starts_with(app)).map(|p| p.memoria).sum()
}

/// Abre um app sem trazê-lo para a frente. Com `abas`, um navegador volta com as da última vez;
/// a opção é obrigatória: sem ela, isso depende da configuração do navegador.
pub fn abrir(app: &str, abas: bool) -> bool {
    // Logo depois de sair, o macOS pode recusar a abertura; por isso confere e repete.
    for _ in 0..4 {
        let _ = Command::new("/usr/bin/open")
            .args(["-g", "-a", app])
            .args(if abas { &["--args", "--restore-last-session"][..] } else { &[] })
            // O app aberto herdaria o modo econômico de memória que é só do Respiro (Info.plist).
            .env_remove("MallocSpaceEfficient")
            .status();
        for _ in 0..8 {
            sleep(Duration::from_millis(500));
            if memoria_do_app(app) > 0 {
                return true;
            }
        }
    }
    false
}

/// No modo de teste, um app falso faz o papel do navegador.
fn e_navegador(id: &str) -> bool {
    if FILTRO.get().is_some() { id == "teste.respiro-navegador" } else { NAVEGADORES.contains(&id) }
}

/// Vale para o caminho do app: diz se ele volta com as abas.
pub fn navegador(app: &str) -> bool {
    let nome = crate::render::nome_do_caminho(app);
    ["Brave", "Chrome", "Edge", "ego lite", "Vivaldi", "Chromium"].iter().any(|n| nome.contains(n))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_portas_e_conexoes() {
        let m = portas("p10\nf3\nn127.0.0.1:3002\nTST=LISTEN\np11\nf4\nn*:3000\nTST=LISTEN\nf5\nn127.0.0.1:3000->127.0.0.1:50111\nTST=ESTABLISHED\n");
        assert_eq!(m[&10], (3002, false));
        assert_eq!(m[&11], (3000, true));
        // Ligação de saída não conta como alguém usando o servidor.
        assert_eq!(portas("p9\nn*:80\nTST=LISTEN\nn10.0.0.1:5123->1.1.1.1:80\nTST=ESTABLISHED\n")[&9], (80, false));
    }

    #[test]
    fn sessao_so_conta_como_parada_sem_trabalho() {
        let r = |estado: &str, horas: u64| Registro { nome: String::new(), estado: estado.into(), parada: horas * HORA };
        assert!(sessao_parada(&r("idle", 45), &["node"], 6 * HORA));
        assert!(!sessao_parada(&r("busy", 45), &["node"], 6 * HORA));
        assert!(!sessao_parada(&r("idle", 1), &["node"], 6 * HORA));
        assert!(!sessao_parada(&r("idle", 45), &["node", "zsh"], 6 * HORA));
        assert!(!sessao_parada(&r("idle", 45), &["caffeinate"], 6 * HORA));
    }

    #[test]
    fn servidor_com_dono_nao_e_esquecido() {
        let p = |pai, caminho: &str| Processo { pai, nasceu: 1, idade: 0, memoria: 10, cpu: 0, caminho: caminho.into() };
        let t: Tabela = [
            (5, p(1, "/opt/homebrew/bin/node")),
            (6, p(5, "/opt/homebrew/bin/node")),
            (7, p(8, "/opt/homebrew/bin/node")),
            (8, p(9, "/bin/zsh")),
            (9, p(1, "/Applications/Ghostty.app/Contents/MacOS/ghostty")),
        ]
        .into();
        assert!(orfao(&t, 6));
        assert!(!orfao(&t, 7));
        assert_eq!(familia(&t, 5).iter().map(|a| a.pid).collect::<Vec<_>>(), [5, 6]);
    }

    #[test]
    fn nao_fecha_conversa_nem_musica() {
        assert!(trabalha_sem_janela("ru.keepcoder.Telegram", ""));
        assert!(trabalha_sem_janela("me.paolino.fastsapp", "public.app-category.social-networking"));
        assert!(trabalha_sem_janela("com.apple.finder", ""));
        assert!(!trabalha_sem_janela("com.apple.Preview", "public.app-category.productivity"));
    }

    #[test]
    fn tempo_em_portugues() {
        assert_eq!(tempo(30), "1 min");
        assert_eq!(tempo(HORA), "1 hora");
        assert_eq!(tempo(47 * HORA), "47 horas");
        assert_eq!(tempo(240 * HORA), "10 dias");
    }
}
