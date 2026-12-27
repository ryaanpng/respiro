//! Liberar disco: só apaga caches de uma lista fixa, que os programas baixam de novo sozinhos,
//! e só quando ninguém está usando. A Lixeira é esvaziada pelo Finder.
//!
//! Ficam de fora de propósito, mesmo parecendo cache: fotos e áudios de apps de conversa,
//! modelos de voz e de IA (whisper, huggingface), histórico de projetos (hyperframes), _npx
//! (ferramentas em uso por agentes) e atualizações de apps à espera.

use std::ffi::{CString, OsStr};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::leituras::{argumentos, caminho, pids};

const MINIMO: u64 = 5_000_000;
const RESTO: &str = ".respiro-apagar-";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Cache,
    /// Cache bom de limpar, mas com o programa aberto.
    EmUso,
    Lixeira,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub tipo: Tipo,
    pub nome: &'static str,
    pub detalhe: String,
    /// O que volta de verdade para o disco. Zero quando o macOS não deixa medir (Lixeira).
    pub tamanho: u64,
    pastas: Vec<PathBuf>,
    donos: &'static [&'static str],
}

#[cfg(feature = "oficina")]
impl Item {
    pub fn exemplo(tipo: Tipo, nome: &'static str, detalhe: &str, tamanho: u64) -> Self {
        Self { tipo, nome, detalhe: detalhe.into(), tamanho, pastas: vec![], donos: &[] }
    }
}

#[derive(Default)]
pub struct Resultado {
    pub feitos: Vec<(&'static str, u64)>,
    pub avisos: Vec<String>,
}

enum Onde {
    /// Estas pastas, inteiras.
    Pastas(&'static [&'static str]),
    /// Navegador: só as pastas "Cache" e "Code Cache" de cada perfil.
    Navegador(&'static str),
}

/// Nome, explicação curta, onde fica e trechos que denunciam o dono trabalhando.
type Regra = (&'static str, fn() -> &'static str, Onde, &'static [&'static str]);

const LISTA: &[Regra] = &[
    ("Brave", || t!("páginas visitadas"), Onde::Navegador("Library/Caches/BraveSoftware/Brave-Browser"), &["/Brave Browser.app/"]),
    ("Chrome", || t!("páginas visitadas"), Onde::Navegador("Library/Caches/Google/Chrome"), &["/Google Chrome.app/"]),
    ("Edge", || t!("páginas visitadas"), Onde::Navegador("Library/Caches/Microsoft Edge"), &["/Microsoft Edge.app/"]),
    ("Vivaldi", || t!("páginas visitadas"), Onde::Navegador("Library/Caches/Vivaldi"), &["/Vivaldi.app/"]),
    ("ego lite", || t!("páginas visitadas"), Onde::Navegador("Library/Caches/Citro Labs/ego lite"), &["/ego lite.app/"]),
    (
        "Codex",
        || t!("páginas visitadas"),
        Onde::Navegador("Library/Caches/Codex"),
        &["/Codex.app/Contents/MacOS/", "/Codex.app/Contents/Frameworks/", "/ChatGPT.app/Contents/MacOS/", "/ChatGPT.app/Contents/Frameworks/"],
    ),
    ("uv", || t!("pacotes de Python"), Onde::Pastas(&[".cache/uv"]), &["/bin/uv"]),
    ("pip", || t!("pacotes de Python"), Onde::Pastas(&["Library/Caches/pip"]), &["/bin/pip", "-m pip"]),
    ("npm", || t!("pacotes de Node"), Onde::Pastas(&[".npm/_cacache"]), &["npm install", "npm ci", "npm i ", "npm update"]),
    ("node-gyp", || t!("pacotes de Node"), Onde::Pastas(&["Library/Caches/node-gyp"]), &["node-gyp"]),
    ("Homebrew", || t!("instaladores"), Onde::Pastas(&["Library/Caches/Homebrew/downloads"]), &["/bin/brew", "/brew.rb"]),
    ("Rust", || t!("bibliotecas"), Onde::Pastas(&[".cargo/registry/src", ".cargo/registry/cache"]), &["/bin/cargo", "/bin/rustc"]),
];

pub fn casa() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

// -------------------------------------------------------------- planejar

