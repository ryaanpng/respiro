//! O aplicativo: ícone na barra, abertura do painel e o ritmo das leituras.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;

use crate::alivio;
use crate::atualizacao::{self, Nova};
use crate::avisos::{self, Motivo};
use crate::diario::{self, D_MEMORIA, D_WATTS, Diario, minuto_atual};
use crate::inicio;
use crate::janela::Janela;
use crate::leituras::{self, Leitor, Pesos, SISTEMA, medir_caches};
use crate::limpeza;
use crate::painel::*;
use crate::pastas;
use crate::render;
use crate::sensores::{self, Acordado};
use crate::servidores::{self, Servidor};
use crate::simbolos::simbolo;

/// Fechado, só o ícone precisa de dados; aberto, a lista acompanha o que está acontecendo.
const RITMO_FECHADO: f64 = 5.0;
const RITMO_ABERTO: f64 = 2.0;
const VALIDADE_CACHES: f64 = 1800.0;
/// De quanto em quanto tempo a tela de servidores procura de novo.
const RITMO_SERVIDORES: f64 = 6.0;

unsafe extern "C" {
    /// Devolve ao macOS as páginas livres do alocador. Zona nula vale para todas.
    fn malloc_zone_pressure_relief(zona: *mut std::ffi::c_void, meta: usize) -> usize;
}

/// O que a thread de trabalho devolve para a tela.
#[derive(Default)]
struct Retorno {
    /// Lista nova. Ausente quando a que está na tela continua valendo.
    opcoes: Option<Vec<Opcao>>,
    feitos: Vec<(String, u64)>,
    avisos: Vec<String>,
    /// Nome e caminho dos apps que saíram para o modo render começar.
    fechados: Option<Vec<(String, String)>>,
}

impl From<alivio::Resultado> for Retorno {
    fn from(r: alivio::Resultado) -> Self {
        Self { feitos: r.feitos.into_iter().map(|(i, t)| (i.nome, t)).collect(), avisos: r.avisos, ..Self::default() }
    }
}

impl From<limpeza::Resultado> for Retorno {
    fn from(r: limpeza::Resultado) -> Self {
        Self { feitos: r.feitos.into_iter().map(|(n, t)| (n.into(), t)).collect(), avisos: r.avisos, ..Self::default() }
    }
}

impl From<pastas::Resultado> for Retorno {
    fn from(r: pastas::Resultado) -> Self {
        Self { feitos: r.feitos, avisos: r.avisos, ..Self::default() }
    }
}

/// Procura de servidores em andamento e o resultado: a lista e um aviso.
#[derive(Default)]
struct Busca {
    andando: bool,
    pronta: Option<(Vec<Servidor>, Option<String>)>,
}

#[derive(Default)]
struct Varredura {
    andando: bool,
    pronta: Option<(Instant, Vec<(String, u64)>)>,
}

/// Rede por aplicativo: a última foto do nettop e o ritmo entre as duas últimas.
#[derive(Default)]
struct Rede {
    andando: bool,
    foto: Option<(Instant, HashMap<i32, [u64; 2]>)>,
    ritmo: Option<HashMap<i32, f64>>,
}

/// O que os botões do rodapé fazem em cada aba.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Acao {
    Aliviar,
    Liberar,
    Monitor,
    Pastas,
    CopiarEndereco,
    AjustesDeRede,
    Acordado,
    AjustesDeBateria,
}

impl Acao {
    fn da_aba(aba: Aba) -> &'static [Acao] {
        match aba {
            Aba::Ram => &[Acao::Aliviar, Acao::Monitor],
            Aba::Cpu | Aba::Gpu => &[Acao::Monitor],
            Aba::Disco => &[Acao::Liberar, Acao::Pastas],
            Aba::Rede => &[Acao::CopiarEndereco, Acao::AjustesDeRede],
            Aba::Bateria => &[Acao::Acordado, Acao::AjustesDeBateria],
        }
    }

    fn rotulo(self) -> (&'static str, &'static str) {
        match self {
            Acao::Aliviar => (t!("Aliviar RAM"), "wind"),
            Acao::Liberar => (t!("Liberar disco"), "sparkles"),
            Acao::Monitor => (t!("Monitor de Atividade"), "chart.xyaxis.line"),
            Acao::Pastas => (t!("Pastas grandes"), "folder.badge.minus"),
            Acao::CopiarEndereco => (t!("Copiar endereço"), "doc.on.doc"),
            Acao::AjustesDeRede => (t!("Ajustes de Rede"), "gearshape"),
            Acao::Acordado => (t!("Manter acordado"), "cup.and.saucer.fill"),
            Acao::AjustesDeBateria => (t!("Ajustes de Bateria"), "gearshape"),
        }
    }
}

const SEM_AVISOS: &str = "semAvisos";
const JA_PEDIU: &str = "avisosPedidos";

fn preferencia(nome: &str) -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(nome))
}

fn preferir(nome: &str, valor: bool) {
    NSUserDefaults::standardUserDefaults().setBool_forKey(valor, &NSString::from_str(nome));
}

/// Medidores na barra de menus, pelo nome interno. Lista vazia é escolha: só o símbolo.
const NA_BARRA: render::Guardado = render::Guardado("medidoresDaBarra");

fn abas_da_barra() -> Vec<Aba> {
    if !NA_BARRA.existe() {
        return vec![Aba::Ram];
    }
    let nomes = NA_BARRA.ler();
    Aba::TODAS.into_iter().filter(|a| nomes.contains(&format!("{a:?}"))).collect()
}

const SEM_PROCURA: &str = "semProcurarAtualizacao";
const PROCUROU_EM: &str = "procurouAtualizacaoEm";
/// Última versão anunciada num aviso e última que abriu neste Mac.
const VERSAO_AVISADA: &str = "versaoAvisada";
const VERSAO_ABERTA: &str = "versaoAberta";
const UM_DIA: f64 = 86_400.0;

fn anotacao(nome: &str) -> String {
    NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(nome)).map_or_else(String::new, |s| s.to_string())
}

fn anotar(nome: &str, valor: &str) {
    unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(&NSString::from_str(valor)), &NSString::from_str(nome)) };
}

/// Pergunta ao GitHub ou troca do app, feita fora da thread da tela.
enum Resposta {
    Procurou(Result<Option<Nova>, atualizacao::Falha>),
    Instalou(Result<(), atualizacao::Falha>),
}

pub struct Ivars {
    leitor: RefCell<Leitor>,
    painel: Retained<Painel>,
    /// Só existe enquanto o painel está aberto, para a janela não ocupar memória fechada.
    janela: RefCell<Option<Retained<Janela>>>,
    aberto_em: Cell<Option<Instant>>,
    fechado_em: Cell<Option<Instant>>,
    /// Avisa de cliques em outros apps enquanto o painel está aberto.
    vigia: RefCell<Option<Retained<AnyObject>>>,
    item: OnceCell<Retained<NSStatusItem>>,
    relogio: RefCell<Option<Retained<NSTimer>>>,
    animacao: RefCell<Option<Retained<NSTimer>>>,
    na_barra: RefCell<Vec<NaBarra>>,
    varredura: Arc<Mutex<Varredura>>,
    /// Botões do rodapé: esquerda, direita. O papel deles muda conforme a tela.
    rodape: OnceCell<[Retained<NSButton>; 2]>,
    giro: OnceCell<Retained<NSProgressIndicator>>,
    /// Botões transparentes por cima das linhas da lista, e o nome que cada um representa.
    linhas: OnceCell<Vec<Retained<NSButton>>>,
    nomes: RefCell<Vec<String>>,
    /// Processos citados no menu aberto: PID e hora em que nasceu.
    alvos: RefCell<Vec<(i32, u64)>>,
    rede: Arc<Mutex<Rede>>,
    /// Por fora, se já foi pedida; por dentro, a resposta.
    saude: Arc<Mutex<Option<Option<u32>>>>,
    acordado: RefCell<Option<Acordado>>,
    caixas: RefCell<Vec<Retained<NSButton>>>,
    retorno: Arc<Mutex<Option<Retorno>>>,
    espera: RefCell<Option<Retained<NSTimer>>>,
    /// Quando cada app deixou de estar na frente, para não fechar o que acabou de ser usado.
    usados: RefCell<HashMap<i32, Instant>>,
    /// Menu da engrenagem, só enquanto está aberto.
    menu: RefCell<Option<Retained<NSMenu>>>,
    /// Botões do alto: servidores, modo render e ajustes.
    topo: OnceCell<[Retained<NSButton>; 3]>,
    /// Por cima do gráfico: troca entre 5 minutos e 24 horas.
    grafico: OnceCell<Retained<NSButton>>,
    busca: Arc<Mutex<Busca>>,
    buscou_em: Cell<Option<Instant>>,
    /// Servidor que a pessoa mandou encerrar, à espera da vez.
    a_encerrar: RefCell<Option<alivio::Item>>,
    /// Processos medidos a cada minuto, para o histórico.
    pesos: RefCell<Pesos>,
    minuto: Cell<u32>,
    regras: RefCell<avisos::Regras>,
    presos: RefCell<avisos::Presos>,
    render: RefCell<Option<render::Modo>>,
    render_acordado: RefCell<Option<Acordado>>,
    render_visto: Cell<Option<Instant>>,
    /// Quais apps não abriram de volta. Presente quando a reabertura terminou.
    reabertos: Arc<Mutex<Option<Vec<String>>>>,
    espera_do_render: RefCell<Option<Retained<NSTimer>>>,
    /// Versão mais nova que a deste app, quando há.
    nova: RefCell<Option<Nova>>,
    /// Por fora, se há uma pergunta em andamento; por dentro, a resposta.
    resposta: Arc<Mutex<Option<Option<Resposta>>>>,
    /// Foi a pessoa que mandou procurar: responde mesmo que não haja novidade.
    pediu: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject aceita subclasses e esta não implementa Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RespiroApp"]
    #[ivars = Ivars]
    pub struct App;

    unsafe impl NSObjectProtocol for App {}

    unsafe impl NSApplicationDelegate for App {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn abriu(&self, _n: &NSNotification) {
            self.montar();
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn vai_sair(&self, _n: &NSNotification) {
            self.ivars().painel.mudar(|d| d.diario.gravar());
        }

        /// Outro app veio para a frente. Com um app em tela cheia, o macOS dá e tira a vez do
        /// Respiro logo depois de abrir; por isso a carência.
        #[unsafe(method(applicationDidResignActive:))]
        fn perdeu_a_vez(&self, _n: &NSNotification) {
            if self.ivars().aberto_em.get().is_some_and(|t| t.elapsed().as_millis() > 1000) {
                self.fechar_painel();
            }
        }
    }

    impl App {
        #[unsafe(method(alternar:))]
        fn alternar(&self, _quem: Option<&AnyObject>) {
            // Clicar no ícone com o painel aberto já o fecha antes de chegar aqui; não reabrir.
            let agora_mesmo = |t: Instant| t.elapsed().as_millis() < 250;
            if self.ivars().fechado_em.get().is_some_and(agora_mesmo) {
                return;
            }
            if self.aberto() { self.fechar_painel() } else { self.abrir_painel() }
        }

