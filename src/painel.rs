//! O painel que abre ao clicar no ícone. Uma única view desenha tudo; por cima dela ficam
//! botões nativos, para teclado e VoiceOver funcionarem.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::*;
use objc2_core_graphics::{CGContext, CGImage};
use objc2_foundation::*;
use objc2_quartz_core::{CALayer, CATransaction};

use crate::alivio::{self, Tipo, tempo};
use crate::idioma::numero;
use crate::diario::{D_CPU, D_MEMORIA, D_WATTS, DIA, Diario, Minuto, minuto_atual};
use crate::limpeza;
use crate::pastas;
use crate::servidores::Servidor;
use crate::simbolos::simbolo;
use crate::leituras::{Cpu, Detalhes, Disco, Gpu, Grupo, Memoria, Movimento, Pressao, SISTEMA};

pub const LARGURA: f64 = 372.0;
pub const ALTURA: f64 = 576.0;
/// Raio dos cantos da janela.
pub const CANTO: f64 = 16.0;
pub const JANELA_HISTORICO: f64 = 300.0;

const MARGEM: f64 = 16.0;
const UTIL: f64 = LARGURA - 2.0 * MARGEM;
const VAO: f64 = 4.0;
const CARTAO_L: f64 = (UTIL - 5.0 * VAO) / 6.0;
const CARTAO_Y: f64 = 44.0;
const CARTAO_A: f64 = 82.0;

// De cima para baixo, toda aba tem: título, gráfico, três indicadores, bloco extra (só em
// algumas) e lista. Sem o bloco, o gráfico cresce e cabe mais uma linha na lista.
const TITULO_Y: f64 = 138.0;
const GRAFICO_Y: f64 = 176.0;
const BLOCO_Y: f64 = 292.0;
const LINHA_A: f64 = 29.0;
const LISTA_FIM: f64 = 513.0;
pub const RODAPE_Y: f64 = 525.0;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Aba {
    #[default]
    Ram,
    Cpu,
    Gpu,
    Disco,
    Rede,
    Bateria,
}

impl Aba {
    pub const TODAS: [Aba; 6] = [Aba::Ram, Aba::Cpu, Aba::Gpu, Aba::Disco, Aba::Rede, Aba::Bateria];

    pub fn nome(self) -> &'static str {
        ["RAM", "CPU", "GPU", t!("Disco"), t!("Rede"), t!("Bateria")][self as usize]
    }

    /// Símbolo fixo, para os menus.
    pub fn simbolo(self) -> &'static str {
        ["memorychip", "cpu", "square.stack.3d.up", "internaldrive", "network", "battery.100percent"][self as usize]
    }

    fn tem_bloco(self) -> bool {
        matches!(self, Aba::Ram | Aba::Cpu | Aba::Disco)
    }

    fn altura_do_grafico(self) -> f64 {
        if self.tem_bloco() { 52.0 } else { 75.0 }
    }

    pub fn area_do_grafico(self) -> NSRect {
        ret(MARGEM, GRAFICO_Y, UTIL, self.altura_do_grafico())
    }

    fn fichas_y(self) -> f64 {
        GRAFICO_Y + self.altura_do_grafico() + 8.0
    }

    pub fn linhas(self) -> usize {
        if self.tem_bloco() { 5 } else { 6 }
    }

    fn lista_y(self) -> f64 {
        LISTA_FIM - LINHA_A * self.linhas() as f64
    }

    fn linha(self, i: usize) -> NSRect {
        ret(MARGEM, self.lista_y() + LINHA_A * i as f64, UTIL, 27.0)
    }
}

// Posição de cada série no histórico.
const S_LEITURA: usize = 3;
const S_DESCE: usize = 5;
const S_WATTS: usize = 7;

pub struct Ponto {
    pub quando: Instant,
    /// RAM, CPU e GPU em %; disco (lendo, gravando) e rede (recebendo, enviando) em bytes por
    /// segundo; consumo em watts.
    pub uso: [f64; 8],
}

/// O que ocupa o painel quando não há uma escolha na tela.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Tela {
    #[default]
    Medidores,
    Servidores,
    Render,
}

#[derive(Default)]
pub struct Servidores {
    /// Vazia de verdade só depois da primeira procura.
    pub lista: Option<Vec<Servidor>>,
    /// Processo principal do que está sendo encerrado.
    pub saindo: Option<i32>,
    pub aviso: Option<String>,
}

/// Retrato do modo render ligado.
pub struct EmRender {
    pub desde: Instant,
    pub comecou: Option<Instant>,
    pub agora: Option<String>,
    /// Nome e caminho dos apps que voltam no fim.
    pub fechados: Vec<(String, String)>,
    pub avisos: Vec<String>,
    pub terminando: bool,
}