pub fn planejar(casa: &Path) -> Vec<Item> {
    let uso = Uso::ler();
    let mut itens: Vec<Item> = std::thread::scope(|s| {
        let medidas: Vec<_> = LISTA.iter().map(|r| s.spawn(|| medir(casa, r, uso.as_ref()))).collect();
        medidas.into_iter().filter_map(|m| m.join().ok()?).collect()
    });
    itens.sort_by_key(|i| (i.tipo == Tipo::EmUso, std::cmp::Reverse(i.tamanho)));
    itens.extend(lixeira(casa));
    itens
}

fn medir(casa: &Path, (nome, detalhe, onde, donos): &Regra, uso: Option<&Uso>) -> Option<Item> {
    let mut pastas = match onde {
        Onde::Pastas(p) => p.iter().map(|p| casa.join(p)).collect(),
        Onde::Navegador(base) => {
            let mut achadas = Vec::new();
            procurar(&casa.join(base), 4, &mut achadas);
            achadas
        }
    };
    pastas.retain(|p| confiavel(casa, p));
    // Sobras de uma limpeza interrompida no meio.
    let sobras: Vec<PathBuf> = pastas.iter().filter_map(|p| p.parent()).flat_map(sobras_em).collect();
    pastas.extend(sobras);
    pastas.sort();
    pastas.dedup();
    let tamanho = pastas.iter().map(|p| tamanho_real(p)).sum();
    // Sem conseguir ver quem usa a pasta, trata como em uso.
    let em_uso = uso.is_none_or(|u| u.usa(&pastas, donos));
    let (tipo, detalhe) = if em_uso { (Tipo::EmUso, t!("aberto")) } else { (Tipo::Cache, detalhe()) };
    (tamanho >= MINIMO).then(|| Item { tipo, nome, detalhe: detalhe.into(), tamanho, pastas, donos })
}

fn procurar(pasta: &Path, fundo: usize, achadas: &mut Vec<PathBuf>) {
    let Ok(itens) = std::fs::read_dir(pasta) else { return };
    for i in itens.flatten().filter(|i| i.file_type().is_ok_and(|t| t.is_dir())) {
        if i.file_name() == "Cache" || i.file_name() == "Code Cache" {
            achadas.push(i.path());
        } else if fundo > 1 {
            procurar(&i.path(), fundo - 1, achadas);
        }
    }
}

fn sobras_em(pai: &Path) -> Vec<PathBuf> {
    let Ok(itens) = std::fs::read_dir(pai) else { return Vec::new() };
    itens.flatten().filter(|i| i.file_name().to_string_lossy().starts_with(RESTO)).map(|i| i.path()).collect()
}

/// Pasta de verdade, dentro da pasta pessoal e sem atalho no caminho que leve a outro lugar.
fn confiavel(casa: &Path, pasta: &Path) -> bool {
    let (Ok(casa_real), Ok(real), Ok(dentro)) = (casa.canonicalize(), pasta.canonicalize(), pasta.strip_prefix(casa)) else {
        return false;
    };
    dentro.components().count() >= 2 && real == casa_real.join(dentro) && real.is_dir()
}

/// Quanto voltaria para o disco. O tamanho comum engana: o uv, por exemplo, divide os mesmos
/// blocos com os projetos (cópias do APFS), e apagar um lado não libera nada.
pub fn tamanho_real(raiz: &Path) -> u64 {
    // Um arquivo sozinho, como um vídeo.
    if let Ok(m) = std::fs::symlink_metadata(raiz)
        && m.is_file()
    {
        return blocos_proprios(raiz).unwrap_or(m.blocks() * 512);
    }
    let mut soma = 0;
    let mut fila = vec![raiz.to_path_buf()];
    // Em u64 para o endereço sair alinhado, como o kernel espera.
    let mut espaco = vec![0u64; 16 * 1024];
    while let Some(pasta) = fila.pop() {
        // Uma pasta que não deixa ler fica de fora da conta.
        let _ = ler_em_lote(&pasta, &mut espaco, |nome, e_pasta, ligacoes, proprios| {
            if e_pasta {
                fila.push(pasta.join(nome));
            } else if ligacoes == 1 {
                soma += proprios.or_else(|| blocos_proprios(&pasta.join(nome))).unwrap_or(0);
            }
        });
    }
    soma
}

