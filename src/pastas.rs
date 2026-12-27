//! O que mais ocupa os projetos: pastas que um comando refaz, vídeos grandes e downloads antigos.
//! Nada é apagado: o que a pessoa escolhe vai para a Lixeira, e só se ninguém estiver usando.

use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use objc2_foundation::{NSFileManager, NSString, NSURL};

use crate::alivio::tempo;
use crate::limpeza::{Uso, tamanho_real};
use crate::servidores::nome_do_projeto;

const DIA: u64 = 86_400;
const MB: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    /// Volta com um comando no projeto (npm install, cargo build).
    Refaz,
    Video,
    Download,
    EmUso,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub tipo: Tipo,
    pub nome: String,
    pub detalhe: String,
    pub tamanho: u64,
    pub caminho: PathBuf,
    /// Pasta que, com algo aberto dentro, impede de mexer.
    projeto: PathBuf,
}

#[cfg(feature = "oficina")]
impl Item {
    pub fn exemplo(tipo: Tipo, nome: &str, detalhe: String, tamanho: u64) -> Self {
        Self { tipo, nome: nome.into(), detalhe, tamanho, caminho: PathBuf::new(), projeto: PathBuf::new() }
    }
}

#[derive(Default)]
pub struct Resultado {
    pub feitos: Vec<(String, u64)>,
    pub avisos: Vec<String>,
}

/// Quantos de cada tipo cabem na tela.
const CABEM: [(Tipo, usize); 4] = [(Tipo::Refaz, 7), (Tipo::Video, 3), (Tipo::Download, 3), (Tipo::EmUso, 2)];

/// Pasta e o arquivo ao lado que prova que ela pode ser refeita.
const REFAZ: &[(&str, &[&str])] = &[
    ("node_modules", &["package.json"]),
    (".next", &["package.json"]),
    (".nuxt", &["package.json"]),
    (".turbo", &["package.json"]),
    (".svelte-kit", &["package.json"]),
    (".parcel-cache", &["package.json"]),
    ("target", &["Cargo.toml"]),
    ("Pods", &["Podfile"]),
    (".gradle", &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"]),
    ("venv", &["requirements.txt", "pyproject.toml", "uv.lock", "Pipfile"]),
    (".venv", &["requirements.txt", "pyproject.toml", "uv.lock", "Pipfile"]),
];

const VIDEOS: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "m4v"];

// -------------------------------------------------------------- procurar

pub fn procurar(casa: &Path) -> Achados {
    let mut avisos = Vec::new();
    let mut raizes = Vec::new();
    // Música, Fotos e Biblioteca ficam de fora: são coleções e dados de apps, não projetos.
    let fora = ["Library", "Applications", "Music", "Pictures", "Public", "Downloads"];
    for i in std::fs::read_dir(casa).into_iter().flatten().flatten() {
        let nome = i.file_name().to_string_lossy().into_owned();
        if i.file_type().is_ok_and(|t| t.is_dir()) && !nome.starts_with('.') && !fora.contains(&nome.as_str()) {
            raizes.push(i.path());
        }
    }
    let baixados = casa.join("Downloads");
    for p in raizes.iter().chain([&baixados]) {
        if std::fs::read_dir(p).is_err_and(|e| e.kind() == ErrorKind::PermissionDenied) {
            avisos.push(t!("Sem permissão para ver {}. Libere em Ajustes, Privacidade.", nome_da_pasta(p)));
        }
    }
    let mut itens = varrer(raizes);
    itens.extend(downloads(&baixados));
    medir(&mut itens);
    let minimo = |i: &Item| if i.tipo == Tipo::Download { 50 * MB } else { 100 * MB };
    itens.retain(|i| i.tamanho >= minimo(i));
    itens.sort_by_key(|i| std::cmp::Reverse(i.tamanho));
    itens.truncate(60);
    let uso = Uso::ler();
    for i in &mut itens {
        // Sem conseguir ver quem usa a pasta, trata como em uso.
        if uso.as_ref().is_none_or(|u| em_uso(u, i)) {
            i.tipo = Tipo::EmUso;
        }
    }
    let mut itens: Vec<Item> = CABEM.iter().flat_map(|(t, n)| itens.iter().filter(move |i| i.tipo == *t).take(*n)).cloned().collect();
    separar_iguais(&mut itens);
    Achados { itens, avisos }
}