#[derive(Default)]
pub struct Dados {
    pub aba: Aba,
    pub tela: Tela,
    pub servidores: Servidores,
    pub render: Option<EmRender>,
    pub diario: Diario,
    /// O gráfico mostra as últimas 24 horas em vez dos últimos 5 minutos.
    pub dia: bool,
    pub memoria: Memoria,
    pub cpu: Option<Cpu>,
    pub gpu: Option<Gpu>,
    pub disco: Disco,
    pub grupos: Vec<Grupo>,
    /// Falso até existirem duas amostras de processos para comparar.
    pub ritmo_pronto: bool,
    pub caches: Option<Vec<(String, u64)>>,
    pub nucleos_eficientes: usize,
    pub historico: VecDeque<Ponto>,
    pub movimento: Movimento,
    pub detalhes: Detalhes,
    /// Falso até existirem duas leituras da rede por aplicativo.
    pub rede_pronta: bool,
    /// Saúde da bateria, em %, como nos Ajustes.
    pub saude: Option<u32>,
    pub acordado: bool,
    /// Quando existe, ocupa o lugar dos detalhes do medidor.
    pub alivio: Option<Alivio>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fase {
    Trabalhando(&'static str),
    Escolha,
    Confirmar,
}

pub enum Coisa {
    Programa(alivio::Item),
    Cache(limpeza::Item),
    Pasta(pastas::Item),
}

pub struct Opcao {
    pub coisa: Coisa,
    pub marcada: bool,
}

impl Opcao {
    pub fn programa(item: alivio::Item) -> Self {
        Self { coisa: Coisa::Programa(item), marcada: false }
    }

    /// Cache já vem marcado, porque volta sozinho. A Lixeira, não.
    pub fn cache(item: limpeza::Item) -> Self {
        Self { marcada: item.tipo == limpeza::Tipo::Cache, coisa: Coisa::Cache(item) }
    }

    /// Pasta nunca vem marcada: só a pessoa sabe se ainda precisa dela.
    pub fn pasta(item: pastas::Item) -> Self {
        Self { marcada: false, coisa: Coisa::Pasta(item) }
    }

    pub fn nome(&self) -> &str {
        match &self.coisa {
            Coisa::Pasta(i) => &i.nome,
            Coisa::Programa(i) => &i.nome,
            Coisa::Cache(i) => i.nome,
        }
    }

    pub fn detalhe(&self) -> &str {
        match &self.coisa {
            Coisa::Programa(i) => &i.detalhe,
            Coisa::Cache(i) => &i.detalhe,
            Coisa::Pasta(i) => &i.detalhe,
        }
    }

    /// Caminho completo, para a dica que aparece com o mouse parado.
    pub fn caminho(&self) -> Option<String> {
        match &self.coisa {
            Coisa::Pasta(i) => Some(i.caminho.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    fn tamanho(&self) -> u64 {
        match &self.coisa {
            Coisa::Programa(i) => i.memoria,
            Coisa::Cache(i) => i.tamanho,
            Coisa::Pasta(i) => i.tamanho,
        }
    }

    pub fn valor(&self) -> String {
        match &self.coisa {
            Coisa::Programa(i) => gb(i.memoria),
            // O macOS não deixa medir a Lixeira.
            Coisa::Cache(i) if i.tamanho == 0 => "—".into(),
            Coisa::Cache(i) => gb_disco(i.tamanho),
            Coisa::Pasta(i) => gb_disco(i.tamanho),
        }
    }

    /// Falso para o que só aparece como informação.
    pub fn livre(&self) -> bool {
        match &self.coisa {
            Coisa::Programa(_) => true,
            Coisa::Cache(i) => i.tipo != limpeza::Tipo::EmUso,
            Coisa::Pasta(i) => i.tipo != pastas::Tipo::EmUso,
        }
    }

    fn grupo(&self) -> (&'static str, &'static str) {
        match &self.coisa {
            Coisa::Programa(i) if i.tipo == Tipo::Sessao => (t!("Sessões do Claude paradas"), t!("a conversa fica salva")),
            Coisa::Programa(i) if i.tipo == Tipo::Render => (t!("Apps abertos"), t!("a escolha fica guardada")),
            Coisa::Programa(_) => (t!("Dá para aliviar mais"), t!("você escolhe")),
            Coisa::Pasta(i) => match i.tipo {
                pastas::Tipo::Refaz => (t!("Dá para refazer"), t!("voltam com npm install ou um build")),
                pastas::Tipo::Video => (t!("Vídeos grandes"), t!("não voltam sozinhos, confira antes")),
                pastas::Tipo::Download => (t!("Downloads antigos"), t!("há mais de 30 dias")),
                pastas::Tipo::EmUso => (t!("Em uso agora"), t!("feche o projeto para poder tirar")),
            },
            Coisa::Cache(i) => match i.tipo {
                limpeza::Tipo::Cache => (t!("Caches"), t!("baixam de novo quando precisar")),
                limpeza::Tipo::EmUso => (t!("Em uso agora"), t!("feche o app para poder limpar")),
                limpeza::Tipo::Lixeira => (t!("Lixeira"), t!("não dá para desfazer")),
            },
        }
    }
}

/// As telas de escolha.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tarefa {
    Ram,
    Caches,
    Pastas,
    Render,
}

pub struct Alivio {
    pub tarefa: Tarefa,
    pub fase: Fase,
    pub liberado: u64,
    pub feitos: Vec<(String, u64)>,
    pub avisos: Vec<String>,
    pub opcoes: Vec<Opcao>,
}

enum Linha {
    Feito(usize),
    Aviso(usize),
    Texto(&'static str),
    Cabeca(&'static str, &'static str),
    Opcao(usize),
}

impl Alivio {
    pub fn novo(tarefa: Tarefa, fase: Fase) -> Self {
        Self { tarefa, fase, liberado: 0, feitos: vec![], avisos: vec![], opcoes: vec![] }
    }

    /// Quantos itens estão marcados e quanto eles somam.
    pub fn marcado(&self) -> (usize, u64) {
        let marcadas = self.opcoes.iter().filter(|o| o.marcada);
        marcadas.fold((0, 0), |(n, soma), o| (n + 1, soma + o.tamanho()))
    }

    pub fn tem_escolha(&self) -> bool {
        self.opcoes.iter().any(Opcao::livre)
    }

    fn tem_navegador(&self) -> bool {
        self.opcoes.iter().any(|o| matches!(&o.coisa, Coisa::Programa(i) if i.app.as_deref().is_some_and(alivio::navegador)))
    }

    pub fn texto(&self, b: u64) -> String {
        if matches!(self.tarefa, Tarefa::Caches | Tarefa::Pastas) { gb_disco(b) } else { gb(b) }
    }

    /// Onde fica cada linha da tela de escolha e onde a lista termina.
    fn linhas(&self) -> (Vec<(f64, Linha)>, f64) {
        let mut v = Vec::new();
        let mut y = 176.0;
        let mut por = |altura: f64, l: Linha| {
            v.push((y, l));
            y += altura;
        };
        match self.tarefa {
            Tarefa::Ram if self.feitos.is_empty() => por(22.0, Linha::Texto(t!("Nenhum servidor nem app esquecido para fechar."))),
            Tarefa::Pastas if !self.feitos.is_empty() => por(22.0, Linha::Texto(t!("O espaço volta quando você esvaziar a Lixeira."))),
            Tarefa::Render => {
                por(18.0, Linha::Texto(t!("Fecha os marcados e segura o Mac acordado.")));
                por(if self.tem_navegador() { 18.0 } else { 20.0 }, Linha::Texto(t!("Quando o render terminar, abre tudo de volta.")));
                if self.tem_navegador() {
                    por(20.0, Linha::Texto(t!("O navegador volta com as abas; janela anônima se perde.")));
                }
            }
            _ => {}
        }
        (0..self.feitos.len().min(if self.tarefa == Tarefa::Caches { 9 } else { 4 })).for_each(|i| por(22.0, Linha::Feito(i)));
        (0..self.avisos.len().min(3)).for_each(|i| por(20.0, Linha::Aviso(i)));
        let mut grupo = None;
        for (i, o) in self.opcoes.iter().enumerate() {
            let (titulo, nota) = o.grupo();
            if grupo.replace(titulo) != Some(titulo) {
                por(36.0, Linha::Cabeca(titulo, nota));
            }
            por(28.0, Linha::Opcao(i));
        }
        (v, y)
    }

    pub fn altura(&self) -> f64 {
        match self.fase {
            Fase::Escolha => (self.linhas().1 + 64.0).max(ALTURA),
            _ => ALTURA,
        }
    }

    /// Número e área clicável de cada opção que pode ser marcada.
    pub fn areas(&self) -> Vec<(usize, NSRect)> {
        let area = |(y, l): (f64, Linha)| match l {
            Linha::Opcao(i) if self.opcoes[i].livre() => Some((i, ret(MARGEM, y, UTIL, 26.0))),
            _ => None,
        };
        self.linhas().0.into_iter().filter_map(area).collect()
    }
}

impl Dados {
    pub fn uso(&self, aba: Aba) -> Option<f64> {
        let parte = |a: u64, b: u64| (b > 0).then(|| 100.0 * a as f64 / b as f64);
        match aba {
            Aba::Ram => parte(self.memoria.usada, self.memoria.total),
            Aba::Cpu => self.cpu.as_ref().map(|c| c.uso),
            Aba::Gpu => self.gpu.as_ref().map(|g| g.uso),
            Aba::Disco => parte(self.disco.total - self.disco.livre, self.disco.total),
            // A rede não tem um máximo conhecido: o anel compara com o maior dos últimos 5 minutos.
            Aba::Rede => {
                let maior = self.historico.iter().map(|p| p.uso[S_DESCE] + p.uso[S_DESCE + 1]).fold(1e6, f64::max);
                Some(100.0 * self.movimento.rede.iter().sum::<f64>() / maior).map(|v| v.min(100.0))
            }
            Aba::Bateria => self.movimento.bateria.as_ref().map(|b| b.carga),
        }
    }

    /// Símbolo do medidor. O da bateria acompanha a carga.
    fn desenho(&self, aba: Aba) -> &'static str {
        match aba {
            Aba::Bateria if self.movimento.bateria.as_ref().is_none_or(|b| b.na_tomada) => "bolt.fill",
            Aba::Bateria => match self.uso(aba).unwrap_or(0.0) {
                u if u > 87.0 => "battery.100percent",
                u if u > 62.0 => "battery.75percent",
                u if u > 37.0 => "battery.50percent",
                u if u > 12.0 => "battery.25percent",
                _ => "battery.0percent",
            },
            _ => aba.simbolo(),
        }
    }

    /// O que vai para a barra de menus. Sem nenhum medidor, fica só o sopro do Respiro, que muda
    /// de cor com o estado geral do Mac.
    pub fn na_barra(&self, abas: &[Aba]) -> Vec<NaBarra> {
        if abas.is_empty() {
            return vec![NaBarra { aba: None, desenho: "wind", valor: 0.0, nivel: self.resumo().1 }];
        }
        let um = |aba: &Aba| NaBarra {
            aba: Some(*aba),
            desenho: self.desenho(*aba),
            valor: match aba {
                Aba::Rede => self.movimento.rede.iter().sum(),
                _ => self.uso(*aba).unwrap_or(0.0).round(),
            },
            nivel: match self.nivel(*aba) {
                // Processador ocupado e disco a 90% são rotina; na barra, seriam alarme à toa.
                _ if matches!(aba, Aba::Cpu | Aba::Gpu) => Nivel::Bom,
                Nivel::Atencao if *aba == Aba::Disco => Nivel::Bom,
                n => n,
            },
        };
        abas.iter().map(um).collect()
    }

    /// Soma do que os apps abertos gastaram.
    fn energia(&self) -> f64 {
        self.grupos.iter().map(|g| g.energia as f64).sum()
    }

    fn medida(&self, g: &Grupo) -> f64 {
        match self.aba {
            Aba::Ram => g.memoria as f64,
            Aba::Cpu => g.cpu,
            Aba::Gpu => g.gpu,
            Aba::Rede => g.rede,
            Aba::Bateria => g.energia as f64,
            Aba::Disco => 0.0,
        }
    }

    /// Os aplicativos que aparecem na lista da aba, do maior para o menor.
    pub fn maiores(&self) -> Vec<&Grupo> {
        let minimo = match self.aba {
            Aba::Rede => 500.0,
            // Meio por cento de tudo que os apps abertos gastaram.
            Aba::Bateria => 0.005 * self.energia() + 1.0,
            _ => 0.05,
        };
        let pronta = match self.aba {
            Aba::Ram => true,
            Aba::Bateria => true,
            Aba::Rede => self.rede_pronta,
            _ => self.ritmo_pronto,
        };
        let mut v: Vec<&Grupo> = self.grupos.iter().filter(|g| pronta && self.medida(g) >= minimo).collect();
        v.sort_by(|a, b| self.medida(b).total_cmp(&self.medida(a)));
        v.truncate(self.aba.linhas());
        v
    }

    /// Área e nome de cada linha da lista que aceita clique.
    pub fn linhas_clicaveis(&self) -> Vec<(NSRect, String)> {
        if self.alivio.is_none() && self.tela == Tela::Servidores {
            let lista = self.servidores.lista.iter().flatten().take(SERVIDORES);
            return lista.enumerate().map(|(i, s)| (linha_do_servidor(i), t!("{}, porta {}", s.projeto, s.porta))).collect();
        }
        let nomes: Vec<String> = match self.aba {
            _ if self.alivio.is_some() || self.tela != Tela::Medidores => Vec::new(),
            Aba::Disco => self.caches.iter().flatten().take(self.aba.linhas()).map(|c| c.0.clone()).collect(),
            _ => self.maiores().into_iter().map(|g| g.nome.clone()).collect(),
        };
        nomes.into_iter().enumerate().map(|(i, n)| (self.aba.linha(i), n)).collect()
    }

    /// Os medidores estão à vista, sem outra tela por cima.
    pub fn medindo(&self) -> bool {
        self.alivio.is_none() && self.tela == Tela::Medidores
    }

    fn nivel(&self, aba: Aba) -> Nivel {
        let uso = self.uso(aba).unwrap_or(0.0);
        match aba {
            // RAM cheia é normal no Mac; o que importa é a pressão que o macOS informa.
            Aba::Ram => match self.memoria.pressao {
                Pressao::Normal => Nivel::Bom,
                Pressao::Alerta => Nivel::Atencao,
                Pressao::Critica => Nivel::Ruim,
            },
            Aba::Cpu | Aba::Gpu if uso >= 85.0 => Nivel::Atencao,
            Aba::Disco if uso >= 95.0 => Nivel::Ruim,
            Aba::Disco if uso >= 90.0 => Nivel::Atencao,
            Aba::Bateria if self.movimento.bateria.as_ref().is_some_and(|b| !b.na_tomada) => match uso {
                u if u <= 10.0 => Nivel::Ruim,
                u if u <= 20.0 => Nivel::Atencao,
                _ => Nivel::Bom,
            },
            _ => Nivel::Bom,
        }
    }

    fn swap_alto(&self) -> bool {
        self.memoria.swap > self.memoria.total / 2
    }

    fn resumo(&self) -> (&'static str, Nivel) {
        match self.memoria.pressao {
            Pressao::Critica => (t!("Memória no limite"), Nivel::Ruim),
            Pressao::Alerta => (t!("Memória apertada"), Nivel::Atencao),
            _ if self.nivel(Aba::Disco) == Nivel::Ruim => (t!("Disco quase cheio"), Nivel::Ruim),
            _ if self.nivel(Aba::Bateria) == Nivel::Ruim => (t!("Bateria acabando"), Nivel::Ruim),
            _ if self.swap_alto() => (t!("Usando muito swap"), Nivel::Atencao),
            _ => (t!("Tudo tranquilo"), Nivel::Bom),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Nivel {
    Bom,
    Atencao,
    Ruim,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Cor {
    Rotulo,
    Apagada,
    /// Segunda série dos gráficos: o que sai (gravando, enviando).
    Saida,
    De(Nivel),
    /// Partes da barra da RAM, da mais forte para a mais fraca.
    Tom(usize),
}

/// Indicador: ícone, cor do ícone, valor e nome.
type Ficha = (&'static str, Cor, String, &'static str);

type Rosto = (String, Retained<NSImage>);

pub struct Ivars {
    dados: RefCell<Dados>,
    /// Fechado, o painel recebe leituras mas não se redesenha.
    visivel: Cell<bool>,
    /// Valor que cada anel mostra agora; corre até o valor real quando os dados mudam.
    aneis: Cell<[f64; 6]>,
    /// Os medidores ficam numa camada à parte: na animação, só ela é refeita a cada quadro.
    medidores: Retained<CALayer>,
    /// Algo além dos anéis mudou desde o último desenho.
    pendente: Cell<bool>,
    desenhado: Cell<NSSize>,
    /// Nome mostrado e ícone de cada linha, para não consultar o macOS a cada desenho.
    rostos: RefCell<HashMap<String, Rosto>>,
    /// Símbolos já prontos, por nome, tamanho (em décimos), cor e tema.
    simbolos: RefCell<HashMap<(&'static str, u32, Cor, bool), Retained<NSImage>>>,
    /// Linha da lista embaixo do mouse.
    foco: Cell<Option<usize>>,
    /// Posição do mouse no gráfico de 24 horas, de 0 (ontem) a 1 (agora).
    mira: Cell<Option<f64>>,
}

define_class!(
    // SAFETY: NSView aceita subclasses e esta não implementa Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RespiroPainel"]
    #[ivars = Ivars]
    pub struct Painel;

    unsafe impl NSObjectProtocol for Painel {}

    impl Painel {
        #[unsafe(method(isFlipped))]
        fn vertical_para_baixo(&self) -> bool {
            true
        }

        #[unsafe(method(wantsUpdateLayer))]
        fn usa_camada(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn atualizar_camada(&self) {
            self.compor();
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn mudou_tema(&self) {
            // Os desenhos de terminal e pasta ficam guardados já com a cor do tema.
            self.ivars().rostos.borrow_mut().clear();
            self.refazer();
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_andou(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let dentro = |q: &NSRect| (q.origin.x..q.origin.x + q.size.width).contains(&p.x) && (q.origin.y..q.origin.y + q.size.height).contains(&p.y);
            let linha = self.ler(|d| d.linhas_clicaveis().iter().position(|(q, _)| dentro(q)));
            self.focar(linha);
            let grafico = self.ler(|d| (d.dia && d.medindo()).then(|| d.aba.area_do_grafico()));
            self.mirar(grafico.filter(dentro).map(|q| (p.x - q.origin.x) / q.size.width));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_saiu(&self, _e: &NSEvent) {
            self.focar(None);
            self.mirar(None);
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn mudou_de_tela(&self) {
            self.refazer();
        }
    }
);

impl Painel {
    pub fn novo(mtm: MainThreadMarker) -> Retained<Self> {
        let este = Self::alloc(mtm).set_ivars(Ivars {
            dados: RefCell::default(),
            visivel: Cell::new(false),
            aneis: Cell::new([0.0; 6]),
            medidores: CALayer::new(),
            pendente: Cell::new(true),
            desenhado: Cell::new(NSSize::ZERO),
            rostos: RefCell::default(),
            simbolos: RefCell::default(),
            foco: Cell::new(None),
            mira: Cell::new(None),
        });
        let este: Retained<Self> = unsafe { msg_send![super(este), initWithFrame: ret(0.0, 0.0, LARGURA, ALTURA)] };
        let modo = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, modo, Some(&este), None)
        };
        este.addTrackingArea(&area);
        este
    }

    fn focar(&self, linha: Option<usize>) {
        if self.ivars().foco.replace(linha) != linha {
            self.refazer();
        }
    }

    pub fn mirar(&self, onde: Option<f64>) {
        if self.ivars().mira.replace(onde) != onde {
            self.refazer();
        }
    }

    pub fn mudar(&self, f: impl FnOnce(&mut Dados)) {
        f(&mut self.ivars().dados.borrow_mut());
        self.ivars().pendente.set(true);
        if self.ivars().visivel.get() {
            self.setNeedsDisplay(true);
        }
    }

    /// Pede o desenho completo, mesmo com o painel fechado.
    pub fn refazer(&self) {
        self.ivars().pendente.set(true);
        self.setNeedsDisplay(true);
    }

    pub fn mostrar(&self) {
        self.ivars().visivel.set(true);
        self.ivars().aneis.set([0.0; 6]);
        self.refazer();
    }

    /// Solta a lista e os ícones, que só servem com o painel aberto.
    pub fn esconder(&self) {
        self.ivars().visivel.set(false);
        self.ivars().foco.set(None);
        self.ivars().mira.set(None);
        self.ivars().rostos.borrow_mut().clear();
        self.ivars().simbolos.borrow_mut().clear();
        self.ivars().dados.borrow_mut().grupos = Vec::new();
        if let Some(c) = self.layer() {
            unsafe { c.setContents(None) };
            unsafe { self.ivars().medidores.setContents(None) };
        }
    }

    pub fn ler<T>(&self, f: impl FnOnce(&Dados) -> T) -> T {
        f(&self.ivars().dados.borrow())
    }

    /// Avança um quadro da animação. Devolve falso quando os anéis chegaram ao valor real.
    pub fn animar(&self, direto: bool) -> bool {
        let alvo = self.ler(|d| Aba::TODAS.map(|a| d.uso(a).unwrap_or(0.0)));
        let mut agora = self.ivars().aneis.get();
        let mut andando = false;
        for (a, b) in agora.iter_mut().zip(alvo) {
            if direto || (b - *a).abs() < 0.3 {
                *a = b;
            } else {
                *a += (b - *a) * 0.2;
                andando = true;
            }
        }
        self.ivars().aneis.set(agora);
        self.setNeedsDisplay(true);
        andando
    }

    fn escuro(&self) -> bool {
        self.effectiveAppearance().name().to_string().contains("Dark")
    }

    /// Verde do botão principal; mais fechado que o dos anéis para o texto branco aparecer.
    pub fn verde_do_botao() -> Retained<NSColor> {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.55, 0.31, 1.0)
    }

    fn cor(&self, nivel: Nivel) -> Retained<NSColor> {
        let (r, g, b) = match (nivel, self.escuro()) {
            (Nivel::Bom, true) => (0.62, 0.88, 0.58),
            (Nivel::Bom, false) => (0.18, 0.58, 0.30),
            (Nivel::Atencao, true) => (0.97, 0.74, 0.42),
            (Nivel::Atencao, false) => (0.78, 0.45, 0.02),
            (Nivel::Ruim, true) => (1.00, 0.52, 0.46),
            (Nivel::Ruim, false) => (0.82, 0.22, 0.17),
        };
        NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
    }

    /// Bitmaps comuns entregues às camadas. Pelo drawRect, o macOS guarda três cópias do painel
    /// em formato HDR (15 MB) e liga a placa de vídeo dentro do processo.
    fn compor(&self) {
        let Some(camada) = self.layer() else { return };
        let medidores = &self.ivars().medidores;
        let faixa = ret(0.0, CARTAO_Y, LARGURA, CARTAO_A);
        let por = |c: &CALayer, i: Option<Retained<CGImage>>| unsafe { c.setContents(i.as_deref().map(|i| i.as_ref())) };
        CATransaction::begin();
        // Sem isto, cada troca de imagem viraria uma transição de 0,25 s.
        CATransaction::setDisableActions(true);
        let tamanho = self.bounds().size;
        if self.ivars().pendente.take() || self.ivars().desenhado.replace(tamanho) != tamanho {
            self.ivars().desenhado.set(tamanho);
            por(&camada, self.bitmap(self.bounds(), || self.pintar()));
            if medidores.superlayer().is_none() {
                camada.insertSublayer_atIndex(medidores, 0);
            }
            medidores.setFrame(faixa);
        }
        por(medidores, self.bitmap(faixa, || self.cartoes(&self.ivars().dados.borrow())));
        CATransaction::commit();
    }

    fn bitmap(&self, area: NSRect, desenhar: impl Fn() + Clone) -> Option<Retained<CGImage>> {
        let mapa = self.bitmapImageRepForCachingDisplayInRect(area)?;
        let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&mapa)?.CGContext();
        CGContext::translate_ctm(Some(&cg), -area.origin.x, area.size.height + area.origin.y);
        CGContext::scale_ctm(Some(&cg), 1.0, -1.0);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&NSGraphicsContext::graphicsContextWithCGContext_flipped(&cg, true)));
        // O fundo da janela troca as cores do sistema por versões "vibrantes", feitas para se
        // misturar ao que está atrás. Num bitmap elas saem apagadas; valem as do tema comum.
        let nome = unsafe { if self.escuro() { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
        match NSAppearance::appearanceNamed(nome) {
            Some(tema) => tema.performAsCurrentDrawingAppearance(&block2::StackBlock::new(desenhar)),
            None => desenhar(),
        }
        NSGraphicsContext::restoreGraphicsState_class();
        mapa.CGImage()
    }

    fn pintar(&self) {
        let d = self.ivars().dados.borrow();
        if !self.escuro() {
            // Vidro claro sobre uma janela branca some; este fio marca a borda.
            let q = self.bounds();
            let q = ret(0.25, 0.25, q.size.width - 0.5, q.size.height - 0.5);
            let borda = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, CANTO, CANTO);
            rotulo().colorWithAlphaComponent(0.18).setStroke();
            borda.setLineWidth(0.5);
            borda.stroke();
        }
        self.cabecalho(&d);
        if let Some(a) = &d.alivio {
            return self.alivio(a);
        }
        match d.tela {
            Tela::Medidores => {}
            Tela::Servidores => return self.servidores(&d.servidores),
            Tela::Render => return self.render(&d),
        }
        match d.aba {
            Aba::Ram => self.detalhe_ram(&d),
            Aba::Cpu => self.detalhe_cpu(&d),
            Aba::Gpu => self.detalhe_gpu(&d),
            Aba::Disco => self.detalhe_disco(&d),
            Aba::Rede => self.detalhe_rede(&d),
            Aba::Bateria => self.detalhe_bateria(&d),
        }
    }

    fn tinta(&self, cor: Cor) -> Retained<NSColor> {
        match cor {
            Cor::Rotulo => rotulo(),
            Cor::Apagada => secundario(),
            Cor::Saida if self.escuro() => NSColor::colorWithSRGBRed_green_blue_alpha(0.52, 0.76, 1.0, 1.0),
            Cor::Saida => NSColor::colorWithSRGBRed_green_blue_alpha(0.10, 0.42, 0.80, 1.0),
            Cor::De(n) => self.cor(n),
            Cor::Tom(4) => terciario(),
            Cor::Tom(i) => self.tons()[i].clone(),
        }
    }

    /// Símbolo do macOS centralizado na área.
    fn icone(&self, nome: &'static str, tamanho: f64, cor: Cor, area: NSRect) {
        let chave = (nome, (tamanho * 10.0) as u32, cor, self.escuro());
        let img = self.ivars().simbolos.borrow_mut().entry(chave).or_insert_with(|| simbolo(nome, tamanho, Some(&self.tinta(cor)))).clone();
        desenhar_icone(&img, area);
    }

    fn cabecalho(&self, d: &Dados) {
        escrever("Respiro", ret(MARGEM, 14.0, 120.0, 20.0), 14.0, SEMI, &rotulo(), Lado::Esq);
        let (texto, nivel) = d.resumo();
        // À direita ficam três botões: servidores, modo render e ajustes.
        let fim = LARGURA - MARGEM - 84.0;
        let l = largura(texto, 11.5, MEDIO);
        bolinha(fim - l - 11.0, 24.5, 6.0, &self.cor(nivel));
        if d.acordado {
            self.icone("cup.and.saucer.fill", 11.0, Cor::Apagada, ret(MARGEM + largura("Respiro", 14.0, SEMI) + 6.0, 16.0, 18.0, 16.0));
        }
        escrever(texto, ret(fim - l - 1.0, 17.0, l + 2.0, 16.0), 11.5, MEDIO, &secundario(), Lado::Dir);
    }

    fn cartoes(&self, d: &Dados) {
        let aneis = self.ivars().aneis.get();
        for (i, aba) in Aba::TODAS.into_iter().enumerate() {
            let q = area_do_cartao(i);
            let ativo = aba == d.aba && d.medindo();
            if ativo {
                rotulo().colorWithAlphaComponent(0.09).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, 11.0, 11.0).fill();
            }
            let cx = q.origin.x + q.size.width / 2.0;
            let cy = q.origin.y + 27.0;
            let uso = d.uso(aba);
            anel(cx, cy, 18.0, 4.0, 1.0, &rotulo().colorWithAlphaComponent(0.11));
            if uso.is_some() {
                anel(cx, cy, 18.0, 4.0, aneis[i] / 100.0, &self.cor(d.nivel(aba)));
            }
            self.icone(d.desenho(aba), 13.0, if ativo { Cor::Rotulo } else { Cor::Apagada }, ret(cx - 12.0, cy - 12.0, 24.0, 24.0));

            let (valor, tamanho) = match aba {
                Aba::Rede => (ritmo(d.movimento.rede.iter().sum()), 10.5),
                _ => (uso.map_or("–".into(), |u| format!("{u:.0}%")), 12.5),
            };
            let linha = |y| ret(q.origin.x - 2.0, q.origin.y + y, q.size.width + 4.0, 16.0);
            escrever(&valor, linha(49.0 + (12.5 - tamanho) * 0.7), tamanho, SEMI, &rotulo(), Lado::Centro);
            let cor = if ativo { rotulo() } else { secundario() };
            escrever(aba.nome(), linha(64.5), 10.0, MEDIO, &cor, Lado::Centro);
        }
    }

    // ------------------------------------------------------------ detalhes

    fn titulo(&self, valor: &str, resto: &str, direita: &str, destaque: Option<Nivel>) {
        let y = TITULO_Y;
        let l = largura(valor, 22.0, SEMI);
        escrever(valor, ret(MARGEM, y, l + 4.0, 28.0), 22.0, SEMI, &rotulo(), Lado::Esq);
        escrever(resto, ret(MARGEM + l + 6.0, y + 9.0, 200.0, 16.0), 11.5, NORMAL, &secundario(), Lado::Esq);
        let cor = destaque.map_or_else(secundario, |n| self.cor(n));
        escrever(direita, ret(LARGURA / 2.0, y + 9.0, LARGURA / 2.0 - MARGEM, 16.0), 11.5, MEDIO, &cor, Lado::Dir);
    }

    /// Últimos 5 minutos ou 24 horas. Sem `escala`, vai de 0 a 100%; com ela, o topo é o maior
    /// valor visto (nunca menor que o piso) e aparece escrito.
    fn grafico(&self, d: &Dados, series: &[(usize, Cor)], escala: Option<(f64, fn(f64) -> String)>) {
        let q = d.aba.area_do_grafico();
        let moldura = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, 9.0, 9.0);
        rotulo().colorWithAlphaComponent(0.05).setFill();
        moldura.fill();

        let agora = minuto_atual();
        let trechos: Vec<Vec<Vec<(f64, f64)>>> = series.iter().map(|(s, _)| if d.dia { trechos_do_dia(&d.diario, *s, agora) } else { cinco_minutos(d, *s) }).collect();
        let maior = trechos.iter().flatten().flatten().map(|p| p.1).fold(0.0, f64::max);
        let teto = escala.map_or(100.0, |(piso, _)| maior.max(piso));
        let base = q.origin.y + q.size.height;
        // No dia inteiro a linha ocupa toda a largura e passaria por cima do que está escrito.
        let altura = q.size.height - if d.dia { 21.0 } else { 8.0 };
        NSGraphicsContext::saveGraphicsState_class();
        moldura.addClip();
        if d.dia {
            self.fundo_do_dia(d, q, agora);
        }
        for (trechos, (_, cor)) in trechos.iter().zip(series) {
            let cor = self.tinta(*cor);
            for trecho in trechos {
                let onde = |(x, v): &(f64, f64)| {
                    NSPoint::new(q.origin.x + q.size.width * x, base - 3.0 - altura * (v / teto).clamp(0.0, 1.0))
                };
                let (a, b) = (onde(&trecho[0]), onde(&trecho[trecho.len() - 1]));
                let linha = NSBezierPath::bezierPath();
                linha.moveToPoint(a);
                trecho[1..].iter().for_each(|p| linha.lineToPoint(onde(p)));

                let area = NSBezierPath::bezierPath();
                area.appendBezierPath(&linha);
                area.lineToPoint(NSPoint::new(b.x, base));
                area.lineToPoint(NSPoint::new(a.x, base));
                area.closePath();
                if let Some(g) = NSGradient::initWithStartingColor_endingColor(
                    NSGradient::alloc(),
                    &cor.colorWithAlphaComponent(0.34),
                    &cor.colorWithAlphaComponent(0.03),
                ) {
                    g.drawInBezierPath_angle(&area, 90.0);
                }
                cor.setStroke();
                linha.setLineWidth(if d.dia { 1.0 } else { 1.5 });
                linha.setLineJoinStyle(NSLineJoinStyle::Round);
                linha.stroke();
            }
        }
        let mira = self.ivars().mira.get().filter(|_| d.dia);
        if let Some(x) = mira {
            rotulo().colorWithAlphaComponent(0.55).setFill();
            NSBezierPath::fillRect(ret(q.origin.x + q.size.width * x - 0.5, q.origin.y, 1.0, q.size.height));
        }
        NSGraphicsContext::restoreGraphicsState_class();

        // Os dois períodos, com o atual em destaque; clicar no gráfico troca.
        let nota = |texto: &str, x: f64, l: f64, forte: bool, lado| {
            let cor = if forte { rotulo() } else { terciario() };
            escrever(texto, ret(x, q.origin.y + 4.0, l, 13.0), 9.5, if forte { SEMI } else { MEDIO }, &cor, lado)
        };
        match (mira, escala) {
            (Some(x), _) => nota(&self.do_minuto(d, x, agora), q.origin.x + 8.0, UTIL - 16.0, true, Lado::Esq),
            (None, escala) => {
                nota("5 min", q.origin.x + 8.0, 34.0, !d.dia, Lado::Esq);
                nota("24 h", q.origin.x + 42.0, 34.0, d.dia, Lado::Esq);
                if let Some((_, texto)) = escala {
                    nota(&t!("pico {}", texto(maior)), q.origin.x + UTIL / 2.0, UTIL / 2.0 - 8.0, false, Lado::Dir);
                }
            }
        }
    }

    /// Horas marcadas e, na RAM, os momentos em que a memória ficou apertada.
    fn fundo_do_dia(&self, d: &Dados, q: NSRect, agora: u32) {
        let largura_do_minuto = q.size.width / DIA as f64;
        let x = |quando: u32| q.origin.x + q.size.width - (agora.saturating_sub(quando)) as f64 * largura_do_minuto;
        if d.aba == Aba::Ram {
            for m in d.diario.minutos.iter().filter(|m| m.pressao > 0) {
                let (nivel, forca) = if m.pressao == 2 { (Nivel::Ruim, 0.40) } else { (Nivel::Atencao, 0.16) };
                self.cor(nivel).colorWithAlphaComponent(forca).setFill();
                NSBezierPath::fillRect(ret(x(m.quando), q.origin.y + 18.0, largura_do_minuto + 0.1, q.size.height - 18.0));
            }
        }
        for quando in agora - DIA + 1..=agora {
            let (hora, minuto) = hora_local(quando);
            if minuto != 0 || hora % 6 != 0 {
                continue;
            }
            rotulo().colorWithAlphaComponent(0.12).setFill();
            NSBezierPath::fillRect(ret(x(quando), q.origin.y + 17.0, 0.5, q.size.height - 17.0));
            if x(quando) < q.origin.x + q.size.width - 24.0 {
                escrever(&format!("{hora}h"), ret(x(quando) + 3.0, q.origin.y + 16.0, 24.0, 11.0), 8.5, MEDIO, &terciario(), Lado::Esq);
            }
        }
    }

    /// O que acontecia no minuto embaixo do mouse, com quem mais pesou.
    fn do_minuto(&self, d: &Dados, x: f64, agora: u32) -> String {
        let alvo = agora - ((1.0 - x) * DIA as f64) as u32;
        let (hora, minuto) = hora_local(alvo);
        let perto = d.diario.minutos.iter().min_by_key(|m| m.quando.abs_diff(alvo)).filter(|m| m.quando.abs_diff(alvo) <= 4);
        let Some(m) = perto else { return format!("{hora}:{minuto:02}   {}", t!("sem registro")) };
        let (hora, minuto) = hora_local(m.quando);
        format!("{hora}:{minuto:02}   {}", resumo_do_minuto(d, m))
    }

    /// Três indicadores lado a lado: ícone, valor e nome.
    fn fichas(&self, d: &Dados, itens: [Ficha; 3]) {
        let (y, l) = (d.aba.fichas_y(), (UTIL - 12.0) / 3.0);
        for (i, (simbolo, cor, valor, nome)) in itens.into_iter().enumerate() {
            let x = MARGEM + (l + 6.0) * i as f64;
            rotulo().colorWithAlphaComponent(0.05).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ret(x, y, l, 42.0), 9.0, 9.0).fill();
            self.icone(simbolo, 13.0, cor, ret(x + 7.0, y + 11.0, 20.0, 20.0));
            let cabe = l - 38.0;
            // Um endereço de rede comprido diminui em vez de ser cortado.
            let tamanho = (12.5 * cabe / largura(&valor, 12.5, SEMI)).clamp(9.5, 12.5);
            escrever(&valor, ret(x + 33.0, y + 6.0 + (12.5 - tamanho) * 0.6, cabe + 3.0, 16.0), tamanho, SEMI, &rotulo(), Lado::Esq);
            escrever(nome, ret(x + 33.0, y + 22.5, cabe + 3.0, 13.0), 9.5, NORMAL, &secundario(), Lado::Esq);
        }
    }

    /// Barra dividida em partes, com a legenda embaixo.
    fn barra(&self, y: f64, altura: f64, partes: &[(&'static str, &str, String, u64, Cor)]) {
        let total = partes.iter().map(|p| p.3).sum::<u64>().max(1) as f64;
        let q = ret(MARGEM, y, UTIL, altura);
        NSGraphicsContext::saveGraphicsState_class();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, altura / 2.0, altura / 2.0).addClip();
        let mut x = MARGEM;
        for (.., n, cor) in partes {
            let l = UTIL * *n as f64 / total;
            if *cor == Cor::Tom(4) { rotulo().colorWithAlphaComponent(0.11) } else { self.tinta(*cor) }.setFill();
            NSBezierPath::fillRect(ret(x, y, (l - 1.5).max(0.5), altura));
            x += l;
        }
        NSGraphicsContext::restoreGraphicsState_class();

        // Cada item ocupa o que precisa e a sobra vira espaço igual entre eles.
        let larguras: Vec<f64> = partes
            .iter()
            .map(|(_, nome, valor, ..)| (largura(nome, 9.5, NORMAL) + 14.0).max(largura(valor, 11.0, SEMI)))
            .collect();
        let sobra = UTIL - larguras.iter().sum::<f64>();
        let espaco = (sobra / (partes.len() as f64 - 1.0).max(1.0)).max(4.0);
        let mut x = MARGEM;
        for ((simbolo, nome, valor, _, cor), l) in partes.iter().zip(larguras) {
            escrever(valor, ret(x, y + altura + 7.0, l + 2.0, 14.0), 11.0, SEMI, &rotulo(), Lado::Esq);
            self.icone(simbolo, 8.5, *cor, ret(x - 1.0, y + altura + 21.5, 12.0, 12.0));
            escrever(nome, ret(x + 13.5, y + altura + 21.5, l, 13.0), 9.5, NORMAL, &secundario(), Lado::Esq);
            x += l + espaco;
        }
    }

    fn tons(&self) -> [Retained<NSColor>; 5] {
        let c = self.cor(Nivel::Bom);
        [
            c.clone(),
            c.colorWithAlphaComponent(0.68),
            c.colorWithAlphaComponent(0.44),
            c.colorWithAlphaComponent(0.24),
            rotulo().colorWithAlphaComponent(0.11),
        ]
    }

    fn detalhe_ram(&self, d: &Dados) {
        let m = &d.memoria;
        self.titulo(&gb(m.usada), &t!("de {} em uso", gb_inteiro(m.total)), "", None);
        self.grafico(d, &[(0, Cor::De(d.nivel(Aba::Ram)))], None);
        let pressao = match m.pressao {
            Pressao::Normal => t!("Normal"),
            Pressao::Alerta => t!("Alta"),
            Pressao::Critica => t!("No limite"),
        };
        let swap = if d.swap_alto() { Cor::De(Nivel::Atencao) } else { Cor::Apagada };
        self.fichas(d, [
            ("gauge.with.needle", Cor::De(d.nivel(Aba::Ram)), pressao.into(), t!("Pressão")),
            ("externaldrive", swap, gb(m.swap), t!("Swap no disco")),
            ("arrow.left.arrow.right", Cor::Apagada, ritmo(d.movimento.swap), t!("Troca agora")),
        ]);
        self.barra(BLOCO_Y, 8.0, &[
            ("square.grid.2x2.fill", "Apps", gb(m.apps), m.apps, Cor::Tom(0)),
            ("gearshape.fill", t!("Sistema"), gb(m.sistema), m.sistema, Cor::Tom(1)),
            ("archivebox.fill", t!("Comprimida"), gb(m.comprimida), m.comprimida, Cor::Tom(2)),
            ("clock.fill", t!("Cache"), gb(m.cache), m.cache, Cor::Tom(3)),
            ("circle.dashed", t!("Livre"), gb(m.livre), m.livre, Cor::Tom(4)),
        ]);
        self.lista(d, t!("Quem mais usa memória"), t!("inclui o swap"), |g| gb(g.memoria));
    }

    fn detalhe_cpu(&self, d: &Dados) {
        let Some(c) = &d.cpu else {
            return self.titulo("–", t!("medindo"), "", None);
        };
        self.titulo(
            &format!("{:.0}%", c.uso),
            t!("do processador"),
            &t!("Apps {}%  ·  Sistema {}%", c.usuario.round(), c.sistema.round()),
            None,
        );
        self.grafico(d, &[(1, Cor::De(d.nivel(Aba::Cpu)))], None);
        let x = &d.detalhes;
        let quente = x.temperatura.is_some_and(|g| g >= 95.0);
        self.fichas(d, [
            ("thermometer.medium", if quente { Cor::De(Nivel::Atencao) } else { Cor::Apagada }, graus(x.temperatura), t!("Temperatura")),
            ("fanblades.fill", Cor::Apagada, x.ventoinha.map_or(t!("Não tem").into(), |v| if v < 1.0 { t!("Parada").into() } else { format!("{v:.0} rpm") }), t!("Ventoinha")),
            ("clock", Cor::Apagada, duracao(x.ligado), t!("Ligado há")),
        ]);

        // Uma coluna por núcleo; no Apple Silicon os econômicos vêm primeiro.
        let n = c.nucleos.len().max(1);
        let eco = if d.nucleos_eficientes < n { d.nucleos_eficientes } else { 0 };
        let espaco = if eco > 0 { 12.0 } else { 0.0 };
        let passo = (UTIL - espaco + 5.0) / n as f64;
        let (topo, altura) = (BLOCO_Y, 24.0);
        let x = |i: usize| MARGEM + passo * i as f64 + if i >= eco { espaco } else { 0.0 };
        for (i, uso) in c.nucleos.iter().enumerate() {
            let q = ret(x(i), topo, passo - 5.0, altura);
            rotulo().colorWithAlphaComponent(0.08).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, 4.0, 4.0).fill();
            NSGraphicsContext::saveGraphicsState_class();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, 4.0, 4.0).addClip();
            let a = altura * (uso / 100.0).clamp(0.04, 1.0);
            self.cor(if *uso >= 90.0 { Nivel::Atencao } else { Nivel::Bom }).setFill();
            NSBezierPath::fillRect(ret(q.origin.x, topo + altura - a, q.size.width, a));
            NSGraphicsContext::restoreGraphicsState_class();
        }
        let legenda = |i: usize, simbolo: &'static str, t: &str| {
            self.icone(simbolo, 8.5, Cor::Apagada, ret(x(i) - 1.0, topo + altura + 4.0, 12.0, 12.0));
            escrever(t, ret(x(i) + 13.5, topo + altura + 4.0, UTIL / 2.0, 13.0), 9.5, NORMAL, &secundario(), Lado::Esq)
        };
        if eco > 0 {
            legenda(0, "leaf.fill", &t!("{} núcleos econômicos", eco));
            legenda(eco, "bolt.fill", &t!("{} núcleos de desempenho", n - eco));
        } else {
            legenda(0, "cpu", &t!("{} núcleos", n));
        }
        self.lista(d, t!("Quem mais usa o processador"), t!("parte do total"), |g| porcento(g.cpu));
    }

    fn detalhe_gpu(&self, d: &Dados) {
        let Some(g) = &d.gpu else {
            return self.titulo("–", t!("o macOS não informou o uso da GPU"), "", None);
        };
        self.titulo(&format!("{:.0}%", g.uso), t!("da placa de vídeo"), "", None);
        self.grafico(d, &[(2, Cor::De(d.nivel(Aba::Gpu)))], None);
        self.fichas(d, [
            ("memorychip", Cor::Apagada, gb(g.memoria), t!("Memória")),
            ("paintbrush.fill", Cor::Apagada, format!("{:.0}%", g.render), t!("Desenho")),
            ("cube", Cor::Apagada, format!("{:.0}%", g.geometria), t!("Geometria")),
        ]);
        self.lista(d, t!("Quem mais usa a GPU"), t!("média de 2 s"), |g| porcento(g.gpu));
    }

    fn detalhe_disco(&self, d: &Dados) {
        let k = &d.disco;
        let nivel = d.nivel(Aba::Disco);
        let (nota, destaque) = match nivel {
            Nivel::Bom => ("", None),
            // Sem espaço, o swap não tem para onde crescer.
            Nivel::Atencao => (t!("Pouco espaço"), Some(nivel)),
            Nivel::Ruim => (t!("Quase cheio"), Some(nivel)),
        };
        self.titulo(&gb_disco(k.livre), &t!("livres de {}", gb_disco_inteiro(k.total)), nota, destaque);
        self.grafico(d, &[(S_LEITURA, Cor::De(Nivel::Bom)), (S_LEITURA + 1, Cor::Saida)], Some((1e6, ritmo)));
        let usado = k.total - k.livre;
        let caches: u64 = d.caches.iter().flatten().map(|c| c.1).sum();
        let swap = d.memoria.swap;
        let resto = usado.saturating_sub(caches + swap);
        let tamanho = if d.caches.is_some() { gb_disco(caches) } else { t!("medindo").into() };
        self.fichas(d, [
            ("arrow.down.circle.fill", Cor::De(Nivel::Bom), ritmo(d.movimento.disco[0]), t!("Lendo")),
            ("arrow.up.circle.fill", Cor::Saida, ritmo(d.movimento.disco[1]), t!("Gravando")),
            ("internaldrive", Cor::Apagada, gb_disco(d.movimento.gravado), t!("Total gravado")),
        ]);
        self.barra(BLOCO_Y, 8.0, &[
            ("doc.fill", t!("Arquivos e apps"), gb_disco(resto), resto, Cor::Tom(1)),
            ("shippingbox.fill", t!("Caches"), tamanho, caches, Cor::De(Nivel::Atencao)),
            ("externaldrive.fill", "Swap", gb_disco(swap), swap, Cor::Tom(2)),
            ("circle.dashed", t!("Livre"), gb_disco(k.livre), k.livre, if nivel == Nivel::Bom { Cor::Tom(4) } else { Cor::De(nivel) }),
        ]);

        self.cabeca_da_lista(d, t!("Maiores caches"), t!("sem os da Apple"));
        match &d.caches {
            None => self.vazio(d, t!("Medindo as pastas de cache…")),
            Some(v) if v.is_empty() => self.vazio(d, t!("Nenhuma pasta de cache encontrada.")),
            Some(v) => {
                let maior = v[0].1 as f64;
                for (i, (pasta, t)) in v.iter().take(d.aba.linhas()).enumerate() {
                    let (nome, icone) = self.rosto_do_cache(pasta);
                    self.linha(d.aba.linha(i), i, &nome, "", &gb_disco(*t), *t as f64 / maior, &icone);
                }
            }
        }
    }

    fn detalhe_rede(&self, d: &Dados) {
        let m = &d.movimento;
        self.titulo(&ritmo(m.rede[0]), t!("recebendo"), &t!("{} enviando", ritmo(m.rede[1])), None);
        self.grafico(d, &[(S_DESCE, Cor::De(Nivel::Bom)), (S_DESCE + 1, Cor::Saida)], Some((100e3, ritmo)));
        self.fichas(d, [
            ("arrow.down.circle.fill", Cor::De(Nivel::Bom), gb_disco(m.trafego[0]), t!("Total recebido")),
            ("arrow.up.circle.fill", Cor::Saida, gb_disco(m.trafego[1]), t!("Total enviado")),
            ("laptopcomputer", Cor::Apagada, d.detalhes.endereco.clone().unwrap_or(t!("Sem rede").into()), t!("Endereço local")),
        ]);
        self.lista(d, t!("Quem mais usa a rede"), t!("recebendo + enviando"), |g| ritmo(g.rede));
    }

    fn detalhe_bateria(&self, d: &Dados) {
        let m = &d.movimento;
        let watts = |w: f64| numero(format!("{w:.1} W"));
        let gasto = m.watts.map_or(String::new(), |w| t!("Gastando {}", watts(w)));
        match &m.bateria {
            Some(b) => {
                let tempo = b.minutos.map(|t| duracao(t * 60));
                let estado = match (b.na_tomada, b.carregando, tempo) {
                    (false, _, Some(t)) => t!("dura mais {}", t),
                    (false, _, None) => t!("calculando o tempo").into(),
                    (true, true, Some(t)) => t!("cheia em {}", t),
                    (true, true, None) => t!("carregando").into(),
                    (true, false, _) if b.cheia => t!("cheia, na tomada").into(),
                    (true, false, _) => t!("na tomada").into(),
                };
                self.titulo(&format!("{:.0}%", b.carga), &estado, &gasto, None);
            }
            None => self.titulo(t!("Na tomada"), "", &gasto, None),
        }
        self.grafico(d, &[(S_WATTS, Cor::De(Nivel::Bom))], Some((10.0, |w| format!("{w:.0} W"))));
        let b = m.bateria.as_ref();
        self.fichas(d, [
            ("heart.fill", Cor::Apagada, d.saude.map_or("–".into(), |s| format!("{s}%")), t!("Saúde")),
            ("arrow.triangle.2.circlepath", Cor::Apagada, b.map_or("–".into(), |b| b.ciclos.to_string()), t!("Ciclos")),
            ("thermometer.medium", Cor::Apagada, graus(b.and_then(|b| b.graus)), t!("Temperatura")),
        ]);
        let total = d.energia().max(1.0);
        self.lista(d, t!("Quem mais gastou bateria"), t!("desde que cada app abriu"), |g| porcento(100.0 * g.energia as f64 / total));
    }

    // -------------------------------------------------------------- alívio

    fn alivio(&self, a: &Alivio) {
        match a.fase {
            Fase::Trabalhando(texto) => {
                let titulo = match a.tarefa {
                    Tarefa::Ram => t!("Aliviando a RAM"),
                    Tarefa::Caches => t!("Liberando disco"),
                    Tarefa::Pastas => t!("Pastas grandes"),
                    Tarefa::Render => t!("Modo render"),
                };
                self.titulo(titulo, "", "", None);
                escrever(texto, ret(MARGEM, 336.0, UTIL, 16.0), 11.5, NORMAL, &secundario(), Lado::Centro);
            }
            Fase::Escolha => {
                let possivel: u64 = a.opcoes.iter().filter(|o| o.livre()).map(Opcao::tamanho).sum();
                let (valor, resto) = match a.tarefa {
                    Tarefa::Render => (t!("Modo render").into(), ""),
                    Tarefa::Pastas if !a.feitos.is_empty() => (a.texto(a.liberado), t!("na Lixeira")),
                    _ if !a.feitos.is_empty() => (a.texto(a.liberado), t!("liberados")),
                    Tarefa::Ram => (t!("Nada esquecido").into(), ""),
                    Tarefa::Pastas if possivel > 0 => (a.texto(possivel), t!("que dá para tirar daqui")),
                    Tarefa::Pastas => (t!("Nada grande").into(), t!("nos projetos nem em Downloads")),
                    Tarefa::Caches if possivel > 0 => (a.texto(possivel), t!("dá para liberar agora")),
                    Tarefa::Caches if a.tem_escolha() => (t!("Só a Lixeira").into(), ""),
                    Tarefa::Caches => (t!("Nada para limpar").into(), ""),
                };
                self.titulo(&valor, resto, "", None);
                for (y, l) in a.linhas().0 {
                    match l {
                        Linha::Texto(t) => escrever(t, ret(MARGEM, y, UTIL, 16.0), 11.5, NORMAL, &secundario(), Lado::Esq),
                        Linha::Feito(i) => {
                            let (nome, livre) = &a.feitos[i];
                            escrever("✓", ret(MARGEM, y, 16.0, 16.0), 11.5, SEMI, &self.cor(Nivel::Bom), Lado::Esq);
                            escrever(nome, ret(MARGEM + 17.0, y, 215.0, 16.0), 11.5, NORMAL, &rotulo(), Lado::Esq);
                            escrever(&a.texto(*livre), ret(LARGURA - MARGEM - 80.0, y, 80.0, 16.0), 11.5, MEDIO, &rotulo(), Lado::Dir);
                        }
                        Linha::Aviso(i) => {
                            escrever(&a.avisos[i], ret(MARGEM, y, UTIL, 16.0), 11.0, NORMAL, &self.cor(Nivel::Atencao), Lado::Esq)
                        }
                        Linha::Cabeca(t, nota) => {
                            let lt = largura(t, 11.0, SEMI) + 4.0;
                            escrever(t, ret(MARGEM, y + 14.0, lt, 15.0), 11.0, SEMI, &secundario(), Lado::Esq);
                            escrever(nota, ret(MARGEM + lt, y + 15.0, UTIL - lt, 14.0), 10.0, NORMAL, &terciario(), Lado::Dir);
                        }
                        Linha::Opcao(i) => self.opcao(y, &a.opcoes[i]),
                    }
                }
            }
            Fase::Confirmar => self.confirmar(a),
        }
    }

    fn opcao(&self, y: f64, o: &Opcao) {
        let verde = self.cor(Nivel::Bom);
        if o.marcada {
            verde.colorWithAlphaComponent(0.13).setFill();
        } else {
            rotulo().colorWithAlphaComponent(0.05).setFill();
        }
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ret(MARGEM, y, UTIL, 26.0), 7.0, 7.0).fill();
        let caixa = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ret(MARGEM + 7.5, y + 6.0, 14.0, 14.0), 4.0, 4.0);
        if o.marcada {
            verde.setFill();
            caixa.fill();
            let v = NSBezierPath::bezierPath();
            v.moveToPoint(NSPoint::new(MARGEM + 11.0, y + 13.2));
            v.lineToPoint(NSPoint::new(MARGEM + 13.6, y + 15.8));
            v.lineToPoint(NSPoint::new(MARGEM + 18.2, y + 10.2));
            v.setLineWidth(1.8);
            v.setLineCapStyle(NSLineCapStyle::Round);
            v.setLineJoinStyle(NSLineJoinStyle::Round);
            if self.escuro() { NSColor::blackColor() } else { NSColor::whiteColor() }.setStroke();
            v.stroke();
        } else if o.livre() {
            rotulo().colorWithAlphaComponent(0.35).setStroke();
            caixa.setLineWidth(1.2);
            caixa.stroke();
        }
        let fim = LARGURA - MARGEM - 8.0;
        let ld = largura(o.detalhe(), 10.0, NORMAL);
        // Sem caixa de marcar, o nome começa mais perto da borda e tudo fica apagado.
        let (inicio, cor) = if o.livre() { (MARGEM + 30.0, rotulo()) } else { (MARGEM + 9.0, secundario()) };
        let nome = fim - 58.0 - ld - 8.0 - inicio;
        escrever(o.nome(), ret(inicio, y + 5.0, nome, 16.0), 12.0, NORMAL, &cor, Lado::Esq);
        escrever(o.detalhe(), ret(fim - 58.0 - ld - 2.0, y + 6.5, ld + 2.0, 14.0), 10.0, NORMAL, &terciario(), Lado::Dir);
        escrever(&o.valor(), ret(fim - 58.0, y + 5.0, 58.0, 16.0), 12.0, MEDIO, &cor, Lado::Dir);
    }

    fn confirmar(&self, a: &Alivio) {
        let marcadas = || a.opcoes.iter().filter(|o| o.marcada);
        let de = |t: Tipo| marcadas().filter(move |o| matches!(&o.coisa, Coisa::Programa(i) if i.tipo == t));
        let (total, soma) = a.marcado();
        let itens = if total == 1 { t!("1 item").to_string() } else { t!("{} itens", total) };
        let pergunta = match a.tarefa {
            Tarefa::Caches => t!("Apagar {}?", itens),
            Tarefa::Pastas => t!("Mover {} para a Lixeira?", itens),
            Tarefa::Ram | Tarefa::Render => t!("Fechar {}?", itens),
        };
        self.titulo(&pergunta, "", "", None);
        let mut y = 184.0;
        let mut trecho = |titulo: &str, texto: &str| {
            escrever(titulo, ret(MARGEM, y, UTIL, 17.0), 12.5, SEMI, &rotulo(), Lado::Esq);
            paragrafo(texto, ret(MARGEM, y + 19.0, UTIL, 32.0), 11.5, &secundario());
            y += 66.0;
        };
        match de(Tipo::Sessao).count() {
            0 => {}
            n => trecho(
                &if n == 1 { t!("1 sessão do Claude").into() } else { t!("{} sessões do Claude", n) },
                t!("As conversas ficam salvas. Para voltar a uma, rode claude --resume na pasta do projeto."),
            ),
        }
        for o in de(Tipo::Navegador) {
            trecho(o.nome().split(',').next().unwrap_or_default(), t!("Fecha e abre de novo com as mesmas abas. Janela anônima e texto não enviado se perdem."));
        }
        if de(Tipo::Ego).next().is_some() {
            trecho("ego lite", t!("Se algum agente estiver usando uma aba dele agora, o trabalho para."));
        }
        if let Some(o) = de(Tipo::Servidor).next() {
            trecho(o.nome(), t!("A página local sai do ar até você ligar o servidor de novo."));
        }
        let caches: Vec<&str> = marcadas()
            .filter(|o| matches!(&o.coisa, Coisa::Cache(i) if i.tipo == limpeza::Tipo::Cache))
            .map(Opcao::nome)
            .collect();
        if !caches.is_empty() {
            trecho(&caches.join(", "), t!("São cópias que os programas baixam de novo sozinhos. O próximo uso pode demorar mais."));
        }
        let pastas = |t: pastas::Tipo| {
            let nomes = marcadas().filter(|o| matches!(&o.coisa, Coisa::Pasta(i) if i.tipo == t)).map(Opcao::nome);
            Some(nomes.collect::<Vec<_>>().join(", ")).filter(|n| !n.is_empty())
        };
        if let Some(nomes) = pastas(pastas::Tipo::Refaz) {
            trecho(&nomes, t!("Para voltar a mexer no projeto, rode de novo a instalação ou o build. Leva alguns minutos."));
        }
        if let Some(nomes) = pastas(pastas::Tipo::Video) {
            trecho(&nomes, t!("Confira se já publicou ou guardou em outro lugar. Isso não se refaz com um comando."));
        }
        if let Some(nomes) = pastas(pastas::Tipo::Download) {
            trecho(&nomes, t!("Baixados há mais de 30 dias. Se for um instalador, dá para baixar de novo."));
        }
        if a.tarefa == Tarefa::Pastas {
            trecho(&t!("Ocupam {}", gb_disco(soma)), t!("Nada é apagado agora: dá para tirar da Lixeira, e o espaço só volta quando você a esvaziar."));
        }
        if a.tarefa == Tarefa::Caches && caches.len() < total {
            trecho(t!("Lixeira"), t!("Os arquivos somem de vez. O macOS pode pedir permissão para o Respiro usar o Finder."));
        }
        if a.tarefa == Tarefa::Caches && soma > 0 {
            trecho(&t!("Volta para o disco: {}", gb_disco(soma)), t!("Conta só o que não é dividido com outros arquivos."));
        }
    }

    // ---------------------------------------------- servidores e modo render

    fn servidores(&self, s: &Servidores) {
        let Some(lista) = &s.lista else {
            self.titulo(t!("Servidores"), "", "", None);
            return escrever(t!("Procurando portas abertas…"), ret(MARGEM, 336.0, UTIL, 16.0), 11.5, NORMAL, &secundario(), Lado::Centro);
        };
        if lista.is_empty() {
            self.titulo(t!("Nenhum servidor"), "", "", None);
            paragrafo(t!("Quando um projeto estiver no ar neste Mac, ele aparece aqui com a porta, o tempo ligado e a memória."), ret(MARGEM, 184.0, UTIL, 40.0), 11.5, &secundario());
        } else {
            let soma = lista.iter().map(|s| s.item.memoria).sum();
            let n = lista.len();
            self.titulo(&if n == 1 { t!("1 servidor").into() } else { t!("{} servidores", n) }, &t!("usando {}", gb(soma)), "", None);
        }
        let maior = lista.iter().map(|s| s.item.memoria).max().unwrap_or(1).max(1) as f64;
        for (i, x) in lista.iter().take(SERVIDORES).enumerate() {
            let (q, foco) = (linha_do_servidor(i), self.ivars().foco.get() == Some(i));
            let y = q.origin.y;
            let fundo = |l: f64| NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ret(MARGEM, y, l, q.size.height), 9.0, 9.0);
            rotulo().colorWithAlphaComponent(if foco { 0.09 } else { 0.05 }).setFill();
            fundo(UTIL).fill();
            self.cor(Nivel::Bom).colorWithAlphaComponent(if self.escuro() { 0.11 } else { 0.13 }).setFill();
            fundo((UTIL * x.item.memoria as f64 / maior).max(18.0)).fill();
            self.icone("server.rack", 13.0, if x.ligado { Cor::De(Nivel::Bom) } else { Cor::Apagada }, ret(MARGEM + 9.0, y + 10.0, 20.0, 20.0));
            let fim = LARGURA - MARGEM - if foco { 23.0 } else { 9.0 };
            if foco {
                self.icone("chevron.down", 9.0, Cor::Apagada, ret(fim + 4.0, y + 14.0, 13.0, 13.0));
            }
            let inicio = MARGEM + 37.0;
            escrever(&x.projeto, ret(inicio, y + 5.0, fim - inicio - 70.0, 17.0), 12.5, MEDIO, &rotulo(), Lado::Esq);
            let detalhe = match s.saindo {
                Some(pid) if pid == x.item.familia[0].pid => t!("encerrando…").into(),
                _ => t!("{}, há {}", x.ferramenta, tempo(x.idade)) + if x.ligado { t!(", em uso agora") } else { "" },
            };
            escrever(&detalhe, ret(inicio, y + 22.0, fim - inicio - 60.0, 14.0), 10.0, NORMAL, &secundario(), Lado::Esq);
            escrever(&gb(x.item.memoria), ret(fim - 70.0, y + 5.0, 70.0, 17.0), 12.5, MEDIO, &rotulo(), Lado::Dir);
            escrever(&t!("porta {}", x.porta), ret(fim - 70.0, y + 22.0, 70.0, 14.0), 10.0, NORMAL, &secundario(), Lado::Dir);
        }
        if let Some(a) = &s.aviso {
            escrever(a, ret(MARGEM, LISTA_FIM - 10.0, UTIL, 15.0), 11.0, NORMAL, &self.cor(Nivel::Atencao), Lado::Esq);
        }
    }

    fn render(&self, d: &Dados) {
        let Some(r) = &d.render else { return };
        self.titulo(t!("Modo render"), "", &t!("ligado há {}", tempo(r.desde.elapsed().as_secs())), None);
        let (simbolo, cor, texto) = match (&r.agora, r.comecou) {
            _ if r.terminando => ("arrow.triangle.2.circlepath", Cor::Apagada, t!("Abrindo os apps de volta…").into()),
            (Some(nome), _) => ("play.fill", Cor::De(Nivel::Bom), t!("Rodando: {}", nome)),
            (None, Some(_)) => ("clock", Cor::Apagada, t!("Render parado. Sem volta em 2 min, abro tudo.").into()),
            (None, None) => ("clock", Cor::Apagada, t!("Esperando o render começar.").into()),
        };
        rotulo().colorWithAlphaComponent(0.05).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ret(MARGEM, 178.0, UTIL, 40.0), 9.0, 9.0).fill();
        self.icone(simbolo, 13.0, cor, ret(MARGEM + 9.0, 188.0, 20.0, 20.0));
        escrever(&texto, ret(MARGEM + 37.0, 190.0, UTIL - 46.0, 17.0), 12.0, MEDIO, &rotulo(), Lado::Esq);
        paragrafo(t!("O Mac fica acordado até o fim; a tela pode apagar."), ret(MARGEM, 228.0, UTIL, 16.0), 11.0, &secundario());
        let mut y = 258.0;
        for a in &r.avisos {
            escrever(a, ret(MARGEM, y, UTIL, 16.0), 11.0, NORMAL, &self.cor(Nivel::Atencao), Lado::Esq);
            y += 20.0;
        }
        let titulo = if r.fechados.is_empty() { t!("Nenhum app foi fechado") } else { t!("Voltam no fim") };
        escrever(titulo, ret(MARGEM, y, UTIL, 15.0), 11.0, SEMI, &secundario(), Lado::Esq);
        for (i, (nome, app)) in r.fechados.iter().take(8).enumerate() {
            let y = y + 20.0 + 26.0 * i as f64;
            let (_, icone) = self.rosto(&format!("render:{app}"), || (nome.clone(), icone_do_arquivo(Path::new(app))));
            desenhar_icone(&icone, ret(MARGEM + 7.0, y + 3.0, 18.0, 18.0));
            escrever(nome, ret(MARGEM + 32.0, y + 4.0, UTIL - 40.0, 17.0), 12.5, NORMAL, &rotulo(), Lado::Esq);
        }
    }