/// Lê uma pasta inteira com poucas chamadas ao macOS, em vez de duas por arquivo: numa
/// node_modules são dezenas de milhares. Entrega nome, se é pasta, ligações e blocos próprios.
fn ler_em_lote(pasta: &Path, espaco: &mut [u64], mut cada: impl FnMut(&OsStr, bool, u32, Option<u64>)) -> Option<()> {
    let aberta = std::fs::File::open(pasta).ok()?;
    let mut pedido: libc::attrlist = unsafe { zeroed() };
    pedido.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
    pedido.commonattr = libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_NAME | libc::ATTR_CMN_OBJTYPE;
    pedido.fileattr = libc::ATTR_FILE_LINKCOUNT;
    pedido.forkattr = ATTR_CMNEXT_PRIVATESIZE;
    loop {
        let opcoes = (libc::FSOPT_NOFOLLOW | FSOPT_ATTR_CMN_EXTENDED) as u64;
        let n = unsafe {
            libc::getattrlistbulk(aberta.as_raw_fd(), (&raw mut pedido).cast(), espaco.as_mut_ptr().cast(), size_of_val(espaco), opcoes)
        };
        if n <= 0 {
            return (n == 0).then_some(());
        }
        let bytes = unsafe { std::slice::from_raw_parts(espaco.as_ptr().cast::<u8>(), size_of_val(espaco)) };
        let mut inicio = 0;
        for _ in 0..n {
            let u32_em = |p: usize| Some(u32::from_ne_bytes(bytes.get(p..p + 4)?.try_into().ok()?));
            let tamanho = u32_em(inicio)? as usize;
            // Depois do tamanho, cinco grupos dizem quais atributos vieram; o resto segue na ordem.
            let veio = |grupo: usize| u32_em(inicio + 4 + 4 * grupo);
            let nome_em = inicio + 24;
            let (desvio, comprimento) = (u32_em(nome_em)? as usize, u32_em(nome_em + 4)? as usize);
            let nome = bytes.get(nome_em + desvio..nome_em + desvio + comprimento.saturating_sub(1))?;
            let e_pasta = u32_em(nome_em + 8)? == 2;
            let mut p = nome_em + 12;
            let mut ligacoes = 1;
            if veio(3)? & libc::ATTR_FILE_LINKCOUNT != 0 {
                ligacoes = u32_em(p)?;
                p += 4;
            }
            let proprios = (veio(4)? & ATTR_CMNEXT_PRIVATESIZE != 0).then(|| bytes.get(p..p + 8)).flatten();
            let proprios = proprios.map(|b| i64::from_ne_bytes(b.try_into().unwrap_or_default()).max(0) as u64);
            cada(OsStr::from_bytes(nome), e_pasta, ligacoes, proprios);
            inicio += tamanho;
        }
    }
}

const ATTR_CMNEXT_PRIVATESIZE: u32 = 0x8;
const FSOPT_ATTR_CMN_EXTENDED: u32 = 0x20;

fn blocos_proprios(arquivo: &Path) -> Option<u64> {
    #[repr(C, packed)]
    struct Resposta {
        tamanho: u32,
        proprios: i64,
    }
    let nome = CString::new(arquivo.as_os_str().as_bytes()).ok()?;
    unsafe {
        let mut pedido: libc::attrlist = zeroed();
        pedido.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
        pedido.forkattr = ATTR_CMNEXT_PRIVATESIZE;
        let mut r: Resposta = zeroed();
        let opcoes = libc::FSOPT_NOFOLLOW | FSOPT_ATTR_CMN_EXTENDED;
        let erro = libc::getattrlist(nome.as_ptr(), (&raw mut pedido).cast(), (&raw mut r).cast(), size_of::<Resposta>(), opcoes);
        (erro == 0 && r.tamanho as usize == size_of::<Resposta>()).then_some(r.proprios.max(0) as u64)
    }
}

/// Retrato de quem está rodando e de quais arquivos estão abertos.
pub struct Uso {
    programas: Vec<String>,
    abertos: String,
}

impl Uso {
    pub fn ler() -> Option<Self> {
        let eu = unsafe { libc::getuid() }.to_string();
        let saida = Command::new("/usr/sbin/lsof").args(["-nP", "-u", &eu, "-Fn"]).output().ok()?;
        let abertos = String::from_utf8_lossy(&saida.stdout).into_owned();
        let este = std::process::id() as i32;
        let ler = |p: i32| Some(format!("{} {}", caminho(p)?, argumentos(p)));
        let programas = pids().into_iter().filter(|p| *p != este).filter_map(ler).collect();
        (!abertos.is_empty()).then_some(Self { programas, abertos })
    }