pub struct Achados {
    pub itens: Vec<Item>,
    pub avisos: Vec<String>,
}

/// Cópias do mesmo projeto teriam o mesmo nome na lista; ganham a primeira pasta em que diferem.
fn separar_iguais(itens: &mut [Item]) {
    let antes: Vec<(String, String, PathBuf)> = itens.iter().map(|i| (i.nome.clone(), i.detalhe.clone(), i.projeto.clone())).collect();
    for (n, i) in itens.iter_mut().enumerate() {
        let igual = antes.iter().enumerate().find(|(m, a)| *m != n && (&a.0, &a.1) == (&i.nome, &i.detalhe));
        let Some((_, outro)) = igual else { continue };
        let diferente = i.projeto.iter().zip(outro.2.iter()).find(|(a, b)| a != b).map(|(a, _)| a.to_string_lossy());
        if let Some(d) = diferente.filter(|d| *d != i.nome) {
            i.nome = format!("{d}, {}", i.nome);
        }
    }
}

fn nome_da_pasta(p: &Path) -> &'static str {
    match p.file_name().and_then(|n| n.to_str()) {
        Some("Documents") => t!("Documentos"),
        Some("Desktop") => t!("a Mesa"),
        Some("Downloads") => t!("Downloads"),
        Some("Movies") => t!("Filmes"),
        _ => t!("uma pasta"),
    }
}

fn em_uso(u: &Uso, i: &Item) -> bool {
    u.usa(std::slice::from_ref(&i.caminho), &[]) || u.aberto_em(&i.projeto)
}

/// Quatro trabalhadores dividindo a mesma fila de pastas.
fn varrer(raizes: Vec<PathBuf>) -> Vec<Item> {
    let fila = Mutex::new((raizes, 0usize));
    let achados = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                baixa_prioridade();
                loop {
                    let pasta = {
                        let mut f = fila.lock().unwrap();
                        match f.0.pop() {
                            Some(p) => {
                                f.1 += 1;
                                p
                            }
                            // Fila vazia, mas alguém ainda pode pôr mais pastas nela.
                            None if f.1 > 0 => {
                                drop(f);
                                std::thread::sleep(std::time::Duration::from_millis(1));
                                continue;
                            }
                            None => return,
                        }
                    };
                    let (dentro, itens) = olhar(&pasta);
                    if !itens.is_empty() {
                        achados.lock().unwrap().extend(itens);
                    }
                    let mut f = fila.lock().unwrap();
                    f.0.extend(dentro);
                    f.1 -= 1;
                }
            });
        }
    });
    achados.into_inner().unwrap()
}

/// Uma pasta: devolve as subpastas a visitar e o que achou nela.
fn olhar(pasta: &Path) -> (Vec<PathBuf>, Vec<Item>) {
    let (mut dentro, mut itens) = (Vec::new(), Vec::new());
    let Ok(lista) = std::fs::read_dir(pasta) else { return (dentro, itens) };
    for i in lista.flatten() {
        // Atalho não é seguido: levaria para fora ou contaria duas vezes.
        let Ok(tipo) = i.file_type() else { continue };
        let nome = i.file_name().to_string_lossy().into_owned();
        if tipo.is_dir() {
            if let Some((_, provas)) = REFAZ.iter().find(|r| r.0 == nome) {
                if provas.iter().any(|p| pasta.join(p).is_file()) {
                    itens.push(Item {
                        tipo: Tipo::Refaz,
                        nome: nome_do_projeto(pasta),
                        detalhe: nome,
                        tamanho: 0,
                        caminho: i.path(),
                        projeto: pasta.into(),
                    });
                    continue;
                }
                if nome == "node_modules" {
                    continue;
                }
            }
            // Pacotes que o Finder mostra como um arquivo só, e o histórico do git.
            let pacote = [".app", ".photoslibrary", ".fcpbundle", ".imovielibrary", ".bundle"].iter().any(|f| nome.ends_with(f));
            if nome != ".git" && !pacote {
                dentro.push(i.path());
            }
        } else if tipo.is_file() && nome.rsplit_once('.').is_some_and(|(_, f)| VIDEOS.contains(&f.to_lowercase().as_str())) {
            let Ok(m) = i.metadata() else { continue };
            // Recente demais pode ser um render saindo agora.
            if m.len() >= 100 * MB && idade(&m) > 3600 {
                let detalhe = t!("há {}", tempo(idade(&m)));
                itens.push(Item { tipo: Tipo::Video, nome, detalhe, tamanho: 0, caminho: i.path(), projeto: i.path() });
            }
        }
    }
    (dentro, itens)
}