    // --------------------------------------------------------------- lista

    fn cabeca_da_lista(&self, d: &Dados, titulo: &str, nota: &str) {
        let y = d.aba.lista_y() - 20.0;
        escrever(titulo, ret(MARGEM, y, 220.0, 15.0), 11.0, SEMI, &secundario(), Lado::Esq);
        escrever(nota, ret(LARGURA / 2.0, y + 1.0, LARGURA / 2.0 - MARGEM, 14.0), 10.0, NORMAL, &terciario(), Lado::Dir);
    }

    fn vazio(&self, d: &Dados, texto: &str) {
        let meio = (d.aba.lista_y() + LISTA_FIM) / 2.0;
        escrever(texto, ret(MARGEM, meio - 10.0, UTIL, 16.0), 11.5, NORMAL, &terciario(), Lado::Centro);
    }

    fn lista(&self, d: &Dados, titulo: &str, nota: &str, valor: impl Fn(&Grupo) -> String) {
        self.cabeca_da_lista(d, titulo, nota);
        let ordem = d.maiores();
        let Some(primeiro) = ordem.first() else {
            let medindo = if d.aba == Aba::Rede { !d.rede_pronta } else { !d.ritmo_pronto };
            return self.vazio(d, if medindo { t!("Medindo…") } else { t!("Ninguém usando agora.") });
        };
        let maior = d.medida(primeiro);
        for (i, g) in ordem.into_iter().enumerate() {
            let quantos = if g.processos > 1 { g.processos.to_string() } else { String::new() };
            let (nome, icone) = self.rosto_do_grupo(g);
            self.linha(d.aba.linha(i), i, &nome, &quantos, &valor(g), d.medida(g) / maior, &icone);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn linha(&self, q: NSRect, i: usize, nome: &str, quantos: &str, valor: &str, parte: f64, icone: &NSImage) {
        let y = q.origin.y;
        let l = UTIL * parte.clamp(0.0, 1.0);
        let foco = self.ivars().foco.get() == Some(i);
        if foco {
            rotulo().colorWithAlphaComponent(0.07).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, 7.0, 7.0).fill();
        }
        self.cor(Nivel::Bom).colorWithAlphaComponent(if self.escuro() { 0.11 } else { 0.13 }).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ret(MARGEM, y, l.max(14.0), q.size.height), 7.0, 7.0).fill();

        desenhar_icone(icone, ret(MARGEM + 7.0, y + 4.5, 18.0, 18.0));
        let x = MARGEM + 32.0;
        let ln = largura(nome, 12.5, NORMAL).min(186.0);
        escrever(nome, ret(x, y + 5.0, ln + 3.0, 17.0), 12.5, NORMAL, &rotulo(), Lado::Esq);
        escrever(quantos, ret(x + ln + 7.0, y + 7.0, 40.0, 14.0), 10.0, NORMAL, &terciario(), Lado::Esq);
        // Com o mouse em cima, a seta avisa que a linha abre um menu.
        let fim = LARGURA - MARGEM - if foco { 21.0 } else { 7.0 };
        if foco {
            self.icone("chevron.down", 9.0, Cor::Apagada, ret(fim + 3.0, y + 7.0, 13.0, 13.0));
        }
        escrever(valor, ret(fim - 90.0, y + 5.0, 90.0, 17.0), 12.5, MEDIO, &rotulo(), Lado::Dir);
    }

