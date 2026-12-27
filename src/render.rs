//! Modo render: fecha os apps pesados que a pessoa escolheu, segura o Mac acordado, percebe
//! quando o render termina e abre tudo de volta.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};
use objc2_foundation::{NSArray, NSString, NSUserDefaults};

use crate::alivio::{self, Item, Tipo, arquivo};
use crate::leituras::{Peso, Pesos, apelido, argumentos, caminho, pai};
use crate::servidores::interessa;

/// Sem trabalho por este tempo, o render acabou.
const SILENCIO: Duration = Duration::from_secs(120);
/// Se nada começar neste tempo, o modo se desliga sozinho para não gastar bateria.
const DESISTE: Duration = Duration::from_secs(30 * 60);
/// Olhadas seguidas (uma a cada 5 s) para um programa desconhecido contar como render.
const SEGUIDAS: u32 = 6;

pub struct Modo {
    desde: Instant,
    /// Quando o trabalho começou e quando foi visto pela última vez.
    pub comecou: Option<Instant>,
    visto: Option<Instant>,
    seguidas: u32,
    /// O que está rodando agora.
    pub agora: Option<String>,
    /// Caminhos dos apps para abrir no fim.
    pub fechados: Vec<String>,
    pesos: Pesos,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Passo {
    Segue,
    Acabou,
    Desistiu,
}

impl Modo {
    pub fn novo(fechados: Vec<String>) -> Self {
        let mut pesos = Pesos::default();
        pesos.medir();
        Self { desde: Instant::now(), comecou: None, visto: None, seguidas: 0, agora: None, fechados, pesos }
    }

    pub fn olhar(&mut self) -> Passo {
        let achado = self.pesos.medir().iter().filter_map(trabalho).max_by_key(|t| t.0);
        self.passo(Instant::now(), achado)
    }

    /// `achado` traz se é um render conhecido e o nome dele.
    fn passo(&mut self, agora: Instant, achado: Option<(bool, String)>) -> Passo {
        let Some((conhecido, nome)) = achado else {
            (self.seguidas, self.agora) = (0, None);
            return match self.visto {
                Some(t) if agora.duration_since(t) >= SILENCIO => Passo::Acabou,
                None if agora.duration_since(self.desde) >= DESISTE => Passo::Desistiu,
                _ => Passo::Segue,
            };
        };
        self.seguidas += 1;
        // Um comando rápido no terminal não é o render começando.
        if conhecido || self.comecou.is_some() || self.seguidas >= SEGUIDAS {
            self.comecou.get_or_insert(agora);
            self.visto = Some(agora);
            self.agora = Some(nome);
        }
        Passo::Segue
    }
}

fn trabalho(p: &Peso) -> Option<(bool, String)> {
    if p.nucleos < 0.1 {
        return None;
    }
    let c = caminho(p.pid)?;
    let args = if matches!(arquivo(&c), "node" | "bun") { argumentos(p.pid) } else { String::new() };
    if let Some(nome) = conhecido(&c, &args) {
        return Some((true, nome.into()));
    }
    // Qualquer ferramenta de terminal pesada conta: script de Python, motor em C, compilação.
    let pesado = p.nucleos >= 0.6 && interessa(&c) && alivio::nome_do_servidor(&args).is_none();
    pesado.then(|| (false, apelido(p.pid)))
}

/// Programas que só trabalham quando há um render em andamento.
pub fn conhecido(caminho: &str, args: &str) -> Option<&'static str> {
    let nome = arquivo(caminho).to_lowercase();
    let lista = [
        ("ffmpeg", "ffmpeg"),
        ("chrome-headless-shell", t!("Chrome sem janela")),
        ("blender", "Blender"),
        ("bloodshot", "Bloodshot"),
        ("handbrake", "HandBrake"),
        ("capcut", "CapCut"),
        ("resolve", "DaVinci Resolve"),
        ("final cut pro", "Final Cut Pro"),
        ("compressor", "Compressor"),
        ("imovie", "iMovie"),
    ];
    let comando = [("hyperframes render", "HyperFrames"), ("remotion render", "Remotion")];
    lista.iter().find(|l| nome.starts_with(l.0)).or_else(|| comando.iter().find(|l| args.contains(l.0))).map(|l| l.1)
}

// ------------------------------------------------------------ aplicativos

/// Apps abertos que podem sair de cena, do mais pesado para o mais leve.
pub fn candidatos() -> Vec<Item> {
    let t = alivio::tabela();
    // Terminal e editor com algo rodando dentro: o render pode estar justamente ali.
    let mut ocupados = HashSet::new();
    for (pid, _) in t.iter().filter(|(_, p)| hospedado(&p.caminho)) {
        let mut atual = Some(*pid);
        while let Some(p) = atual.filter(|p| *p > 1 && ocupados.insert(*p)) {
            atual = pai(p);
        }
    }
    let este = std::process::id() as i32;
    let mut v = Vec::new();
    for app in NSWorkspace::sharedWorkspace().runningApplications() {
        let pid = app.processIdentifier();
        let (Some(id), Some(onde)) = (app.bundleIdentifier(), app.bundleURL().and_then(|u| u.path())) else { continue };
        if pid == este || app.activationPolicy() != NSApplicationActivationPolicy::Regular || !alivio::passa(&id.to_string()) {
            continue;
        }
        let onde = onde.to_string();
        let familia = alivio::familia(&t, pid);
        let fica = ["com.apple.finder", "com.apple.Terminal"].contains(&id.to_string().as_str());
        if familia.is_empty() || fica || ocupados.contains(&pid) || conhecido(&onde, "").is_some() {
            continue;
        }
        let nome = app.localizedName().map_or_else(|| nome_do_caminho(&onde), |n| n.to_string());
        v.push(Item { app: Some(onde), ..alivio::novo(Tipo::Render, nome, String::new(), familia) });
    }
    v.sort_by_key(|i| std::cmp::Reverse(i.memoria));
    v
}