/// Itens soltos em Downloads há mais de 30 dias.
fn downloads(pasta: &Path) -> Vec<Item> {
    let ler = |i: std::fs::DirEntry| {
        let (nome, m) = (i.file_name().to_string_lossy().into_owned(), i.metadata().ok()?);
        let velho = idade(&m) > 30 * DIA && !m.is_symlink() && !nome.starts_with('.');
        let detalhe = t!("há {}", tempo(idade(&m)));
        velho.then(|| Item { tipo: Tipo::Download, nome, detalhe, tamanho: 0, caminho: i.path(), projeto: i.path() })
    };
    std::fs::read_dir(pasta).into_iter().flatten().flatten().filter_map(ler).collect()
}

/// Segundos desde que o arquivo chegou ou mudou. Um download guarda a data de quem o criou.
fn idade(m: &Metadata) -> u64 {
    let quando = [m.modified().ok(), m.created().ok()].into_iter().flatten().max();
    quando.and_then(|q| SystemTime::now().duration_since(q).ok()).map_or(0, |d| d.as_secs())
}

fn medir(itens: &mut [Item]) {
    let fila = Mutex::new(itens.iter_mut());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                baixa_prioridade();
                loop {
                    let Some(i) = fila.lock().unwrap().next() else { return };
                    i.tamanho = tamanho_real(&i.caminho);
                }
            });
        }
    });
}

/// Cede a vez ao que estiver em uso.
fn baixa_prioridade() {
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
}

// -------------------------------------------------------------- Lixeira

pub fn para_a_lixeira(casa: &Path, itens: Vec<Item>, mover: impl Fn(&Path) -> Result<(), String>) -> Resultado {
    let mut r = Resultado::default();
    // Confere de novo: a lista pode ter ficado minutos na tela.
    let uso = Uso::ler();
    for i in itens {
        if i.tipo == Tipo::EmUso || uso.as_ref().is_none_or(|u| em_uso(u, &i)) {
            r.avisos.push(t!("{} está em uso e ficou no lugar.", i.nome));
        } else if !no_lugar(casa, &i.caminho) {
            r.avisos.push(t!("{} mudou de lugar; não mexi.", i.nome));
        } else {
            match mover(&i.caminho) {
                Ok(()) => r.feitos.push((format!("{}, {}", i.nome, i.detalhe), i.tamanho)),
                Err(_) => r.avisos.push(t!("O macOS não deixou mover {}.", i.nome)),
            }
        }
    }
    r
}

/// Existe, está dentro da pasta pessoal e nenhum atalho no caminho leva a outro lugar.
fn no_lugar(casa: &Path, p: &Path) -> bool {
    let (Ok(casa_real), Ok(real), Ok(dentro)) = (casa.canonicalize(), p.canonicalize(), p.strip_prefix(casa)) else {
        return false;
    };
    dentro.components().count() >= 2 && real == casa_real.join(dentro)
}