    fn rosto_do_grupo(&self, g: &Grupo) -> Rosto {
        self.rosto(&g.nome, || match &g.app {
            Some(app) => (nome_do_app(app), icone_do_arquivo(app)),
            None if g.nome == SISTEMA => (g.nome.clone(), simbolo("apple.logo", 12.0, Some(&secundario()))),
            None => (g.nome.clone(), simbolo("terminal.fill", 12.0, Some(&secundario()))),
        })
    }

    /// App dono de uma pasta de cache, quando dá para descobrir.
    fn rosto_do_cache(&self, pasta: &str) -> Rosto {
        self.rosto(&format!("cache:{pasta}"), || {
            let (id, paginas) = match pasta {
                "BraveSoftware" => ("com.brave.Browser", true),
                "Google" => ("com.google.Chrome", true),
                "Microsoft Edge" => ("com.microsoft.edgemac", true),
                "Citro Labs" => ("ego lite", false),
                _ => (pasta, false),
            };
            let nome = |app: &Path| match nome_do_app(app) {
                n if paginas => t!("{} (páginas)", n),
                n if pasta == "com.brave.Browser" => n + " (app)",
                n => n,
            };
            match achar_app(id) {
                Some(app) => (nome(&app), icone_do_arquivo(&app)),
                None => (pasta.to_string(), simbolo("folder.fill", 12.0, Some(&secundario()))),
            }
        })
    }