        #[unsafe(method(mudouDeMesa:))]
        fn mudou_de_mesa(&self, _n: &NSNotification) {
            self.fechar_painel();
        }

        #[unsafe(method(fecharPainel:))]
        fn pediu_para_fechar(&self, _quem: Option<&AnyObject>) {
            self.fechar_painel();
        }

        #[unsafe(method(devolverMemoria:))]
        fn devolver_memoria(&self, _t: Option<&AnyObject>) {
            if !self.aberto() {
                unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
            }
        }

        #[unsafe(method(tique:))]
        fn tique(&self, _t: Option<&AnyObject>) {
            self.atualizar();
        }

        #[unsafe(method(quadro:))]
        fn quadro(&self, _t: Option<&AnyObject>) {
            if !self.ivars().painel.animar(false) {
                self.parar_animacao();
            }
        }

        #[unsafe(method(trocarAba:))]
        fn trocar_aba(&self, botao: &NSButton) {
            self.ir_para(Aba::TODAS[(botao.tag().max(0) as usize).min(Aba::TODAS.len() - 1)]);
        }

        #[unsafe(method(botaoEsquerdo:))]
        fn botao_esquerdo(&self, _b: &NSButton) {
            match self.fase() {
                None if self.tela() != Tela::Medidores => self.ir_para(self.ivars().painel.ler(|d| d.aba)),
                None => self.agir(0),
                Some(Fase::Escolha) => self.sair_do_alivio(),
                Some(Fase::Confirmar) => self.mudar_fase(Fase::Escolha),
                Some(Fase::Trabalhando(_)) => {}
            }
        }

        #[unsafe(method(botaoDireito:))]
        fn botao_direito(&self, _b: &NSButton) {
            match self.fase() {
                None if self.tela() == Tela::Render => self.terminar_render(None),
                None => self.agir(1),
                Some(Fase::Escolha) if self.tarefa() == Some(Tarefa::Render) => self.fazer_marcados(),
                Some(Fase::Escolha) if self.ivars().painel.ler(|d| d.alivio.as_ref().is_none_or(|a| !a.tem_escolha())) => self.sair_do_alivio(),
                Some(Fase::Escolha) => self.mudar_fase(Fase::Confirmar),
                Some(Fase::Confirmar) => self.fazer_marcados(),
                Some(Fase::Trabalhando(_)) => {}
            }
        }

        #[unsafe(method(arrumarRodape:))]
        fn rodape_de_volta(&self, _t: Option<&AnyObject>) {
            self.arrumar_rodape();
        }

        #[unsafe(method(abrirLinha:))]
        fn abrir_linha(&self, botao: &NSButton) {
            let n = botao.tag().max(0) as usize;
            let nome = self.ivars().nomes.borrow().get(n).cloned();
            if let Some(nome) = nome {
                let menu = if self.tela() == Tela::Servidores { self.menu_do_servidor(n) } else { self.menu_da_linha(&nome) };
                let q = botao.bounds().size;
                self.mostrar_menu(menu, NSPoint::new(q.width - 160.0, q.height + 4.0), botao);
            }
        }

        #[unsafe(method(abrirApp:))]
        fn abrir_app(&self, i: &NSMenuItem) {
            if let Some(url) = endereco_do_item(i) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(mostrarNoFinder:))]
        fn mostrar_no_finder(&self, i: &NSMenuItem) {
            if let Some(url) = endereco_do_item(i) {
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
            }
        }

        /// O mesmo que ⌘Q: o app pode perguntar o que fazer com o que não foi salvo.
        #[unsafe(method(encerrarApp:))]
        fn encerrar_app(&self, i: &NSMenuItem) {
            let Some(alvo) = endereco_do_item(i).and_then(|u| u.path()) else { return };
            for app in NSWorkspace::sharedWorkspace().runningApplications() {
                if app.bundleURL().and_then(|u| u.path()).is_some_and(|p| p == alvo) {
                    app.terminate();
                }
            }
            self.atualizar_em(1.0);
        }

        #[unsafe(method(encerrarProcesso:))]
        fn encerrar_processo(&self, i: &NSMenuItem) {
            let alvo = self.ivars().alvos.borrow().get(i.tag().max(0) as usize).copied();
            // O PID pode ter passado para outro programa enquanto o menu estava aberto.
            if let Some((pid, nasceu)) = alvo
                && leituras::uso_do_processo(pid).is_some_and(|u| u.ri_proc_start_abstime == nasceu)
            {
                unsafe { libc::kill(pid, libc::SIGTERM) };
                self.atualizar_em(1.0);
            }
        }

        #[unsafe(method(verServidores:))]
        fn ver_servidores(&self, _b: Option<&AnyObject>) {
            if matches!(self.fase(), Some(Fase::Trabalhando(_))) {
                return;
            }
            self.sair_do_alivio();
            self.ivars().painel.mudar(|d| (d.tela, d.servidores) = (Tela::Servidores, Servidores::default()));
            self.arrumar();
            self.procurar_servidores();
        }

        #[unsafe(method(verRender:))]
        fn ver_render(&self, _b: Option<&AnyObject>) {
            if matches!(self.fase(), Some(Fase::Trabalhando(_))) {
                return;
            }
            if self.ivars().render.borrow().is_some() {
                self.sair_do_alivio();
                self.ivars().painel.mudar(|d| d.tela = Tela::Render);
                return self.arrumar();
            }
            self.escolher_para_o_render();
        }

        #[unsafe(method(trocarPeriodo:))]
        fn trocar_periodo(&self, _b: Option<&AnyObject>) {
            self.ivars().painel.mudar(|d| d.dia = !d.dia);
            self.ivars().painel.mirar(None);
        }