/// O mesmo que "Mover para o Lixo" do Finder.
pub fn lixeira_do_mac(p: &Path) -> Result<(), String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    let r = NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None);
    r.map_err(|e| e.localizedDescription().to_string())
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::cell::RefCell;
    use std::fs;

    struct Casa(PathBuf);

    impl Casa {
        fn nova(nome: &str) -> Self {
            let p = std::env::temp_dir().join(format!("respiro-pastas-{nome}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p.canonicalize().unwrap())
        }

        fn arquivo(&self, onde: &str, mb: usize) -> PathBuf {
            let p = self.0.join(onde);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, vec![7u8; mb * 1_000_000]).unwrap();
            fs::File::open(&p).unwrap().sync_all().unwrap();
            p
        }

        fn velho(&self, onde: &str, mb: usize, dias: u64) -> PathBuf {
            let p = self.arquivo(onde, mb);
            let quando = SystemTime::now() - std::time::Duration::from_secs(dias * DIA);
            // Voltar a data de modificação para antes da de criação puxa a de criação junto.
            fs::File::options().write(true).open(&p).unwrap().set_modified(quando).unwrap();
            p
        }
    }

    impl Drop for Casa {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn acha_so_o_que_da_para_refazer() {
        let c = Casa::nova("acha");
        c.arquivo("Documents/loja/package.json", 0);
        c.arquivo("Documents/loja/node_modules/a/b.js", 101);
        c.arquivo("Documents/loja/node_modules/a/node_modules/c.js", 1);
        // Sem o arquivo que prova a origem, "target" pode ser qualquer coisa da pessoa.
        c.arquivo("Documents/fotos/target/unica.raw", 101);
        c.velho("Documents/filme/final.mp4", 102, 3);
        c.arquivo("Documents/filme/saindo-agora.mp4", 101);
        c.velho("Downloads/instalador.dmg", 60, 40);
        c.velho("Downloads/recente.dmg", 60, 5);
        let r = procurar(&c.0);
        let v: Vec<_> = r.itens.iter().map(|i| (i.tipo, i.nome.as_str(), i.tamanho / MB)).collect();
        assert_eq!(v, [(Tipo::Refaz, "loja", 102), (Tipo::Video, "final.mp4", 102), (Tipo::Download, "instalador.dmg", 60)]);
        assert!(r.avisos.is_empty());
    }

    #[test]
    fn copias_do_mesmo_projeto_ganham_nomes_diferentes() {
        let item = |p: &str| Item {
            tipo: Tipo::Refaz,
            nome: "tracedraw".into(),
            detalhe: "target".into(),
            tamanho: 1,
            caminho: Path::new(p).join("target"),
            projeto: p.into(),
        };
        let mut v = [item("/u/chat/api/tracedraw"), item("/u/vetor/api/tracedraw")];
        separar_iguais(&mut v);
        assert_eq!(v.map(|i| i.nome), ["chat, tracedraw", "vetor, tracedraw"]);
    }

    #[test]
    fn em_uso_ou_fora_do_lugar_nao_sai() {
        let c = Casa::nova("uso");
        c.arquivo("Documents/loja/package.json", 0);
        let dentro = c.arquivo("Documents/loja/node_modules/a.js", 101);
        let livre = procurar(&c.0).itens;
        assert_eq!(livre[0].tipo, Tipo::Refaz);
        let movidos = RefCell::new(Vec::new());
        let mover = |p: &Path| {
            movidos.borrow_mut().push(p.to_path_buf());
            Ok(())
        };
        // Qualquer arquivo aberto no projeto segura a pasta, mesmo fora dela.
        let aberto = fs::File::open(c.0.join("Documents/loja/package.json")).unwrap();
        assert_eq!(procurar(&c.0).itens[0].tipo, Tipo::EmUso);
        let r = para_a_lixeira(&c.0, livre.clone(), mover);
        assert!(r.feitos.is_empty() && r.avisos[0].contains("em uso"), "{:?}", r.avisos);
        drop(aberto);
        // Trocada por um atalho enquanto a lista estava na tela.
        let fora = c.0.join("Documents/outra");
        fs::rename(dentro.parent().unwrap(), &fora).unwrap();
        std::os::unix::fs::symlink(&fora, dentro.parent().unwrap()).unwrap();
        assert!(para_a_lixeira(&c.0, livre.clone(), mover).avisos[0].contains("mudou de lugar"));
        assert!(movidos.borrow().is_empty());
        fs::remove_file(dentro.parent().unwrap()).unwrap();
        fs::rename(&fora, dentro.parent().unwrap()).unwrap();
        assert_eq!(para_a_lixeira(&c.0, livre, mover).feitos.len(), 1);
        assert_eq!(movidos.borrow()[0], c.0.join("Documents/loja/node_modules"));
    }
}