    fn rosto(&self, chave: &str, criar: impl FnOnce() -> Rosto) -> Rosto {
        self.ivars().rostos.borrow_mut().entry(chave.into()).or_insert_with(criar).clone()
    }
}

/// Quantos servidores cabem na tela.
pub const SERVIDORES: usize = 7;

fn linha_do_servidor(i: usize) -> NSRect {
    ret(MARGEM, 178.0 + 45.0 * i as f64, UTIL, 41.0)
}

// ------------------------------------------------------------------ gráfico

/// Posição (0 a 1) e valor dos últimos 5 minutos, até a borda direita.
fn cinco_minutos(d: &Dados, serie: usize) -> Vec<Vec<(f64, f64)>> {
    let mut v: Vec<_> = d.historico.iter().map(|p| (1.0 - p.quando.elapsed().as_secs_f64() / JANELA_HISTORICO, p.uso[serie])).collect();
    if v.len() < 2 {
        return Vec::new();
    }
    // A leitura mais nova pode ter até um intervalo de idade; a linha vai até a borda.
    v.push((1.0, v[v.len() - 1].1));
    vec![v]
}

/// O dia inteiro, em blocos de 4 minutos com o maior valor de cada um. Um intervalo sem registro
/// (Mac dormindo) separa a linha em trechos, em vez de inventar o que houve no meio.
fn trechos_do_dia(diario: &Diario, serie: usize, agora: u32) -> Vec<Vec<(f64, f64)>> {
    let mut trechos: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut ultimo = 0;
    for m in diario.minutos.iter().filter(|m| m.quando <= agora && m.quando + DIA > agora) {
        let bloco = m.quando / 4;
        let ponto = (1.0 - (agora - m.quando) as f64 / DIA as f64, m.uso[serie] as f64);
        match trechos.last_mut() {
            Some(t) if bloco == ultimo => {
                let fim = t.len() - 1;
                t[fim].1 = t[fim].1.max(ponto.1);
            }
            Some(t) if bloco <= ultimo + 2 => t.push(ponto),
            _ => trechos.push(vec![ponto]),
        }
        ultimo = bloco;
    }
    // Um ponto sozinho não vira linha; ganha a largura do próprio bloco.
    for t in trechos.iter_mut().filter(|t| t.len() == 1) {
        t.push(((t[0].0 + 4.0 / DIA as f64).min(1.0), t[0].1));
    }
    trechos
}