        #[unsafe(method(abrirEndereco:))]
        fn abrir_endereco(&self, i: &NSMenuItem) {
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(&format!("http://localhost:{}", i.tag()))) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(copiarServidor:))]
        fn copiar_servidor(&self, i: &NSMenuItem) {
            copiar(&format!("http://localhost:{}", i.tag()));
        }

        #[unsafe(method(encerrarServidor:))]
        fn encerrar_servidor(&self, i: &NSMenuItem) {
            // A lista pode ter mudado com o menu aberto: procura pelo processo, não pela posição.
            let (pid, mut alvo) = (i.tag() as i32, None);
            self.ivars().painel.mudar(|d| {
                let s = d.servidores.lista.iter().flatten().find(|s| s.item.familia[0].pid == pid);
                alvo = s.map(|s| s.item.clone());
                if alvo.is_some() {
                    (d.servidores.saindo, d.servidores.aviso) = (Some(pid), None);
                }
            });
            if alvo.is_some() {
                self.ivars().a_encerrar.replace(alvo);
                self.procurar_servidores();
            }
        }

        #[unsafe(method(conferirServidores:))]
        fn conferir_servidores(&self, t: &NSTimer) {
            let pronta = self.ivars().busca.lock().unwrap().pronta.take();
            let Some((lista, aviso)) = pronta else { return };
            t.invalidate();
            self.ivars().busca.lock().unwrap().andando = false;
            self.ivars().buscou_em.set(Some(Instant::now()));
            let falta = self.ivars().a_encerrar.borrow().is_some();
            self.ivars().painel.mudar(|d| {
                d.servidores.lista = Some(lista);
                if aviso.is_some() {
                    d.servidores.aviso = aviso;
                }
                if !falta {
                    d.servidores.saindo = None;
                }
            });
            self.arrumar_linhas();
            if falta {
                self.procurar_servidores();
            }
        }

        #[unsafe(method(conferirRender:))]
        fn conferir_render(&self, t: &NSTimer) {
            let pronto = self.ivars().reabertos.lock().unwrap().take();
            if let Some(faltaram) = pronto {
                t.invalidate();
                self.ivars().espera_do_render.take();
                self.render_terminou(faltaram);
            }
        }

        #[unsafe(method(alternarAvisos:))]
        fn alternar_avisos(&self, _i: Option<&AnyObject>) {
            if avisos::negado() {
                return abrir_ajustes("com.apple.Notifications-Settings.extension");
            }
            let desligar = !preferencia(SEM_AVISOS);
            preferir(SEM_AVISOS, desligar);
            if !desligar {
                avisos::pedir();
            }
        }

        #[unsafe(method(pedirAvisos:))]
        fn pedir_avisos(&self, _t: Option<&AnyObject>) {
            preferir(JA_PEDIU, true);
            avisos::pedir();
        }

        /// Clique num aviso. O macOS não promete chamar pela thread principal.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicou_no_aviso(&self, _c: &AnyObject, resposta: &AnyObject, fim: &block2::Block<dyn Fn()>) {
            let assunto = avisos::assunto_da_resposta(resposta);
            unsafe {
                let _: () = msg_send![self, performSelectorOnMainThread: sel!(abrirPeloAviso:), withObject: assunto.as_deref(), waitUntilDone: false];
            }
            fim.call(());
        }

        /// Sem isto, o aviso não aparece se o Respiro for o app da frente. 24 é faixa e lista.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn vai_mostrar_aviso(&self, _c: &AnyObject, _aviso: &AnyObject, fim: &block2::Block<dyn Fn(usize)>) {
            fim.call((24,));
        }

        #[unsafe(method(abrirPeloAviso:))]
        fn abrir_pelo_aviso(&self, assunto: Option<&NSString>) {
            let assunto = assunto.map(|a| a.to_string());
            if assunto.as_deref() == Some("versao") && self.ivars().nova.borrow().is_some() {
                return self.oferecer_atualizacao();
            }
            let aba = match assunto.as_deref() {
                Some("disco") => Aba::Disco,
                Some("bateria") => Aba::Bateria,
                Some("preso") => Aba::Cpu,
                _ => Aba::Ram,
            };
            if !self.aberto() {
                self.abrir_painel();
            }
            self.ir_para(aba);
        }

        #[unsafe(method(armazenamento:))]
        fn armazenamento(&self, _i: Option<&AnyObject>) {
            abrir_ajustes("com.apple.settings.Storage");
        }

        #[unsafe(method(mostrarNaBarra:))]
        fn mostrar_na_barra(&self, _i: Option<&AnyObject>) {
            self.abrir_lista_da_barra();
        }

        #[unsafe(method(listarBarra:))]
        fn listar_barra(&self, _t: Option<&AnyObject>) {
            self.escolher_na_barra();
        }

        #[unsafe(method(alternarNaBarra:))]
        fn alternar_na_barra(&self, i: &NSMenuItem) {
            let Some(aba) = Aba::TODAS.get(i.tag() as usize) else { return };
            let mut abas = abas_da_barra();
            match abas.iter().position(|a| a == aba) {
                Some(n) => drop(abas.remove(n)),
                None => abas.push(*aba),
            }
            NA_BARRA.guardar(&abas.iter().map(|a| format!("{a:?}")).collect::<Vec<_>>());
            self.atualizar_barra(true);
            self.abrir_lista_da_barra();
        }

        #[unsafe(method(procurarAtualizacao:))]
        fn pediu_para_procurar(&self, _i: Option<&AnyObject>) {
            self.ivars().pediu.set(true);
            self.procurar_atualizacao();
        }

        #[unsafe(method(alternarProcura:))]
        fn alternar_procura(&self, _i: Option<&AnyObject>) {
            preferir(SEM_PROCURA, !preferencia(SEM_PROCURA));
        }

        #[unsafe(method(oferecerAtualizacao:))]
        fn pediu_para_atualizar(&self, _i: Option<&AnyObject>) {
            self.oferecer_atualizacao();
        }

        #[unsafe(method(conferirAtualizacao:))]
        fn conferir_atualizacao(&self, t: &NSTimer) {
            let pronta = {
                let mut r = self.ivars().resposta.lock().unwrap();
                match r.as_mut() {
                    Some(dentro) if dentro.is_none() => return,
                    _ => r.take().flatten(),
                }
            };
            t.invalidate();
            if let Some(r) = pronta {
                self.receber_atualizacao(r);
            }
        }

        #[unsafe(method(sobre:))]
        fn sobre(&self, _i: Option<&AnyObject>) {
            self.fechar_painel();
            let app = NSApplication::sharedApplication(self.mtm());
            // Sem o número interno, que repetiria a versão entre parênteses.
            let sem_repetir = NSDictionary::<NSString, AnyObject>::from_slices(&[ns_string!("Version")], &[ns_string!("") as &AnyObject]);
            unsafe { app.orderFrontStandardAboutPanelWithOptions(&sem_repetir) };
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }

        #[unsafe(method(alternarAcordado:))]
        fn alternar_acordado(&self, _i: Option<&AnyObject>) {
            self.alternar_vigilia();
        }

        #[unsafe(method(marcar:))]
        fn marcar(&self, b: &NSButton) {
            self.ivars().painel.mudar(|d| {
                if let Some(o) = d.alivio.as_mut().and_then(|a| a.opcoes.get_mut(b.tag() as usize)) {
                    o.marcada = b.state() == NSControlStateValueOn;
                }
            });
            self.arrumar_rodape();
        }

        #[unsafe(method(conferir:))]
        fn conferir(&self, _t: Option<&AnyObject>) {
            let pronto = self.ivars().retorno.lock().unwrap().take();
            if let Some(r) = pronto {
                self.receber(r);
            }
        }

        #[unsafe(method(appSaiuDaFrente:))]
        fn app_saiu_da_frente(&self, n: &NSNotification) {
            let app = n.userInfo().and_then(|u| u.objectForKey(unsafe { NSWorkspaceApplicationKey }));
            if let Some(app) = app.and_then(|a| a.downcast::<NSRunningApplication>().ok()) {
                self.ivars().usados.borrow_mut().insert(app.processIdentifier(), Instant::now());
            }
        }

        #[unsafe(method(ajustes:))]
        fn ajustes(&self, botao: &NSButton) {
            let mtm = self.mtm();
            let menu = NSMenu::new(mtm);
            let nova = self.ivars().nova.borrow().as_ref().map(|n| n.versao.clone());
            if let Some(v) = &nova {
                self.item(&menu, &t!("Atualizar para {}…", v), sel!(oferecerAtualizacao:), Some("arrow.down.circle"));
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            self.item(&menu, &(t!("Mostrar na barra").to_string() + "…"), sel!(mostrarNaBarra:), Some("menubar.rectangle"));
            let i = self.item(&menu, t!("Manter o Mac acordado"), sel!(alternarAcordado:), Some("cup.and.saucer"));
            i.setState(if self.ivars().acordado.borrow().is_some() { NSControlStateValueOn } else { NSControlStateValueOff });
            if inicio::instalado() {
                let i = self.item(&menu, t!("Abrir com o Mac"), sel!(abrirComOMac:), Some("power"));
                i.setState(match inicio::estado() {
                    inicio::Estado::Ligado => NSControlStateValueOn,
                    inicio::Estado::EsperandoAjustes => NSControlStateValueMixed,
                    inicio::Estado::Desligado => NSControlStateValueOff,
                });
            }
            // Com a permissão negada, o clique leva aos Ajustes, onde dá para liberar.
            let i = self.item(&menu, if avisos::negado() { t!("Avisos (liberar nos Ajustes)") } else { t!("Avisos") }, sel!(alternarAvisos:), Some("bell"));
            i.setState(if preferencia(SEM_AVISOS) || avisos::negado() { NSControlStateValueOff } else { NSControlStateValueOn });
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            self.item(&menu, t!("Armazenamento do Mac"), sel!(armazenamento:), Some("internaldrive"));
            self.item(&menu, t!("Abrir Monitor de Atividade"), sel!(monitor:), Some("chart.xyaxis.line"));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            if nova.is_none() {
                self.item(&menu, t!("Procurar atualizações…"), sel!(procurarAtualizacao:), Some("arrow.triangle.2.circlepath"));
            }
            let i = self.item(&menu, t!("Procurar sozinho todo dia"), sel!(alternarProcura:), Some("calendar"));
            i.setState(if preferencia(SEM_PROCURA) { NSControlStateValueOff } else { NSControlStateValueOn });
            self.item(&menu, t!("Sobre o Respiro"), sel!(sobre:), Some("info.circle"));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            self.item(&menu, t!("Sair do Respiro"), sel!(sair:), Some("xmark.circle"));
            self.mostrar_menu(menu, NSPoint::new(0.0, botao.bounds().size.height + 4.0), botao);
        }

        #[unsafe(method(abrirComOMac:))]
        fn abrir_com_o_mac(&self, _i: Option<&AnyObject>) {
            let feito = match inicio::estado() {
                inicio::Estado::EsperandoAjustes => return inicio::abrir_ajustes(),
                e => inicio::definir(e == inicio::Estado::Desligado),
            };
            // Se o macOS recusar ou pedir confirmação, a chave fica nos Ajustes.
            if feito.is_err() || inicio::estado() == inicio::Estado::EsperandoAjustes {
                inicio::abrir_ajustes();
            }
        }

        #[unsafe(method(monitor:))]
        fn monitor(&self, _i: Option<&AnyObject>) {
            abrir_monitor();
        }

        #[unsafe(method(sair:))]
        fn sair(&self, _i: Option<&AnyObject>) {
            // Quem saiu para dar lugar ao render volta antes de o Respiro ir embora.
            if let Some(modo) = self.ivars().render.take() {
                render::reabrir(&modo.fechados);
                render::FECHADOS.esquecer();
            }
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

impl App {
    fn novo(mtm: MainThreadMarker) -> Retained<Self> {
        let este = Self::alloc(mtm).set_ivars(Ivars {
            leitor: RefCell::new(Leitor::novo()),
            painel: Painel::novo(mtm),
            janela: RefCell::default(),
            aberto_em: Cell::new(None),
            fechado_em: Cell::new(None),
            vigia: RefCell::default(),
            item: OnceCell::new(),
            relogio: RefCell::default(),
            animacao: RefCell::default(),
            na_barra: RefCell::default(),
            varredura: Arc::default(),
            rodape: OnceCell::new(),
            giro: OnceCell::new(),
            linhas: OnceCell::new(),
            nomes: RefCell::default(),
            alvos: RefCell::default(),
            rede: Arc::default(),
            saude: Arc::default(),
            acordado: RefCell::default(),
            caixas: RefCell::default(),
            retorno: Arc::default(),
            espera: RefCell::default(),
            usados: RefCell::default(),
            menu: RefCell::default(),
            topo: OnceCell::new(),
            grafico: OnceCell::new(),
            busca: Arc::default(),
            buscou_em: Cell::new(None),
            a_encerrar: RefCell::default(),
            pesos: RefCell::default(),
            minuto: Cell::new(0),
            regras: RefCell::default(),
            presos: RefCell::default(),
            render: RefCell::default(),
            render_acordado: RefCell::default(),
            render_visto: Cell::new(None),
            reabertos: Arc::default(),
            espera_do_render: RefCell::default(),
            nova: RefCell::default(),
            resposta: Arc::default(),
            pediu: Cell::new(false),
        });
        let este: Retained<Self> = unsafe { msg_send![super(este), init] };
        este.montar_botoes();
        este
    }

    fn montar(&self) {
        let mtm = self.mtm();
        let i = self.ivars();

        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        item.setAutosaveName(Some(ns_string!("Respiro")));
        if let Some(b) = item.button(mtm) {
            b.setImagePosition(NSCellImagePosition::ImageOnly);
            unsafe {
                b.setTarget(Some(self));
                b.setAction(Some(sel!(alternar:)));
            }
        }
        i.item.set(item).ok();

        unsafe {
            NSWorkspace::sharedWorkspace().notificationCenter().addObserver_selector_name_object(
                self,
                sel!(mudouDeMesa:),
                Some(NSWorkspaceActiveSpaceDidChangeNotification),
                None,
            );
            NSWorkspace::sharedWorkspace().notificationCenter().addObserver_selector_name_object(
                self,
                sel!(appSaiuDaFrente:),
                Some(NSWorkspaceDidDeactivateApplicationNotification),
                None,
            );
        }

        if let Some(casa) = limpeza::casa() {
            let arquivo = casa.join("Library/Application Support/Respiro/historico.tsv");
            i.painel.mudar(|d| d.diario = Diario::abrir(arquivo));
        }
        // O Respiro saiu no meio de um render, numa atualização por exemplo: continua de onde parou.
        if render::ficou_ligado() {
            let apps = render::FECHADOS.ler();
            self.ligar_render(apps.into_iter().map(|a| (render::nome_do_caminho(&a), a)).collect(), Vec::new());
        }
        if inicio::instalado() && !preferencia(JA_PEDIU) {
            unsafe {
                let _: () = msg_send![self, performSelector: sel!(pedirAvisos:), withObject: None::<&AnyObject>, afterDelay: 2.0f64];
            }
        }
        // Procura versão nova sempre ao abrir; depois, uma vez por dia.
        NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(PROCUROU_EM));
        let antes = anotacao(VERSAO_ABERTA);
        if antes != atualizacao::ATUAL {
            anotar(VERSAO_ABERTA, atualizacao::ATUAL);
            if !antes.is_empty() {
                self.avisar("atualizado", t!("Respiro atualizado"), &t!("Agora na versão {}.", atualizacao::ATUAL));
            }
        }
        self.atualizar();
        self.marcar_ritmo(RITMO_FECHADO);
        if std::env::args().any(|a| a == "--abrir") {
            unsafe {
                let _: () = msg_send![self, performSelector: sel!(alternar:), withObject: None::<&AnyObject>, afterDelay: 0.8f64];
            }
        }
    }

    fn montar_botoes(&self) {
        let mtm = self.mtm();
        let p = &self.ivars().painel;
        let botao = |titulo: &str, acao, tag, area| unsafe {
            let b = NSButton::buttonWithTitle_target_action(&NSString::from_str(titulo), Some(self), Some(acao), mtm);
            b.setTag(tag);
            b.setFrame(area);
            p.addSubview(&b);
            b
        };
        for (n, aba) in Aba::TODAS.into_iter().enumerate() {
            // Transparente: quem desenha o medidor é o painel; o botão cuida do clique.
            let b = botao(aba.nome(), sel!(trocarAba:), n as isize, area_do_cartao(n));
            b.setTransparent(true);
            b.setKeyEquivalent(&NSString::from_str(&(n + 1).to_string()));
            b.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
            b.setToolTip(Some(&NSString::from_str(&format!("{} (⌘{})", aba.nome(), n + 1))));
        }
        let grafico = botao(t!("Trocar entre 5 minutos e 24 horas"), sel!(trocarPeriodo:), 0, Aba::Ram.area_do_grafico());
        grafico.setTransparent(true);
        grafico.setToolTip(Some(&NSString::from_str(t!("Clique para trocar entre 5 minutos e 24 horas"))));
        self.ivars().grafico.set(grafico).ok();
        let linhas = (0..SERVIDORES as isize).map(|n| {
            let b = botao("", sel!(abrirLinha:), n, NSRect::ZERO);
            b.setTransparent(true);
            b.setHidden(true);
            b
        });
        self.ivars().linhas.set(linhas.collect()).ok();
        let meia = (LARGURA - 32.0 - 8.0) / 2.0;
        let esquerda = botao(t!("Aliviar RAM"), sel!(botaoEsquerdo:), 0, ret(16.0, RODAPE_Y, meia, 36.0));
        let direita = botao(t!("Liberar disco"), sel!(botaoDireito:), 1, ret(16.0 + meia + 8.0, RODAPE_Y, meia, 36.0));
        for b in [&esquerda, &direita] {
            b.setBezelStyle(NSBezelStyle::Glass);
            b.setControlSize(NSControlSize::Large);
            // Acompanha o pé do painel quando ele cresce.
            b.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        }
        self.ivars().rodape.set([esquerda, direita]).ok();
        self.arrumar_rodape();

        let giro = NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), ret(LARGURA / 2.0 - 10.0, 300.0, 20.0, 20.0));
        giro.setStyle(NSProgressIndicatorStyle::Spinning);
        giro.setDisplayedWhenStopped(false);
        p.addSubview(&giro);
        self.ivars().giro.set(giro).ok();

        let engrenagem = botao(t!("Ajustes"), sel!(ajustes:), 0, ret(LARGURA - 16.0 - 22.0, 13.0, 24.0, 24.0));
        let servidores = botao(t!("Servidores"), sel!(verServidores:), 0, ret(LARGURA - 16.0 - 78.0, 13.0, 24.0, 24.0));
        let render = botao(t!("Modo render"), sel!(verRender:), 0, ret(LARGURA - 16.0 - 50.0, 13.0, 24.0, 24.0));
        for (b, desenho, tecla, dica) in [
            (&servidores, "server.rack", "7", t!("Servidores abertos (⌘7)")),
            (&render, "film", "8", t!("Modo render (⌘8)")),
            (&engrenagem, "gearshape", ",", t!("Ajustes (⌘,)")),
        ] {
            b.setBordered(false);
            b.setImagePosition(NSCellImagePosition::ImageOnly);
            b.setImage(Some(&simbolo(desenho, 13.0, None)));
            b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            b.setKeyEquivalent(&NSString::from_str(tecla));
            b.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
            b.setToolTip(Some(&NSString::from_str(dica)));
            // Só com imagem, o botão ficaria sem nome no VoiceOver.
            b.setAccessibilityLabel(Some(&b.title()));
        }
        self.ivars().topo.set([servidores, render, engrenagem]).ok();
    }

    // ---------------------------------------------------------- abas e ações

    fn ir_para(&self, aba: Aba) {
        self.sair_do_alivio();
        self.ivars().painel.mudar(|d| (d.aba, d.tela) = (aba, Tela::Medidores));
        self.ivars().painel.mirar(None);
        self.arrumar_topo();
        match aba {
            Aba::Disco => self.varrer_caches(),
            Aba::Rede => self.ler_rede(),
            Aba::Bateria => self.pedir_saude(),
            _ => {}
        }
        self.arrumar_linhas();
        self.arrumar_rodape();
    }

    fn agir(&self, n: usize) {
        let aba = self.ivars().painel.ler(|d| d.aba);
        let Some(acao) = Acao::da_aba(aba).get(n) else { return };
        match acao {
            Acao::Aliviar => self.aliviar(),
            Acao::Liberar => self.liberar_disco(),
            Acao::Monitor => abrir_monitor(),
            Acao::Pastas => self.procurar_pastas(),
            Acao::AjustesDeRede => abrir_ajustes("com.apple.Network-Settings.extension"),
            Acao::AjustesDeBateria => abrir_ajustes("com.apple.Battery-Settings.extension"),
            Acao::Acordado => self.alternar_vigilia(),
            Acao::CopiarEndereco => {
                let Some(ip) = self.ivars().painel.ler(|d| d.detalhes.endereco.clone()) else { return };
                copiar(&ip);
                if let Some([esquerda, _]) = self.ivars().rodape.get() {
                    esquerda.setTitle(&NSString::from_str(t!("Copiado")));
                }
                unsafe {
                    let _: () = msg_send![self, performSelector: sel!(arrumarRodape:), withObject: None::<&AnyObject>, afterDelay: 1.5f64];
                }
            }
        }
    }

    fn alternar_vigilia(&self) {
        let atual = self.ivars().acordado.take();
        // Soltar o antigo já desliga.
        let novo = if atual.is_some() { None } else { Acordado::novo(true) };
        let ligado = novo.is_some();
        self.ivars().acordado.replace(novo);
        self.ivars().painel.mudar(|d| d.acordado = ligado);
        self.arrumar_rodape();
    }

    fn atualizar_em(&self, segundos: f64) {
        unsafe {
            let _: () = msg_send![self, performSelector: sel!(tique:), withObject: None::<&AnyObject>, afterDelay: segundos];
        }
    }

    fn item(&self, menu: &NSMenu, titulo: &str, acao: objc2::runtime::Sel, simbolo: Option<&str>) -> Retained<NSMenuItem> {
        let i = unsafe { menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(titulo), Some(acao), ns_string!("")) };
        unsafe { i.setTarget(Some(self)) };
        if let Some(s) = simbolo {
            i.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(s), None).as_deref());
        }
        i
    }

    /// Fica guardado enquanto está aberto, para fechar junto com o painel.
    fn mostrar_menu(&self, menu: Retained<NSMenu>, onde: NSPoint, em: &NSView) {
        // Com o painel já fechado, o AppKit derruba o programa em vez de ignorar.
        if em.window().is_none() {
            return;
        }
        self.ivars().menu.replace(Some(menu.clone()));
        menu.popUpMenuPositioningItem_atLocation_inView(None, onde, Some(em));
        self.ivars().menu.take();
    }

    /// O que dá para fazer com um aplicativo, um grupo de processos ou uma pasta de cache.
    fn menu_da_linha(&self, nome: &str) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        let caminho = |i: &NSMenuItem, c: &std::path::Path| unsafe {
            i.setRepresentedObject(Some(&NSString::from_str(&c.to_string_lossy())))
        };
        if self.ivars().painel.ler(|d| d.aba) == Aba::Disco {
            if let Some(casa) = limpeza::casa() {
                caminho(&self.item(&menu, t!("Mostrar no Finder"), sel!(mostrarNoFinder:), Some("folder")), &casa.join("Library/Caches").join(nome));
            }
            return menu;
        }
        let Some(g) = self.ivars().painel.ler(|d| d.grupos.iter().find(|g| g.nome == nome).cloned()) else { return menu };
        if let Some(app) = &g.app {
            caminho(&self.item(&menu, t!("Trazer para a frente"), sel!(abrirApp:), Some("macwindow")), app);
            caminho(&self.item(&menu, t!("Mostrar no Finder"), sel!(mostrarNoFinder:), Some("folder")), app);
            // Partes do macOS, como o Finder, não são para fechar.
            if app.starts_with("/System/Library") {
                return menu;
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            caminho(&self.item(&menu, &t!("Encerrar {}", nome), sel!(encerrarApp:), Some("xmark.circle")), app);
            return menu;
        }
        if nome != SISTEMA {
            // Ferramentas de terminal não têm "Encerrar" próprio: mostra cada processo.
            let mut processos: Vec<_> = g.pids.iter().filter_map(|p| Some((*p, leituras::uso_do_processo(*p)?))).collect();
            processos.sort_by_key(|(_, u)| std::cmp::Reverse(u.ri_phys_footprint));
            processos.truncate(8);
            for (n, (pid, u)) in processos.iter().enumerate() {
                let titulo = format!("{}   {}", leituras::apelido(*pid), gb(u.ri_phys_footprint));
                let i = self.item(&menu, &titulo, sel!(encerrarProcesso:), Some("terminal"));
                let sub = NSMenu::new(mtm);
                self.item(&sub, &t!("Encerrar o processo {}", pid), sel!(encerrarProcesso:), Some("xmark.circle")).setTag(n as isize);
                i.setSubmenu(Some(&sub));
            }
            self.ivars().alvos.replace(processos.iter().map(|(p, u)| (*p, u.ri_proc_start_abstime)).collect());
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        self.item(&menu, t!("Abrir Monitor de Atividade"), sel!(monitor:), Some("chart.xyaxis.line"));
        menu
    }

    fn menu_do_servidor(&self, n: usize) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        self.ivars().painel.ler(|d| {
            let Some(s) = d.servidores.lista.iter().flatten().nth(n) else { return };
            if s.web {
                self.item(&menu, t!("Abrir no navegador"), sel!(abrirEndereco:), Some("safari")).setTag(s.porta as isize);
                self.item(&menu, t!("Copiar endereço"), sel!(copiarServidor:), Some("doc.on.doc")).setTag(s.porta as isize);
            }
            if let Some(p) = &s.pasta {
                let i = self.item(&menu, t!("Mostrar a pasta no Finder"), sel!(mostrarNoFinder:), Some("folder"));
                unsafe { i.setRepresentedObject(Some(&NSString::from_str(&p.to_string_lossy()))) };
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            let titulo = t!("Encerrar {}", s.projeto);
            self.item(&menu, &titulo, sel!(encerrarServidor:), Some("xmark.circle")).setTag(s.item.familia[0].pid as isize);
        });
        menu
    }

    /// Procura fora da thread da tela. Se há um servidor para encerrar, faz isso antes.
    fn procurar_servidores(&self) {
        let busca = self.ivars().busca.clone();
        if std::mem::replace(&mut busca.lock().unwrap().andando, true) {
            return;
        }
        let alvo = self.ivars().a_encerrar.take();
        std::thread::spawn(move || {
            let pronta = objc2::rc::autoreleasepool(|_| {
                let r = alvo.map(|i| alivio::fechar(vec![i])).unwrap_or_default();
                (servidores::listar(), r.avisos.into_iter().next())
            });
            busca.lock().unwrap().pronta = Some(pronta);
        });
        self.agendar(0.1, sel!(conferirServidores:));
    }

    // -------------------------------------------------------- modo render

    fn escolher_para_o_render(&self) {
        let fase = Fase::Trabalhando(t!("Vendo os apps abertos…"));
        self.ivars().painel.mudar(|d| (d.tela, d.alivio) = (Tela::Medidores, Some(Alivio::novo(Tarefa::Render, fase))));
        self.trabalhar(|| {
            let antes = render::ESCOLHIDOS.ler();
            let opcao = |i: alivio::Item| Opcao { marcada: i.app.as_ref().is_some_and(|a| antes.contains(a)), ..Opcao::programa(i) };
            Retorno { opcoes: Some(render::candidatos().into_iter().take(12).map(opcao).collect()), ..Retorno::default() }
        });
    }

    fn ligar_render(&self, fechados: Vec<(String, String)>, avisos: Vec<String>) {
        let i = self.ivars();
        let apps: Vec<String> = fechados.iter().map(|f| f.1.clone()).collect();
        render::FECHADOS.guardar(&apps);
        i.render.replace(Some(render::Modo::novo(apps)));
        i.render_acordado.replace(Acordado::novo(false));
        i.render_visto.set(Some(Instant::now()));
        i.painel.mudar(|d| {
            (d.alivio, d.tela) = (None, Tela::Render);
            d.render = Some(EmRender { desde: Instant::now(), comecou: None, agora: None, fechados, avisos, terminando: false });
        });
        self.arrumar();
    }

    /// Chamado a cada leitura; olha de verdade a cada 5 segundos.
    fn olhar_render(&self) {
        let i = self.ivars();
        let cedo = i.render_visto.get().is_some_and(|t| t.elapsed().as_secs_f64() < 4.5);
        if cedo || i.painel.ler(|d| d.render.as_ref().is_none_or(|r| r.terminando)) {
            return;
        }
        i.render_visto.set(Some(Instant::now()));
        let passo = {
            let mut modo = i.render.borrow_mut();
            let Some(modo) = modo.as_mut() else { return };
            let passo = modo.olhar();
            i.painel.mudar(|d| {
                if let Some(r) = d.render.as_mut() {
                    (r.agora, r.comecou) = (modo.agora.clone(), modo.comecou);
                }
            });
            passo
        };
        if passo != render::Passo::Segue {
            self.terminar_render(Some(passo));
        }
    }

    /// Abre os apps de volta. `como` diz se foi sozinho; pelo botão, não há o que avisar.
    fn terminar_render(&self, como: Option<render::Passo>) {
        let i = self.ivars();
        let (apps, duracao) = match i.render.borrow().as_ref() {
            Some(m) => (m.fechados.clone(), m.comecou.map(|t| t.elapsed().as_secs())),
            None => return,
        };
        let mut ja = false;
        i.painel.mudar(|d| ja = d.render.as_mut().is_none_or(|r| std::mem::replace(&mut r.terminando, true)));
        if ja {
            return;
        }
        if let Some(passo) = como {
            let titulo = match (passo, duracao) {
                // Os 2 minutos de silêncio não fazem parte do render.
                (render::Passo::Acabou, Some(s)) => t!("Render pronto em {}", alivio::tempo(s.saturating_sub(120))),
                _ => t!("Modo render desligado").into(),
            };
            let nomes: Vec<String> = apps.iter().map(|a| render::nome_do_caminho(a)).collect();
            let texto = match (duracao, nomes.as_slice()) {
                (None, _) => t!("Nenhum render começou em 30 minutos.").into(),
                (_, []) => t!("O Mac já pode dormir.").into(),
                (_, [um]) => t!("Abrindo {} de volta.", um),
                (_, [varios @ .., ultimo]) => t!("Abrindo de volta {} e {}.", varios.join(", "), ultimo),
            };
            self.avisar("render", &titulo, &texto);
        }
        let reabertos = i.reabertos.clone();
        std::thread::spawn(move || {
            let faltaram = objc2::rc::autoreleasepool(|_| render::reabrir(&apps));
            *reabertos.lock().unwrap() = Some(faltaram);
        });
        i.espera_do_render.replace(Some(self.agendar(0.2, sel!(conferirRender:))));
        self.arrumar_rodape();
    }

    fn render_terminou(&self, faltaram: Vec<String>) {
        let i = self.ivars();
        i.render.take();
        i.render_acordado.take();
        render::FECHADOS.esquecer();
        i.painel.mudar(|d| {
            d.render = None;
            if d.tela == Tela::Render {
                d.tela = Tela::Medidores;
            }
        });
        if !faltaram.is_empty() {
            self.avisar("render", t!("Um app não abriu de volta"), &t!("Abra você mesmo: {}.", faltaram.join(", ")));
        }
        self.arrumar();
    }

    // --------------------------------------------------- barra e atualização

    /// Espera o menu que acabou de fechar sair de cena.
    fn abrir_lista_da_barra(&self) {
        unsafe {
            let _: () = msg_send![self, performSelector: sel!(listarBarra:), withObject: None::<&AnyObject>, afterDelay: 0.0f64];
        }
    }

    /// Dá para marcar vários: cada escolha fecha o menu, como todo menu do macOS, e ele volta no
    /// mesmo lugar até a pessoa clicar fora ou apertar Esc.
    fn escolher_na_barra(&self) {
        let Some([_, _, engrenagem]) = self.ivars().topo.get() else { return };
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(&NSString::from_str(t!("Mostrar na barra")), mtm));
        let abas = abas_da_barra();
        for aba in Aba::TODAS {
            let i = self.item(&menu, aba.nome(), sel!(alternarNaBarra:), Some(aba.simbolo()));
            i.setTag(aba as isize);
            i.setState(if abas.contains(&aba) { NSControlStateValueOn } else { NSControlStateValueOff });
            // O macOS 27 esconde os ícones dos menus; aqui eles são os mesmos que vão para a barra.
            if i.respondsToSelector(sel!(setPreferredImageVisibility:)) {
                let _: () = unsafe { msg_send![&*i, setPreferredImageVisibility: 1isize] };
            }
        }
        self.mostrar_menu(menu, NSPoint::new(0.0, engrenagem.bounds().size.height + 4.0), engrenagem);
    }

    fn procurar_todo_dia(&self) {
        if !inicio::instalado() || preferencia(SEM_PROCURA) {
            return;
        }
        let ultima = NSUserDefaults::standardUserDefaults().doubleForKey(&NSString::from_str(PROCUROU_EM));
        let agora = NSDate::now().timeIntervalSince1970();
        // Uma data no futuro é relógio que foi acertado depois; procura também.
        if !(0.0..UM_DIA).contains(&(agora - ultima)) {
            self.procurar_atualizacao();
        }
    }

    fn procurar_atualizacao(&self) {
        self.em_segundo_plano(|| Resposta::Procurou(atualizacao::procurar()));
    }

    fn em_segundo_plano(&self, tarefa: impl FnOnce() -> Resposta + Send + 'static) {
        let r = self.ivars().resposta.clone();
        if r.lock().unwrap().is_some() {
            return;
        }
        *r.lock().unwrap() = Some(None);
        std::thread::spawn(move || {
            let feito = tarefa();
            *r.lock().unwrap() = Some(Some(feito));
        });
        drop(self.agendar(0.3, sel!(conferirAtualizacao:)));
    }

    fn receber_atualizacao(&self, r: Resposta) {
        let i = self.ivars();
        match r {
            Resposta::Procurou(achado) => {
                let pediu = i.pediu.replace(false);
                // Deu errado, por exemplo sem internet: tenta de novo daqui a uma hora.
                let quando = NSDate::now().timeIntervalSince1970() - if achado.is_ok() { 0.0 } else { UM_DIA - 3600.0 };
                NSUserDefaults::standardUserDefaults().setDouble_forKey(quando, &NSString::from_str(PROCUROU_EM));
                match achado {
                    Ok(nova) => {
                        i.nova.replace(nova.clone());
                        self.arrumar_topo();
                        match nova {
                            // Teste da troca completa, sem ninguém para clicar.
                            #[cfg(feature = "oficina")]
                            Some(n) if std::env::var("RESPIRO_SEM_PERGUNTAR").is_ok() => {
                                self.em_segundo_plano(move || Resposta::Instalou(atualizacao::instalar(&n)));
                            }
                            Some(_) if pediu => self.oferecer_atualizacao(),
                            Some(n) if anotacao(VERSAO_AVISADA) != n.versao => {
                                anotar(VERSAO_AVISADA, &n.versao);
                                self.avisar("versao", &t!("Respiro {} disponível", n.versao), t!("Clique para ver e atualizar."));
                            }
                            None if pediu => {
                                self.perguntar(t!("O Respiro está atualizado"), &t!("A versão {} é a mais nova.", atualizacao::ATUAL), &[t!("Fechar")]);
                            }
                            _ => {}
                        }
                    }
                    Err(motivo) if pediu => drop(self.perguntar(t!("Não deu para procurar atualizações"), motivo, &[t!("Fechar")])),
                    Err(_) => {}
                }
            }
            Resposta::Instalou(Ok(())) => {
                atualizacao::abrir_de_novo();
                // Num render em andamento, o Respiro novo continua de onde este parou.
                NSApplication::sharedApplication(self.mtm()).terminate(None);
            }
            Resposta::Instalou(Err(motivo)) => {
                #[cfg(feature = "oficina")]
                if std::env::var("RESPIRO_SEM_PERGUNTAR").is_ok() {
                    return eprintln!("não atualizou: {motivo}");
                }
                if self.perguntar(t!("Não deu para atualizar"), motivo, &[t!("Baixar pela página"), t!("Fechar")]) == 0 {
                    self.abrir_pagina();
                }
            }
        }
    }

    fn oferecer_atualizacao(&self) {
        let Some(nova) = self.ivars().nova.borrow().clone() else { return };
        let texto = t!("Você tem a {} e já saiu a {}. O Respiro baixa, confere a assinatura e abre de novo sozinho.", atualizacao::ATUAL, nova.versao);
        match self.perguntar(t!("Há uma versão nova do Respiro"), &texto, &[t!("Atualizar agora"), t!("Depois"), t!("Ver novidades")]) {
            0 => self.em_segundo_plano(move || Resposta::Instalou(atualizacao::instalar(&nova))),
            2 => self.abrir_pagina(),
            _ => {}
        }
    }

    fn abrir_pagina(&self) {
        let pagina = self.ivars().nova.borrow().as_ref().map_or_else(|| atualizacao::PAGINA.into(), |n| n.pagina.clone());
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(&pagina)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    /// Janela de pergunta do macOS. Devolve o número do botão escolhido.
    fn perguntar(&self, titulo: &str, texto: &str, botoes: &[&str]) -> isize {
        self.fechar_painel();
        let janela = NSAlert::new(self.mtm());
        janela.setMessageText(&NSString::from_str(titulo));
        janela.setInformativeText(&NSString::from_str(texto));
        for b in botoes {
            janela.addButtonWithTitle(&NSString::from_str(b));
        }
        #[allow(deprecated)]
        NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
        janela.runModal() - NSAlertFirstButtonReturn
    }

    // -------------------------------------------------- histórico e avisos

    /// A cada minuto: guarda um ponto do dia, com quem mais pesou, e vê se há algo preso.
    fn anotar_minuto(&self) {
        let i = self.ivars();
        let agora = minuto_atual();
        let antes = i.minuto.replace(agora);
        if antes == agora {
            return;
        }
        self.procurar_todo_dia();
        let pesos = i.pesos.borrow_mut().medir();
        // Na primeira vez ainda não há com o que comparar.
        if antes == 0 {
            return;
        }
        let nucleos = std::thread::available_parallelism().map_or(1, |n| n.get());
        let donos = diario::maiores(&pesos, nucleos);
        i.painel.mudar(|d| {
            let ultimos: Vec<&Ponto> = d.historico.iter().filter(|p| p.quando.elapsed().as_secs() < 60).collect();
            let n = ultimos.len().max(1) as f64;
            let media = std::array::from_fn(|s| (ultimos.iter().map(|p| p.uso[s]).sum::<f64>() / n) as f32);
            let pressao = d.memoria.pressao as u8;
            if !ultimos.is_empty() {
                d.diario.anotar(agora, media, pressao, donos);
            }
        });

        let da_frente = NSWorkspace::sharedWorkspace().frontmostApplication().map_or(0, |a| a.processIdentifier());
        let no_talo: Vec<(i32, u64)> = pesos
            .iter()
            .filter(|p| p.nucleos >= 0.9 && p.pid != da_frente && i.render.borrow().is_none() && pode_travar(p.pid))
            .map(|p| (p.pid, p.nasceu))
            .collect();
        for (pid, _) in i.presos.borrow_mut().passo(&no_talo) {
            let nome = leituras::identificar(pid).map_or(t!("Um processo").into(), |q| q.nome);
            let texto = t!("Ocupa um núcleo inteiro há 10 minutos. Se não for de propósito, encerre pelo Respiro.");
            self.avisar("preso", &t!("{} não larga o processador", nome), texto);
        }
    }

    fn conferir_avisos(&self) {
        let i = self.ivars();
        let estado = i.painel.ler(|d| avisos::Estado {
            pressao: d.memoria.pressao as u8,
            livre: d.disco.livre,
            carga: d.movimento.bateria.as_ref().filter(|b| !b.na_tomada).map(|b| b.carga),
        });
        let motivos = i.regras.borrow_mut().conferir(Instant::now(), &estado);
        for m in motivos {
            let dono = |qual| i.painel.ler(|d| d.diario.minutos.back().and_then(|m| d.diario.dono(m, qual)).map(|(n, v)| (n.to_string(), v)));
            let (assunto, titulo, texto) = match m {
                Motivo::Memoria => {
                    let quem = dono(D_MEMORIA).map_or(String::new(), |(n, v)| t!("{} usa {}.", n, gb(v as u64)) + " ");
                    ("memoria", t!("Memória no limite").into(), quem + t!("Clique para aliviar."))
                }
                Motivo::Disco => {
                    ("disco", t!("Só {} livres no disco", gb_disco(estado.livre)), t!("Clique para ver o que dá para limpar.").into())
                }
                Motivo::Bateria => {
                    let quem = dono(D_WATTS).map_or(t!("Hora de ligar na tomada.").into(), |(n, _)| t!("Quem mais gasta agora: {}.", n));
                    ("bateria", t!("Bateria em {}%", estado.carga.unwrap_or(0.0).round()), quem)
                }
            };
            self.avisar(assunto, &titulo, &texto);
        }
    }

    fn avisar(&self, assunto: &str, titulo: &str, texto: &str) {
        if !preferencia(SEM_AVISOS) {
            avisos::mandar(self, assunto, titulo, texto);
        }
    }

    fn arrumar_topo(&self) {
        let Some(botoes) = self.ivars().topo.get() else { return };
        let (tela, render, escolhendo) =
            self.ivars().painel.ler(|d| (d.tela, d.render.is_some(), d.alivio.as_ref().is_some_and(|a| a.tarefa == Tarefa::Render)));
        let aqui = [tela == Tela::Servidores, tela == Tela::Render || escolhendo, false];
        let aceso = [false, render, self.ivars().nova.borrow().is_some()];
        for (n, b) in botoes.iter().enumerate() {
            let cor = match (aqui[n], aceso[n]) {
                (_, true) => NSColor::systemGreenColor(),
                (true, _) => NSColor::labelColor(),
                _ => NSColor::secondaryLabelColor(),
            };
            b.setContentTintColor(Some(&cor));
        }
    }

    /// Põe um botão sobre cada linha da lista, com o nome para o VoiceOver.
    fn arrumar_linhas(&self) {
        if let Some(b) = self.ivars().grafico.get() {
            let (area, visivel) = self.ivars().painel.ler(|d| (d.aba.area_do_grafico(), d.medindo()));
            b.setFrame(area);
            b.setHidden(!visivel);
        }
        let Some(botoes) = self.ivars().linhas.get() else { return };
        let linhas = self.ivars().painel.ler(|d| d.linhas_clicaveis());
        for (n, b) in botoes.iter().enumerate() {
            b.setHidden(n >= linhas.len());
            if let Some((area, nome)) = linhas.get(n) {
                b.setFrame(*area);
                b.setTitle(&NSString::from_str(nome));
            }
        }
        self.ivars().nomes.replace(linhas.into_iter().map(|l| l.1).collect());
    }

    // -------------------------------------------------------------- alívio

    fn fase(&self) -> Option<Fase> {
        self.ivars().painel.ler(|d| d.alivio.as_ref().map(|a| a.fase))
    }

    fn tarefa(&self) -> Option<Tarefa> {
        self.ivars().painel.ler(|d| d.alivio.as_ref().map(|a| a.tarefa))
    }

    fn tela(&self) -> Tela {
        self.ivars().painel.ler(|d| d.tela)
    }

    fn mudar_fase(&self, fase: Fase) {
        self.ivars().painel.mudar(|d| {
            if let Some(a) = d.alivio.as_mut() {
                a.fase = fase;
            }
        });
        self.arrumar();
    }

    /// Um clique: procura, fecha só o que ninguém usa e mostra o que mais daria para aliviar.
    fn aliviar(&self) {
        let recentes = self
            .ivars()
            .usados
            .borrow()
            .iter()
            .filter(|(_, t)| t.elapsed().as_secs() < 600)
            .map(|(pid, _)| *pid)
            .collect();
        let fase = Fase::Trabalhando(t!("Procurando o que está parado…"));
        self.ivars().painel.mudar(|d| d.alivio = Some(Alivio::novo(Tarefa::Ram, fase)));
        self.trabalhar(move || {
            let plano = alivio::planejar(&recentes);
            let opcoes = plano.escolhas.into_iter().take(12).map(Opcao::programa).collect();
            Retorno { opcoes: Some(opcoes), ..alivio::fechar(plano.livres).into() }
        });
    }

    /// Só mede e mostra. Apagar depende da escolha e da confirmação.
    fn liberar_disco(&self) {
        let fase = Fase::Trabalhando(t!("Medindo o que dá para limpar…"));
        self.ivars().painel.mudar(|d| d.alivio = Some(Alivio::novo(Tarefa::Caches, fase)));
        self.trabalhar(|| {
            let itens = limpeza::casa().map(|c| limpeza::planejar(&c)).unwrap_or_default();
            Retorno { opcoes: Some(itens.into_iter().map(Opcao::cache).collect()), ..Retorno::default() }
        });
    }

    /// Também só mede e mostra; nada vem marcado.
    fn procurar_pastas(&self) {
        let fase = Fase::Trabalhando(t!("Medindo projetos e Downloads, uns segundos…"));
        self.ivars().painel.mudar(|d| d.alivio = Some(Alivio::novo(Tarefa::Pastas, fase)));
        self.trabalhar(|| {
            let Some(casa) = limpeza::casa() else { return Retorno::default() };
            let r = pastas::procurar(&casa);
            Retorno { opcoes: Some(r.itens.into_iter().map(Opcao::pasta).collect()), avisos: r.avisos, ..Retorno::default() }
        });
    }

    fn fazer_marcados(&self) {
        let (mut programas, mut caches, mut grandes) = (Vec::new(), Vec::new(), Vec::new());
        let tarefa = self.tarefa();
        if tarefa == Some(Tarefa::Render) {
            self.lembrar_escolha();
        }
        self.ivars().painel.mudar(|d| {
            if let Some(a) = d.alivio.as_mut() {
                let (sim, nao) = std::mem::take(&mut a.opcoes).into_iter().partition(|o| o.marcada);
                a.opcoes = nao;
                let sim: Vec<Opcao> = sim;
                for o in sim {
                    match o.coisa {
                        Coisa::Programa(i) => programas.push(i),
                        Coisa::Cache(i) => caches.push(i),
                        Coisa::Pasta(i) => grandes.push(i),
                    }
                }
                a.avisos.clear();
                a.fase = Fase::Trabalhando(match a.tarefa {
                    Tarefa::Ram => t!("Fechando e medindo o que saiu…"),
                    Tarefa::Caches => t!("Apagando e medindo o que voltou…"),
                    Tarefa::Pastas => t!("Mandando para a Lixeira…"),
                    Tarefa::Render => t!("Fechando os apps escolhidos…"),
                });
            }
        });
        self.trabalhar(move || match (tarefa, limpeza::casa()) {
            (Some(Tarefa::Caches), Some(casa)) => limpeza::apagar(&casa, caches).into(),
            (Some(Tarefa::Pastas), Some(casa)) => pastas::para_a_lixeira(&casa, grandes, pastas::lixeira_do_mac).into(),
            (Some(Tarefa::Render), _) => {
                let r = alivio::fechar(programas);
                let fechados = r.feitos.into_iter().filter_map(|(i, _)| Some((i.nome, i.app?))).collect();
                Retorno { fechados: Some(fechados), avisos: r.avisos, ..Retorno::default() }
            }
            _ => alivio::fechar(programas).into(),
        });
    }

    /// Guarda os marcados para a próxima vez, sem esquecer os que hoje nem estavam abertos.
    fn lembrar_escolha(&self) {
        let mut lista = render::ESCOLHIDOS.ler();
        self.ivars().painel.ler(|d| {
            for o in d.alivio.iter().flat_map(|a| &a.opcoes) {
                if let Coisa::Programa(alivio::Item { app: Some(app), .. }) = &o.coisa {
                    lista.retain(|a| a != app);
                    if o.marcada {
                        lista.push(app.clone());
                    }
                }
            }
        });
        render::ESCOLHIDOS.guardar(&lista);
    }

    /// Fora da thread principal, para o painel seguir vivo durante a espera.
    fn trabalhar(&self, tarefa: impl FnOnce() -> Retorno + Send + 'static) {
        let retorno = self.ivars().retorno.clone();
        std::thread::spawn(move || {
            let r = objc2::rc::autoreleasepool(|_| tarefa());
            *retorno.lock().unwrap() = Some(r);
        });
        self.ivars().espera.replace(Some(self.agendar(0.15, sel!(conferir:))));
        self.arrumar();
    }

    fn receber(&self, r: Retorno) {
        if let Some(t) = self.ivars().espera.take() {
            t.invalidate();
        }
        if let Some(fechados) = r.fechados {
            return self.ligar_render(fechados, r.avisos);
        }
        let mexeu_no_disco = !r.feitos.is_empty() && self.tarefa() == Some(Tarefa::Caches);
        if mexeu_no_disco {
            // A lista "Maiores caches" ficou velha.
            self.ivars().varredura.lock().unwrap().pronta = None;
            if self.ivars().painel.ler(|d| d.aba) == Aba::Disco {
                self.varrer_caches();
            }
        }
        self.ivars().painel.mudar(|d| {
            if let Some(a) = d.alivio.as_mut() {
                a.liberado += r.feitos.iter().map(|f| f.1).sum::<u64>();
                a.feitos.splice(0..0, r.feitos);
                a.avisos = r.avisos;
                if let Some(o) = r.opcoes {
                    a.opcoes = o;
                }
                a.fase = Fase::Escolha;
            }
        });
        self.arrumar();
        if self.aberto() {
            self.atualizar();
        }
    }

    /// Volta aos medidores. No meio de um fechamento, espera terminar.
    fn sair_do_alivio(&self) {
        if matches!(self.fase(), Some(Fase::Trabalhando(_))) {
            return;
        }
        self.ivars().painel.mudar(|d| d.alivio = None);
        self.arrumar();
    }

    /// Ajusta o que é nativo à tela atual: altura, caixas de marcar, rodapé e indicador.
    fn arrumar(&self) {
        let i = self.ivars();
        let (altura, linhas) = i.painel.ler(|d| match &d.alivio {
            Some(a) if a.fase == Fase::Escolha => {
                let linha = |(n, area): (usize, NSRect)| {
                    let o = &a.opcoes[n];
                    (n, area, format!("{}, {}, {}", o.nome(), o.detalhe(), o.valor()), o.marcada)
                };
                (a.altura(), a.areas().into_iter().map(linha).collect::<Vec<_>>())
            }
            _ => (ALTURA, Vec::new()),
        });
        i.caixas.borrow_mut().drain(..).for_each(|b| b.removeFromSuperview());
        for (n, area, nome, marcada) in linhas {
            let b = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::from_str(&nome), Some(self), Some(sel!(marcar:)), self.mtm()) };
            b.setFrame(area);
            b.setTag(n as isize);
            b.setState(if marcada { NSControlStateValueOn } else { NSControlStateValueOff });
            b.setTransparent(true);
            b.setToolTip(i.painel.ler(|d| d.alivio.as_ref()?.opcoes.get(n)?.caminho()).map(|c| NSString::from_str(&c)).as_deref());
            i.painel.addSubview(&b);
            i.caixas.borrow_mut().push(b);
        }
        if let Some(j) = i.janela.borrow().as_ref() {
            j.ajustar(altura);
        } else {
            i.painel.setFrameSize(NSSize::new(LARGURA, altura));
        }
        if let Some(g) = i.giro.get() {
            unsafe {
                if matches!(self.fase(), Some(Fase::Trabalhando(_))) { g.startAnimation(None) } else { g.stopAnimation(None) }
            }
        }
        self.arrumar_topo();
        self.arrumar_linhas();
        self.arrumar_rodape();
    }

    fn arrumar_rodape(&self) {
        let Some([esquerda, direita]) = self.ivars().rodape.get() else { return };
        let (marcados, soma, vazio, tarefa) = self.ivars().painel.ler(|d| {
            d.alivio.as_ref().map_or((0, String::new(), true, Tarefa::Ram), |a| {
                let (n, soma) = a.marcado();
                // Só a Lixeira marcada: não há tamanho para prometer.
                let soma = if soma > 0 { format!(" {}", a.texto(soma)) } else { String::new() };
                (n, soma, !a.tem_escolha(), a.tarefa)
            })
        });
        let verde = Painel::verde_do_botao();
        let pintar = |b: &NSButton, titulo: &str, desenho: Option<&str>, ligado: bool, principal: bool| {
            let imagem = desenho.map(|s| simbolo(s, 13.0, None));
            b.setImage(imagem.as_deref());
            b.setImageHugsTitle(true);
            b.setImagePosition(if imagem.is_some() { NSCellImagePosition::ImageLeading } else { NSCellImagePosition::NoImage });
            b.setTitle(&NSString::from_str(titulo));
            b.setEnabled(ligado);
            b.setBezelColor((principal && ligado).then_some(&verde));
        };
        let trabalhando = matches!(self.fase(), Some(Fase::Trabalhando(_)));
        let mut sozinho = false;
        let tela = self.tela();
        if self.fase().is_none() && tela != Tela::Medidores {
            pintar(esquerda, t!("Voltar"), None, true, false);
            sozinho = tela == Tela::Servidores;
            let (parado, apps) = self.ivars().painel.ler(|d| d.render.as_ref().map_or((false, false), |r| (!r.terminando, !r.fechados.is_empty())));
            pintar(direita, if apps { t!("Terminar e reabrir") } else { t!("Terminar") }, None, parado, true);
        } else if self.fase().is_none() || trabalhando {
            let (aba, acordado) = self.ivars().painel.ler(|d| (d.aba, d.acordado));
            let acoes = Acao::da_aba(aba);
            sozinho = acoes.len() == 1;
            for (b, acao) in [esquerda, direita].into_iter().zip(acoes) {
                let (titulo, desenho) = acao.rotulo();
                let aceso = *acao == Acao::Acordado && acordado;
                let verde = aceso || matches!(acao, Acao::Aliviar | Acao::Liberar);
                pintar(b, if aceso { t!("Acordado") } else { titulo }, Some(desenho), !trabalhando, verde);
            }
        } else {
            // Textos e se o da direita aceita clique; ele é sempre o principal.
            let (e, d, ligado) = match self.fase() {
                Some(Fase::Confirmar) => {
                    let sim = match tarefa {
                        Tarefa::Caches => t!("Apagar agora"),
                        Tarefa::Pastas => t!("Mover para a Lixeira"),
                        Tarefa::Ram | Tarefa::Render => t!("Fechar agora"),
                    };
                    (t!("Cancelar"), sim.to_string(), true)
                }
                _ if tarefa == Tarefa::Render => (t!("Voltar"), if marcados == 0 { t!("Só segurar acordado").into() } else { t!("Fechar {} e começar", marcados) }, true),
                _ if vazio => (t!("Voltar"), t!("Pronto").into(), true),
                _ if marcados == 0 => (t!("Voltar"), t!("Escolha acima").into(), false),
                _ if tarefa == Tarefa::Caches => (t!("Voltar"), t!("Limpar{}", soma), true),
                _ if tarefa == Tarefa::Pastas => (t!("Voltar"), t!("Mover{}", soma), true),
                _ => (t!("Voltar"), t!("Fechar até{}", soma), true),
            };
            pintar(esquerda, e, None, true, false);
            pintar(direita, &d, None, ligado, true);
        }
        // Com uma ação só, o botão ocupa a largura toda.
        direita.setHidden(sozinho);
        self.dividir_rodape();
    }

    /// Divide o rodapé ao meio, ou dá ao botão da direita o que o texto dele pedir.
    fn dividir_rodape(&self) {
        let Some([esquerda, direita]) = self.ivars().rodape.get() else { return };
        let (util, vao) = (LARGURA - 32.0, 8.0);
        let d = if direita.isHidden() { -vao } else { ((util - vao) / 2.0).max(direita.intrinsicContentSize().width + 8.0) };
        let (mut a, mut b) = (esquerda.frame(), direita.frame());
        a.size.width = util - vao - d;
        b.size.width = d.max(0.0);
        b.origin.x = LARGURA - 16.0 - d;
        esquerda.setFrame(a);
        direita.setFrame(b);
    }

    fn marcar_ritmo(&self, segundos: f64) {
        let novo = self.agendar(segundos, sel!(tique:));
        // A folga deixa o macOS juntar este despertar com outros e gastar menos bateria.
        novo.setTolerance(segundos * 0.2);
        if let Some(antigo) = self.ivars().relogio.replace(Some(novo)) {
            antigo.invalidate();
        }
    }

    fn agendar(&self, segundos: f64, acao: objc2::runtime::Sel) -> Retained<NSTimer> {
        unsafe {
            let t = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(segundos, self, acao, None, true);
            // Modo comum: continua andando com um menu aberto.
            NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
            t
        }
    }

    fn aberto(&self) -> bool {
        self.ivars().janela.borrow().is_some()
    }

    fn fechar_painel(&self) {
        let i = self.ivars();
        // Tira antes de fechar: o que vem abaixo pode chamar esta função de novo.
        let Some(janela) = i.janela.take() else { return };
        i.fechado_em.set(Some(Instant::now()));
        // Sem isto, o menu continua aberto sem aparecer, e o macOS mantém a barra de menus
        // à mostra em qualquer tela cheia, esperando ele fechar.
        if let Some(m) = i.menu.borrow().as_ref() {
            m.cancelTrackingWithoutAnimation();
        }
        self.parar_de_vigiar();
        self.parar_animacao();
        janela.close();
        i.painel.esconder();
        self.sair_do_alivio();
        i.painel.mudar(|d| (d.tela, d.servidores) = (Tela::Medidores, Servidores::default()));
        i.leitor.borrow_mut().recomecar_lista();
        self.marcar_ritmo(RITMO_FECHADO);
        // Fechado pelo ícone, o Respiro seguiria como app ativo; devolve a vez ao anterior.
        let este = NSApplication::sharedApplication(self.mtm());
        if este.isActive() {
            este.hide(None);
        }
        // O pedido pode ter vindo da própria janela; ela só some no fim deste evento.
        let _ = Retained::autorelease_ptr(janela);
        unsafe {
            let _: () = msg_send![self, performSelector: sel!(devolverMemoria:), withObject: None::<&AnyObject>, afterDelay: 0.5f64];
        }
    }

    /// Fecha o painel ao clicar fora. Não dá para confiar na perda de foco: com outro app em
    /// tela cheia, o macOS dá e tira o foco do Respiro logo depois de abrir.
    fn vigiar_cliques(&self) {
        self.parar_de_vigiar();
        let este = objc2::rc::Weak::new(self);
        let bloco = block2::RcBlock::new(move |_e: std::ptr::NonNull<NSEvent>| {
            if let Some(app) = este.load() {
                app.fechar_painel();
            }
        });
        let cliques = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        self.ivars().vigia.replace(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(cliques, &bloco));
    }

    fn parar_de_vigiar(&self) {
        if let Some(v) = self.ivars().vigia.take() {
            unsafe { NSEvent::removeMonitor(&v) };
        }
    }

    fn abrir_painel(&self) {
        let i = self.ivars();
        let Some(botao) = i.item.get().and_then(|it| it.button(self.mtm())) else { return };
        let Some(barra) = botao.window() else { return };
        let Some(tela) = barra.screen().or_else(|| NSScreen::mainScreen(self.mtm())) else { return };
        i.leitor.borrow_mut().recomecar_lista();
        i.painel.mudar(|d| d.ritmo_pronto = false);
        self.ler_tudo();
        self.atualizar_barra(true);
        i.painel.mostrar();

        #[allow(deprecated)]
        NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
        // Um alívio pode ter terminado com o painel fechado; abre já no tamanho do resultado.
        let altura = i.painel.ler(|d| d.alivio.as_ref().map_or(ALTURA, |a| a.altura()));
        let icone = barra.convertRectToScreen(botao.convertRect_toView(botao.bounds(), None));
        let janela = Janela::nova(self.mtm(), &i.painel, altura, icone, tela.visibleFrame());
        i.aberto_em.set(Some(Instant::now()));
        i.janela.replace(Some(janela.clone()));
        janela.makeKeyAndOrderFront(None);
        self.vigiar_cliques();
        self.animar();
        self.marcar_ritmo(RITMO_ABERTO);
        // Com o modo render ligado, é isso que a pessoa quer ver ao abrir.
        if i.painel.ler(|d| d.render.is_some() && d.alivio.is_none()) {
            i.painel.mudar(|d| d.tela = Tela::Render);
            self.arrumar();
        } else {
            self.ir_para(i.painel.ler(|d| d.aba));
        }
        // Segunda amostra logo em seguida, para a lista de CPU e GPU não demorar.
        unsafe {
            let _: () = msg_send![self, performSelector: sel!(tique:), withObject: None::<&AnyObject>, afterDelay: 0.7f64];
        }
    }

    fn animar(&self) {
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            self.ivars().painel.animar(true);
        } else if self.ivars().animacao.borrow().is_none() {
            let t = self.agendar(1.0 / 60.0, sel!(quadro:));
            self.ivars().animacao.replace(Some(t));
        }
    }

    fn parar_animacao(&self) {
        if let Some(t) = self.ivars().animacao.take() {
            t.invalidate();
        }
    }

    fn atualizar(&self) {
        let aberto = self.aberto();
        if aberto {
            self.ler_tudo();
            self.animar();
        } else {
            self.ler_basico();
        }
        self.atualizar_barra(aberto);
        self.anotar_minuto();
        self.conferir_avisos();
        self.olhar_render();
    }

    /// Só os totais: barato o bastante para rodar o dia todo.
    fn ler_basico(&self) {
        let i = self.ivars();
        let mut l = i.leitor.borrow_mut();
        let (memoria, cpu, gpu, disco) = (l.memoria(), l.cpu(), l.gpu(), l.disco());
        let movimento = l.movimento(&memoria.clone().unwrap_or_default());
        i.painel.mudar(|d| {
            if let Some(m) = memoria {
                d.memoria = m;
            }
            // Duas leituras coladas podem não ter diferença; nesse caso vale a anterior.
            d.cpu = cpu.or(d.cpu.take());
            d.gpu = gpu;
            d.nucleos_eficientes = l.nucleos_eficientes;
            d.disco = disco.unwrap_or_default();
            d.movimento = movimento;
            let [ram, cpu, gpu] = [Aba::Ram, Aba::Cpu, Aba::Gpu].map(|a| d.uso(a).unwrap_or(0.0));
            let m = &d.movimento;
            let uso = [ram, cpu, gpu, m.disco[0], m.disco[1], m.rede[0], m.rede[1], m.watts.unwrap_or(0.0)];
            if d.cpu.is_some() {
                d.historico.push_back(Ponto { quando: Instant::now(), uso });
            }
            while d.historico.front().is_some_and(|p| p.quando.elapsed().as_secs_f64() > JANELA_HISTORICO + 10.0) {
                d.historico.pop_front();
            }
        });
    }

    fn ler_tudo(&self) {
        self.ler_basico();
        let i = self.ivars();
        let uso = i.painel.ler(|d| d.cpu.as_ref().map(|c| c.uso));
        let mut l = i.leitor.borrow_mut();
        let primeira = l.lista_vazia();
        let (mut grupos, detalhes) = (l.grupos(uso), l.detalhes());
        let rede_pronta = {
            let rede = i.rede.lock().unwrap();
            for g in grupos.iter_mut() {
                g.rede = rede.ritmo.iter().flat_map(|r| g.pids.iter().filter_map(|p| r.get(p))).sum();
            }
            rede.ritmo.is_some()
        };
        let saude = i.saude.lock().unwrap().flatten();
        let caches = i.varredura.lock().unwrap().pronta.as_ref().map(|p| p.1.clone());
        i.painel.mudar(|d| {
            d.grupos = grupos;
            d.ritmo_pronto = !primeira;
            d.detalhes = detalhes;
            d.rede_pronta = rede_pronta;
            d.saude = saude;
            d.caches = caches;
        });
        drop(l);
        if i.painel.ler(|d| d.aba) == Aba::Rede {
            self.ler_rede();
        }
        let faz_tempo = i.buscou_em.get().is_none_or(|t| t.elapsed().as_secs_f64() >= RITMO_SERVIDORES);
        if self.tela() == Tela::Servidores && faz_tempo {
            self.procurar_servidores();
        }
        self.arrumar_linhas();
    }

    /// Pede uma foto nova ao nettop, fora da thread da tela. O resultado entra na próxima leitura.
    fn ler_rede(&self) {
        let rede = self.ivars().rede.clone();
        if std::mem::replace(&mut rede.lock().unwrap().andando, true) {
            return;
        }
        std::thread::spawn(move || {
            let tirar = || {
                let foto = sensores::trafego_por_processo();
                (Instant::now(), foto)
            };
            // Uma foto velha daria a média de minutos, não o ritmo de agora: começa por outra.
            let antes = rede.lock().unwrap().foto.take().filter(|(t, _)| t.elapsed().as_secs_f64() < 12.0);
            let antes = antes.unwrap_or_else(|| {
                let foto = tirar();
                std::thread::sleep(std::time::Duration::from_millis(500));
                foto
            });
            let foto = tirar();
            let s = foto.0.duration_since(antes.0).as_secs_f64();
            let mut r = rede.lock().unwrap();
            r.ritmo = Some(sensores::ritmo_por_processo(&antes.1, &foto.1, s));
            r.foto = Some(foto);
            r.andando = false;
        });
    }

    fn pedir_saude(&self) {
        let saude = self.ivars().saude.clone();
        if saude.lock().unwrap().is_some() {
            return;
        }
        *saude.lock().unwrap() = Some(None);
        std::thread::spawn(move || *saude.lock().unwrap() = Some(sensores::saude_da_bateria()));
    }

    fn varrer_caches(&self) {
        let v = self.ivars().varredura.clone();
        {
            let mut v = v.lock().unwrap();
            let recente = v.pronta.as_ref().is_some_and(|p| p.0.elapsed().as_secs_f64() < VALIDADE_CACHES);
            if v.andando || recente {
                return;
            }
            v.andando = true;
        }
        std::thread::spawn(move || {
            // Cede a vez ao que estiver em uso, mas sem o freio de disco da prioridade de fundo.
            unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
            let caches = medir_caches();
            let mut v = v.lock().unwrap();
            v.pronta = Some((Instant::now(), caches));
            v.andando = false;
        });
    }

    /// Trocar a imagem faz o macOS redesenhar a barra de todas as mesas. Com o painel fechado,
    /// 1 ponto de variação não compensa esse custo.
    fn atualizar_barra(&self, exato: bool) {
        let i = self.ivars();
        let abas = abas_da_barra();
        let medidores = i.painel.ler(|d| d.na_barra(&abas));
        let antes = i.na_barra.borrow();
        let igual = antes.len() == medidores.len() && antes.iter().zip(&medidores).all(|(a, m)| if exato { a == m } else { !m.mudou(a) });
        drop(antes);
        if igual {
            return;
        }
        i.na_barra.replace(medidores.clone());
        if let Some(b) = i.item.get().and_then(|it| it.button(self.mtm())) {
            b.setToolTip(Some(&NSString::from_str(&descrever(&medidores))));
            b.setImage(Some(&icone_da_barra(medidores)));
        }
    }
}