    /// Alguém está com esta pasta, ou algo dentro dela, aberto.
    pub fn aberto_em(&self, pasta: &Path) -> bool {
        let pasta = pasta.to_string_lossy();
        let dentro = |l: &str| l.strip_prefix('n').and_then(|c| c.strip_prefix(&*pasta)).is_some_and(|r| r.is_empty() || r.starts_with('/'));
        self.abertos.lines().any(dentro)
    }

    pub fn usa(&self, pastas: &[PathBuf], donos: &[&str]) -> bool {
        self.programas.iter().any(|p| donos.iter().any(|d| p.contains(d)))
            || pastas.iter().any(|pasta| {
                let pasta = pasta.to_string_lossy();
                self.programas.iter().any(|p| p.contains(&*pasta)) || self.abertos.contains(&*pasta)
            })
    }
}

// --------------------------------------------------------------- apagar

pub fn apagar(casa: &Path, itens: Vec<Item>) -> Resultado {
    let mut r = Resultado::default();
    // Confere de novo: a lista pode ter ficado minutos na tela.
    let uso = Uso::ler();
    for item in itens {
        if item.tipo == Tipo::Lixeira {
            match esvaziar_lixeira(casa) {
                Ok(livre) => r.feitos.push((item.nome, livre)),
                Err(aviso) => r.avisos.push(aviso),
            }
            continue;
        }
        if item.tipo != Tipo::Cache || uso.as_ref().is_none_or(|u| u.usa(&item.pastas, item.donos)) {
            r.avisos.push(t!("{} está em uso e ficou como estava.", item.nome));
            continue;
        }
        let (mut livre, mut falhou) = (0, false);
        for pasta in item.pastas.iter().filter(|p| confiavel(casa, p)) {
            let antes = tamanho_real(pasta);
            match remover(pasta) {
                Ok(()) => livre += antes,
                Err((onde, _)) => {
                    falhou = true;
                    livre += antes.saturating_sub(tamanho_real(&onde));
                }
            }
        }
        if falhou {
            r.avisos.push(t!("Uma parte do cache de {} não saiu.", item.nome));
        }
        if livre > 0 {
            r.feitos.push((item.nome, livre));
        }
    }
    r
}

/// Primeiro tira a pasta do lugar, de uma vez só, e depois apaga: assim nenhum programa
/// encontra um cache pela metade.
fn remover(pasta: &Path) -> Result<(), (PathBuf, io::Error)> {
    let nome = pasta.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let fora = if nome.starts_with(RESTO) {
        pasta.to_path_buf()
    } else {
        let instante = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
        let fora = pasta.with_file_name(format!("{RESTO}{instante}"));
        std::fs::rename(pasta, &fora).map_err(|e| (pasta.to_path_buf(), e))?;
        fora
    };
    std::fs::remove_dir_all(&fora).map_err(|e| (fora, e))
}

// -------------------------------------------------------------- Lixeira

/// O macOS não deixa um app comum listar a Lixeira, mas o contador de itens da pasta é público.
fn itens_na_lixeira(casa: &Path) -> u64 {
    std::fs::symlink_metadata(casa.join(".Trash")).map_or(0, |m| m.nlink().saturating_sub(2))
}

fn lixeira(casa: &Path) -> Option<Item> {
    let n = itens_na_lixeira(casa);
    (n > 0).then(|| Item {
        tipo: Tipo::Lixeira,
        nome: t!("Lixeira"),
        detalhe: if n == 1 { t!("1 item").into() } else { t!("{} itens", n) },
        tamanho: tamanho_real(&casa.join(".Trash")),
        pastas: Vec::new(),
        donos: &[],
    })
}