/// Hora e minuto no fuso do Mac.
fn hora_local(minuto: u32) -> (i32, i32) {
    let t = minuto as libc::time_t * 60;
    unsafe {
        let mut q: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut q);
        (q.tm_hour, q.tm_min)
    }
}

fn resumo_do_minuto(d: &Dados, m: &Minuto) -> String {
    let u = m.uso.map(f64::from);
    let watts = |w: f64| numero(format!("{w:.1} W"));
    let dono = |qual: usize, valor: &dyn Fn(f64) -> String| {
        d.diario.dono(m, qual).map_or(String::new(), |(nome, v)| format!("   {nome}, {}", valor(v as f64)))
    };
    match d.aba {
        Aba::Ram => {
            let aperto = ["", t!("apertada"), t!("no limite")][m.pressao.min(2) as usize];
            let espaco = if aperto.is_empty() { "" } else { " " };
            format!("{:.0}%{espaco}{aperto}{}", u[0], dono(D_MEMORIA, &|v| gb(v as u64)))
        }
        Aba::Cpu => format!("{:.0}%{}", u[1], dono(D_CPU, &porcento)),
        Aba::Gpu => format!("{:.0}%", u[2]),
        Aba::Disco => t!("lendo {}, gravando {}", ritmo(u[S_LEITURA]), ritmo(u[S_LEITURA + 1])),
        Aba::Rede => t!("recebendo {}, enviando {}", ritmo(u[S_DESCE]), ritmo(u[S_DESCE + 1])),
        Aba::Bateria => format!("{}{}", watts(u[S_WATTS]), dono(D_WATTS, &watts)),
    }
}