fn abrir_monitor() {
    let mesa = NSWorkspace::sharedWorkspace();
    if let Some(url) = mesa.URLForApplicationWithBundleIdentifier(ns_string!("com.apple.ActivityMonitor")) {
        mesa.openURL(&url);
    }
}

fn abrir_ajustes(tela: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(&format!("x-apple.systempreferences:{tela}"))) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn copiar(texto: &str) {
    let area = NSPasteboard::generalPasteboard();
    area.clearContents();
    area.setString_forType(&NSString::from_str(texto), unsafe { NSPasteboardTypeString });
}

/// Aplicativo ou servidor de prévia. Um script que a pessoa rodou no terminal está trabalhando,
/// não travado, e um editor de vídeo pode estar exportando.
fn pode_travar(pid: i32) -> bool {
    let (Some(quem), Some(caminho)) = (leituras::identificar(pid), leituras::caminho(pid)) else { return false };
    let args = leituras::argumentos(pid);
    let conhecido = quem.app.is_some() || alivio::nome_do_servidor(&args).is_some();
    conhecido && render::conhecido(&caminho, &args).is_none()
}

fn endereco_do_item(i: &NSMenuItem) -> Option<Retained<NSURL>> {
    let caminho = i.representedObject()?.downcast::<NSString>().ok()?;
    Some(NSURL::fileURLWithPath(&caminho))
}

pub fn rodar() {
    let mtm = MainThreadMarker::new().expect("o app começa na thread principal");
    let nsapp = NSApplication::sharedApplication(mtm);
    nsapp.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let app = App::novo(mtm);
    nsapp.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    nsapp.run();
}

/// `respiro --avisos`: diz se o macOS liberou os avisos e manda um de teste.
pub fn testar_aviso() {
    let mtm = MainThreadMarker::new().expect("o app começa na thread principal");
    let app = App::novo(mtm);
    avisos::consultar(|estado| println!("Avisos {estado}."));
    std::thread::sleep(std::time::Duration::from_secs(1));
    avisos::mandar(&app, "teste", t!("Os avisos do Respiro funcionam"), t!("Este é só um teste."));
    std::thread::sleep(std::time::Duration::from_secs(2));
}

#[cfg(feature = "oficina")]
#[path = "fotos.rs"]
pub mod fotos;