fn esvaziar_lixeira(casa: &Path) -> Result<u64, String> {
    // O Finder sempre esvazia a Lixeira de verdade; numa pasta pessoal de teste, não chama.
    if !casa_verdadeira(casa) {
        return Err(t!("Lixeira de teste: o Finder não foi chamado.").into());
    }
    let antes = livre_no_disco();
    let roteiro = "with timeout of 600 seconds\ntell application \"Finder\" to empty trash\nend timeout";
    let saida = Command::new("/usr/bin/osascript").args(["-e", roteiro]).output();
    match saida {
        Ok(s) if s.status.success() => {
            std::thread::sleep(std::time::Duration::from_millis(800));
            Ok(livre_no_disco().saturating_sub(antes))
        }
        Ok(s) if String::from_utf8_lossy(&s.stderr).contains("-1743") => {
            Err(t!("Falta permitir o Finder em Ajustes, Automação.").into())
        }
        _ => Err(t!("O Finder não esvaziou a Lixeira.").into()),
    }
}

fn casa_verdadeira(casa: &Path) -> bool {
    unsafe {
        let p = libc::getpwuid(libc::getuid());
        !p.is_null() && Path::new(std::ffi::OsStr::from_bytes(std::ffi::CStr::from_ptr((*p).pw_dir).to_bytes())) == casa
    }
}