pub fn area_do_cartao(i: usize) -> NSRect {
    ret(MARGEM + (CARTAO_L + VAO) * i as f64, CARTAO_Y, CARTAO_L, CARTAO_A)
}

// ------------------------------------------------------------------ números

/// Memória em base 1024, como no Monitor de Atividade.
pub fn gb(b: u64) -> String {
    let mb = b as f64 / 1048576.0;
    if mb < 1000.0 { numero(format!("{mb:.0} MB")) } else { numero(format!("{:.1} GB", mb / 1024.0)) }
}

fn gb_inteiro(b: u64) -> String {
    numero(format!("{:.0} GB", b as f64 / (1u64 << 30) as f64))
}

/// Disco em base 1000, como no Finder.
pub fn gb_disco(b: u64) -> String {
    let mb = b as f64 / 1e6;
    if mb < 1000.0 {
        numero(format!("{mb:.0} MB"))
    } else if mb < 100_000.0 {
        numero(format!("{:.1} GB", mb / 1000.0))
    } else {
        gb_disco_inteiro(b)
    }
}

fn gb_disco_inteiro(b: u64) -> String {
    numero(format!("{:.0} GB", b as f64 / 1e9))
}

/// Bytes por segundo, em base 1000, como nos medidores de internet.
pub fn ritmo(b: f64) -> String {
    match b {
        b if b < 999_500.0 => numero(format!("{:.0} KB/s", b / 1e3)),
        b if b < 9_950_000.0 => numero(format!("{:.1} MB/s", b / 1e6)),
        b => numero(format!("{:.0} MB/s", b / 1e6)),
    }
}

fn graus(g: Option<f64>) -> String {
    g.map_or("–".into(), |g| format!("{g:.0} °C"))
}

fn duracao(segundos: u64) -> String {
    match (segundos / 86400, segundos / 3600 % 24, segundos / 60 % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, 0, _) => t!("1 dia").into(),
        (d, 0, _) => t!("{} dias", d),
        (d, h, _) => t!("{} d {} h", d, h),
    }
}

fn porcento(v: f64) -> String {
    if v < 10.0 { numero(format!("{v:.1}%")) } else { format!("{v:.0}%") }
}

// ------------------------------------------------------------------ desenho