fn hospedado(caminho: &str) -> bool {
    matches!(arquivo(caminho), "zsh" | "bash" | "sh" | "fish" | "login" | "claude" | "codex") || caminho.contains("/claude/versions/")
}

pub fn nome_do_caminho(app: &str) -> String {
    Path::new(app).file_stem().map_or(app.into(), |n| n.to_string_lossy().into_owned())
}

/// Abre de volta e devolve o nome dos que não abriram.
pub fn reabrir(apps: &[String]) -> Vec<String> {
    // Um de cada vez: abrir tudo junto logo depois de um render travaria o Mac.
    apps.iter().filter(|a| !alivio::abrir(a, alivio::navegador(a))).map(|a| nome_do_caminho(a)).collect()
}

/// Lista guardada nas preferências: os apps escolhidos da última vez e os que faltam reabrir.
pub struct Guardado(pub &'static str);

pub const ESCOLHIDOS: Guardado = Guardado("appsDoRender");
/// Se o Respiro sair no meio do render, é por aqui que ele sabe o que abrir de volta.
pub const FECHADOS: Guardado = Guardado("fechadosNoRender");

impl Guardado {
    pub fn ler(&self) -> Vec<String> {
        let lista = NSUserDefaults::standardUserDefaults().stringArrayForKey(&NSString::from_str(self.0));
        lista.map_or_else(Vec::new, |l| l.iter().map(|s| s.to_string()).collect())
    }

    pub fn guardar(&self, lista: &[String]) {
        let mesa = NSUserDefaults::standardUserDefaults();
        let chave = NSString::from_str(self.0);
        let itens: Vec<_> = lista.iter().map(|s| NSString::from_str(s)).collect();
        unsafe { mesa.setObject_forKey(Some(&NSArray::from_retained_slice(&itens)), &chave) };
    }

    pub fn existe(&self) -> bool {
        NSUserDefaults::standardUserDefaults().objectForKey(&NSString::from_str(self.0)).is_some()
    }

    pub fn esquecer(&self) {
        NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(self.0));
    }
}

/// Diz se o modo estava ligado quando o Respiro saiu, mesmo sem nenhum app fechado.
pub fn ficou_ligado() -> bool {
    FECHADOS.existe()
}

#[cfg(test)]
mod testes {
    use super::*;

    fn modo() -> (Modo, impl Fn(u64) -> Instant) {
        let m = Modo::novo(vec![]);
        let t0 = m.desde;
        (m, move |s| t0 + Duration::from_secs(s))
    }

    #[test]
    fn acaba_depois_do_silencio() {
        let (mut m, em) = modo();
        assert_eq!(m.passo(em(5), None), Passo::Segue);
        assert_eq!(m.passo(em(10), Some((true, "ffmpeg".into()))), Passo::Segue);
        assert!(m.comecou.is_some() && m.agora.as_deref() == Some("ffmpeg"));
        // Um intervalo entre duas partes do render não encerra o modo.
        assert_eq!(m.passo(em(100), None), Passo::Segue);
        assert_eq!(m.passo(em(105), Some((false, "python3 gerar.py".into()))), Passo::Segue);
        assert_eq!(m.passo(em(224), None), Passo::Segue);
        assert_eq!(m.passo(em(225), None), Passo::Acabou);
    }

    #[test]
    fn comando_rapido_nao_conta_como_render() {
        let (mut m, em) = modo();
        for s in 1..=5 {
            m.passo(em(s * 5), Some((false, "npm".into())));
        }
        assert!(m.comecou.is_none());
        m.passo(em(30), None);
        assert_eq!(m.passo(em(600), None), Passo::Segue);
        for s in 0..6 {
            m.passo(em(700 + s * 5), Some((false, "python3 gerar.py".into())));
        }
        assert!(m.comecou.is_some());
    }

    #[test]
    fn desiste_se_nada_comecar() {
        let (mut m, em) = modo();
        assert_eq!(m.passo(em(1799), None), Passo::Segue);
        assert_eq!(m.passo(em(1800), None), Passo::Desistiu);
    }

    #[test]
    fn terminal_nunca_entra_na_lista() {
        // Este teste roda dentro de um terminal ou editor: subindo pelos pais, passa pelo shell.
        let mut acima = vec![std::process::id() as i32];
        while let Some(p) = pai(acima[acima.len() - 1]).filter(|p| *p > 1) {
            acima.push(p);
        }
        assert!(acima.len() > 1);
        for i in candidatos() {
            assert!(!acima.contains(&i.familia[0].pid), "{}", i.nome);
            assert!(!i.app.as_deref().unwrap_or("").ends_with("/Terminal.app"));
        }
    }

    #[test]
    fn reconhece_os_renders() {
        assert_eq!(conhecido("/opt/homebrew/bin/ffmpeg", ""), Some("ffmpeg"));
        assert_eq!(conhecido("/opt/homebrew/bin/node", "node x/hyperframes render a"), Some("HyperFrames"));
        assert_eq!(conhecido("/opt/homebrew/bin/node", "node x/hyperframes preview"), None);
        assert_eq!(conhecido("/Applications/Blender.app", ""), Some("Blender"));
        assert_eq!(conhecido("/Applications/Brave Browser.app", ""), None);
        assert!(hospedado("/bin/zsh") && !hospedado("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"));
    }
}