fn livre_no_disco() -> u64 {
    unsafe {
        let mut s: libc::statfs = zeroed();
        if libc::statfs(c"/System/Volumes/Data".as_ptr(), &mut s) != 0 {
            return 0;
        }
        s.f_bavail * s.f_bsize as u64
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::fs;

    /// Pasta pessoal de mentira, apagada no fim.
    struct Casa(PathBuf);

    impl Casa {
        fn nova(nome: &str) -> Self {
            let p = std::env::temp_dir().join(format!("respiro-casa-{nome}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p.canonicalize().unwrap())
        }

        fn arquivo(&self, onde: &str, mb: usize) -> PathBuf {
            let p = self.0.join(onde);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, vec![7u8; mb * 1_000_000]).unwrap();
            // Antes de chegar ao disco, o arquivo ainda não ocupa blocos e mediria zero.
            fs::File::open(&p).unwrap().sync_all().unwrap();
            p
        }
    }

    impl Drop for Casa {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn regra(nome: &str) -> &'static Regra {
        LISTA.iter().find(|r| r.0 == nome).unwrap()
    }

    /// Ninguém rodando e nada aberto.
    fn sossego() -> Uso {
        Uso { programas: vec![], abertos: "n/nada".into() }
    }

    #[test]
    fn apaga_so_o_cache_e_poupa_o_vizinho() {
        let c = Casa::nova("vizinho");
        c.arquivo("Library/Caches/BraveSoftware/Brave-Browser/Default/Cache/Cache_Data/a", 6);
        c.arquivo("Library/Caches/BraveSoftware/Brave-Browser/Profile 2/Code Cache/js/b", 2);
        let fica = c.arquivo("Library/Caches/BraveSoftware/Brave-Browser/Default/Bookmarks", 1);
        let mut i = medir(&c.0, regra("Brave"), Some(&sossego())).unwrap();
        assert_eq!((i.tipo, i.pastas.len()), (Tipo::Cache, 2));
        assert!((8_000_000..8_100_000).contains(&i.tamanho), "{}", i.tamanho);
        i.donos = &[]; // O Brave de verdade pode estar aberto durante o teste.
        let r = apagar(&c.0, vec![i]);
        assert_eq!(r.feitos.len(), 1, "{:?}", r.avisos);
        assert!(r.feitos[0].1 >= 8_000_000 && fica.exists());
        assert!(!c.0.join("Library/Caches/BraveSoftware/Brave-Browser/Default/Cache").exists());
        assert!(sobras_em(&c.0.join("Library/Caches/BraveSoftware/Brave-Browser/Default")).is_empty());
    }

    #[test]
    fn nao_segue_atalho_para_fora() {
        let c = Casa::nova("atalho");
        let precioso = c.arquivo("Documentos/importante/foto", 6);
        fs::create_dir_all(c.0.join(".cache")).unwrap();
        std::os::unix::fs::symlink(c.0.join("Documentos/importante"), c.0.join(".cache/uv")).unwrap();
        assert!(medir(&c.0, regra("uv"), Some(&sossego())).is_none());
        // Atalho dentro do cache: some o atalho, fica o arquivo.
        c.arquivo(".npm/_cacache/pacote", 6);
        std::os::unix::fs::symlink(&precioso, c.0.join(".npm/_cacache/atalho")).unwrap();
        remover(&c.0.join(".npm/_cacache")).unwrap();
        assert!(precioso.exists() && !c.0.join(".npm/_cacache").exists());
    }

    #[test]
    fn em_uso_fica_de_fora() {
        let c = Casa::nova("uso");
        let a = c.arquivo(".cache/uv/archive-v0/x/python", 6);
        let tipo = |u: Option<&Uso>| medir(&c.0, regra("uv"), u).unwrap().tipo;
        assert_eq!(tipo(Some(&sossego())), Tipo::Cache);
        assert_eq!(tipo(None), Tipo::EmUso);
        let com = |p: &str| Uso { programas: vec![p.into()], ..sossego() };
        assert_eq!(tipo(Some(&com("/Users/x/.local/bin/uv uv run"))), Tipo::EmUso);
        assert_eq!(tipo(Some(&com(&format!("/bin/python {}", a.display())))), Tipo::EmUso);
        assert_eq!(tipo(Some(&Uso { programas: vec![], abertos: format!("n{}\n", a.display()) })), Tipo::EmUso);
        // Com um arquivo aberto de verdade, nem com a ordem dada ele sai.
        let i = medir(&c.0, regra("uv"), Some(&sossego())).unwrap();
        let _aberto = fs::File::open(&a).unwrap();
        let r = apagar(&c.0, vec![i]);
        assert!(r.feitos.is_empty() && r.avisos.len() == 1 && a.exists());
    }

    /// Confere a leitura em lote com a de um arquivo por vez, numa pasta com centenas deles.
    #[test]
    fn lote_da_o_mesmo_que_um_por_um() {
        let c = Casa::nova("lote");
        let mut um_por_um = 0;
        for n in 0..900 {
            let a = c.arquivo(&format!("p/{}/nome-comprido-do-arquivo-número-{n}.js", n % 3), 0);
            fs::write(&a, vec![1u8; 50 * n]).unwrap();
        }
        c.arquivo("p/grande", 3);
        fs::hard_link(c.0.join("p/grande"), c.0.join("p/ligado")).unwrap();
        std::os::unix::fs::symlink(c.0.join("p/grande"), c.0.join("p/atalho")).unwrap();
        unsafe { libc::sync() };
        for pasta in ["p/0", "p/1", "p/2"] {
            for i in fs::read_dir(c.0.join(pasta)).unwrap().flatten() {
                um_por_um += blocos_proprios(&i.path()).unwrap();
            }
        }
        assert!(um_por_um > 10_000_000);
        // Os dois nomes do mesmo arquivo não contam: apagar um deles não devolve nada.
        assert_eq!(tamanho_real(&c.0.join("p")), um_por_um);
    }

    #[test]
    fn copia_compartilhada_nao_conta_como_espaco() {
        let c = Casa::nova("clone");
        let a = c.arquivo(".cache/uv/pacote", 6);
        assert!(tamanho_real(&c.0.join(".cache/uv")) >= 6_000_000);
        let [de, para] = [a, c.0.join("projeto")].map(|p| CString::new(p.as_os_str().as_bytes()).unwrap());
        assert_eq!(unsafe { libc::clonefile(de.as_ptr(), para.as_ptr(), 0) }, 0);
        assert!(tamanho_real(&c.0.join(".cache/uv")) < 100_000);
    }

    #[test]
    fn lixeira_de_teste_nunca_chama_o_finder() {
        let c = Casa::nova("lixo");
        assert!(lixeira(&c.0).is_none());
        let a = c.arquivo(".Trash/velho", 1);
        let i = lixeira(&c.0).unwrap();
        assert_eq!((i.detalhe.as_str(), i.tipo), ("1 item", Tipo::Lixeira));
        assert!(apagar(&c.0, vec![i]).feitos.is_empty() && a.exists());
    }

    #[test]
    fn lista_nao_tem_conversa_nem_modelo_de_voz() {
        for (_, _, onde, _) in LISTA {
            let pastas = match onde { Onde::Pastas(p) => p.to_vec(), Onde::Navegador(b) => vec![*b] };
            for p in pastas {
                assert!(p.split('/').count() >= 2, "{p}");
                for proibido in ["speech", "whisper", "huggingface", "hyperframes", "_npx", "com.apple", "rex", ".claude", ".codex"] {
                    assert!(!p.to_lowercase().contains(proibido), "{p}");
                }
            }
        }
    }
}