const NORMAL: f64 = 0.0;
const MEDIO: f64 = 0.23;
const SEMI: f64 = 0.3;

enum Lado {
    Esq,
    Dir,
    Centro,
}

pub fn ret(x: f64, y: f64, l: f64, a: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(l, a))
}

fn rotulo() -> Retained<NSColor> {
    NSColor::labelColor()
}

fn secundario() -> Retained<NSColor> {
    NSColor::secondaryLabelColor()
}

fn terciario() -> Retained<NSColor> {
    // O tom terciário do macOS some sobre o vidro escuro.
    rotulo().colorWithAlphaComponent(0.45)
}

fn atributos(
    tamanho: f64,
    peso: f64,
    cor: &NSColor,
    lado: Lado,
) -> Retained<NSDictionary<NSAttributedStringKey, AnyObject>> {
    let fonte = NSFont::monospacedDigitSystemFontOfSize_weight(tamanho, peso);
    let par = NSMutableParagraphStyle::new();
    par.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    par.setAlignment(match lado {
        Lado::Esq => NSTextAlignment::Left,
        Lado::Dir => NSTextAlignment::Right,
        Lado::Centro => NSTextAlignment::Center,
    });
    let cor: Retained<AnyObject> = cor.retain().into();
    unsafe {
        NSDictionary::from_retained_objects(
            &[NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName],
            &[fonte.into(), cor, par.into()],
        )
    }
}

fn escrever(texto: &str, q: NSRect, tamanho: f64, peso: f64, cor: &NSColor, lado: Lado) {
    // Tradução comprida demais para o lugar: aparece ao gerar as fotos.
    #[cfg(feature = "oficina")]
    if largura(texto, tamanho, peso) > q.size.width.ceil() + 0.5 {
        eprintln!("cortado ({:.0} em {:.0}): {texto}", largura(texto, tamanho, peso), q.size.width);
    }
    unsafe {
        NSString::from_str(texto).drawInRect_withAttributes(q, Some(&atributos(tamanho, peso, cor, lado)))
    }
}

/// Texto que quebra em várias linhas.
fn paragrafo(texto: &str, q: NSRect, tamanho: f64, cor: &NSColor) {
    let a = atributos(tamanho, NORMAL, cor, Lado::Esq);
    let a = NSMutableDictionary::dictionaryWithDictionary(&a);
    let par: Retained<AnyObject> = NSMutableParagraphStyle::new().into();
    unsafe {
        a.setObject_forKey(&par, ProtocolObject::from_ref(NSParagraphStyleAttributeName));
        #[cfg(feature = "oficina")]
        {
            let area = NSSize::new(q.size.width, 1000.0);
            let modo = NSStringDrawingOptions::UsesLineFragmentOrigin;
            let a = NSString::from_str(texto).boundingRectWithSize_options_attributes_context(area, modo, Some(&a), None).size.height;
            if a > q.size.height + 1.0 {
                eprintln!("cortado ({a:.0} em {:.0} de altura): {texto}", q.size.height);
            }
        }
        NSString::from_str(texto).drawInRect_withAttributes(q, Some(&a));
    }
}

fn largura(texto: &str, tamanho: f64, peso: f64) -> f64 {
    let a = atributos(tamanho, peso, &rotulo(), Lado::Esq);
    unsafe { NSString::from_str(texto).sizeWithAttributes(Some(&a)).width.ceil() }
}

fn bolinha(x: f64, y: f64, lado: f64, cor: &NSColor) {
    cor.setFill();
    NSBezierPath::bezierPathWithOvalInRect(ret(x, y - lado / 2.0 + 0.5, lado, lado)).fill();
}

/// Anel que começa no topo e anda no sentido do relógio (na view invertida, ângulo crescente).
fn anel(cx: f64, cy: f64, raio: f64, grossura: f64, parte: f64, cor: &NSColor) {
    let p = parte.clamp(0.0, 1.0);
    if p <= 0.0 {
        return;
    }
    let c = NSBezierPath::bezierPath();
    c.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(NSPoint::new(cx, cy), raio, -90.0, -90.0 + 360.0 * p);
    c.setLineWidth(grossura);
    c.setLineCapStyle(if p < 1.0 { NSLineCapStyle::Round } else { NSLineCapStyle::Butt });
    cor.setStroke();
    c.stroke();
}

/// Nome como o Finder mostra, já traduzido ("Weather" vira "Tempo").
fn nome_do_app(p: &Path) -> String {
    let nome = NSFileManager::defaultManager().displayNameAtPath(&NSString::from_str(&p.to_string_lossy())).to_string();
    nome.trim_end_matches(".app").to_string()
}

/// Procura pelo identificador e, se não achar, por um app em Aplicativos com o mesmo nome.
fn achar_app(id: &str) -> Option<PathBuf> {
    let achado = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(id))
        .and_then(|u| u.path())
        .map(|p| PathBuf::from(p.to_string()));
    achado.or_else(|| {
        let nome = id.rsplit('.').next()?;
        let app = Path::new("/Applications").join(format!("{nome}.app"));
        // O disco do Mac não diferencia maiúsculas; canonicalize devolve o nome certo.
        app.canonicalize().ok()
    })
}

fn icone_do_arquivo(p: &Path) -> Retained<NSImage> {
    NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(&p.to_string_lossy()))
}

/// Desenha centralizado, sem deformar e sem ampliar os símbolos.
fn desenhar_icone(img: &NSImage, q: NSRect) {
    let t = img.size();
    if t.width <= 0.0 || t.height <= 0.0 {
        return;
    }
    let e = (q.size.width / t.width).min(q.size.height / t.height).min(1.0);
    let (l, a) = (t.width * e, t.height * e);
    let destino = ret(q.origin.x + (q.size.width - l) / 2.0, q.origin.y + (q.size.height - a) / 2.0, l, a);
    unsafe {
        img.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            destino,
            NSRect::ZERO,
            NSCompositingOperation::SourceOver,
            1.0,
            true,
            None,
        );
    }
}

/// Um medidor na barra de menus.
#[derive(Clone, PartialEq, Debug)]
pub struct NaBarra {
    pub aba: Option<Aba>,
    desenho: &'static str,
    /// Porcentagem; na rede, bytes por segundo.
    valor: f64,
    pub nivel: Nivel,
}

impl NaBarra {
    fn texto(&self) -> String {
        match self.aba {
            None => String::new(),
            Some(Aba::Rede) => ritmo(self.valor),
            Some(_) => format!("{}%", self.valor),
        }
    }

    /// Mudou o bastante para valer um desenho novo? CPU, GPU e rede balançam o tempo todo.
    pub fn mudou(&self, antes: &Self) -> bool {
        let folga = match self.aba {
            Some(Aba::Cpu | Aba::Gpu) => 4.0,
            Some(Aba::Rede) => 50e3 + 0.2 * antes.valor,
            _ => 1.0,
        };
        (self.aba, self.desenho, self.nivel) != (antes.aba, antes.desenho, antes.nivel) || (self.valor - antes.valor).abs() > folga
    }
}

/// Resumo por extenso: "RAM 76%, CPU 20%". Vai na dica e no VoiceOver.
pub fn descrever(medidores: &[NaBarra]) -> String {
    let v: Vec<String> = medidores.iter().filter_map(|m| Some(format!("{} {}", m.aba?.nome(), m.texto()))).collect();
    if v.is_empty() { "Respiro".into() } else { format!("Respiro: {}", v.join(", ")) }
}

/// Imagem da barra: o símbolo e o número de cada medidor. Com tudo bem ela é um "modelo", que o
/// macOS pinta conforme o tema da barra; no aperto, só o medidor afetado ganha cor.
pub fn icone_da_barra(medidores: Vec<NaBarra>) -> Retained<NSImage> {
    const CORPO: f64 = 12.5;
    const VAO: f64 = 9.0;
    let descricao = descrever(&medidores);
    let calmo = medidores.iter().all(|m| m.nivel == Nivel::Bom);
    let mut x = 0.0;
    let itens: Vec<(NaBarra, f64, f64)> = medidores
        .into_iter()
        .map(|m| {
            let icone = simbolo(m.desenho, 13.0, None).size().width;
            // Largura mínima, para os vizinhos não andarem a cada mudança de número.
            let texto = match m.aba {
                None => 0.0,
                Some(Aba::Rede) => 4.0 + largura(&m.texto(), CORPO, MEDIO).max(largura(&ritmo(888e3), CORPO, MEDIO)),
                Some(_) => 4.0 + largura(&m.texto(), CORPO, MEDIO).max(largura("88%", CORPO, MEDIO)),
            };
            let inicio = x;
            x += icone + texto + VAO;
            (m, inicio, icone)
        })
        .collect();
    let desenho = block2::RcBlock::new(move |_q: NSRect| {
        for (m, x, icone) in &itens {
            let cor = match m.nivel {
                _ if calmo => NSColor::blackColor(),
                Nivel::Bom => rotulo(),
                Nivel::Atencao => NSColor::systemOrangeColor(),
                Nivel::Ruim => NSColor::systemRedColor(),
            };
            desenhar_icone(&simbolo(m.desenho, 13.0, Some(&cor)), ret(*x, 0.0, *icone, 18.0));
            escrever(&m.texto(), ret(x + icone + 4.0, 1.5, 120.0, 16.0), CORPO, MEDIO, &cor, Lado::Esq);
        }
        objc2::runtime::Bool::YES
    });
    let img = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new((x - VAO).max(1.0), 18.0), true, &desenho);
    img.setTemplate(calmo);
    if !calmo {
        // As cores dependem do tema da barra, que muda com o papel de parede.
        img.setCacheMode(NSImageCacheMode::Never);
    }
    img.setAccessibilityDescription(Some(&NSString::from_str(&descricao)));
    img
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn numeros_em_portugues() {
        assert_eq!(gb(6_700_000_000), "6,2 GB");
        assert_eq!(gb(380_000_000), "362 MB");
        assert_eq!(gb_disco(4_655_468_544), "4,7 GB");
        assert_eq!(gb_disco(245_107_195_904), "245 GB");
        assert_eq!(porcento(4.25), "4,2%");
        assert_eq!(porcento(36.7), "37%");
        assert_eq!(["0 KB/s", "340 KB/s", "1,2 MB/s", "48 MB/s"], [20.0, 340e3, 1.23e6, 48.2e6].map(ritmo));
        assert_eq!(["5 min", "2 h", "4 h 40 min", "1 dia", "3 d 2 h"], [330, 7200, 16_800, 86_500, 266_500].map(duracao));
    }

    #[test]
    fn dia_separa_o_que_ficou_sem_registro() {
        let mut d = Diario::default();
        // 40 minutos seguidos, uma hora dormindo e mais 8 minutos.
        for q in (4000..4040).chain(4100..4108) {
            let v = if q == 4002 { 90.0 } else { 10.0 };
            d.anotar(q, [v; 8], 0, [None, None, None]);
        }
        let t = trechos_do_dia(&d, 0, 4110);
        assert_eq!(t.iter().map(Vec::len).collect::<Vec<_>>(), [10, 2]);
        // O pico de um minuto não some dentro do bloco.
        assert_eq!(t[0][0].1, 90.0);
        assert!(t.iter().flatten().all(|p| (0.0..=1.0).contains(&p.0)));
        assert!(trechos_do_dia(&d, 0, 4110 + DIA).is_empty());
    }

    #[test]
    fn ram_cheia_sem_pressao_nao_alarma() {
        let mut d = Dados::default();
        d.memoria = Memoria { total: 8, usada: 8, ..Default::default() };
        d.disco = Disco { total: 100, livre: 50 };
        assert!(d.nivel(Aba::Ram) == Nivel::Bom);
        assert_eq!(d.resumo().0, "Tudo tranquilo");
        d.disco.livre = 2;
        assert_eq!(d.resumo().0, "Disco quase cheio");
    }
}
