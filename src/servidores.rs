//! Servidores abertos: quem atende numa porta deste Mac, de qual projeto é e quanto pesa.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::alivio::{self, Item, Processo, Tabela, Tipo, arquivo};
use crate::leituras::argumentos;
use crate::limpeza;

pub struct Servidor {
    pub projeto: String,
    pub ferramenta: String,
    pub porta: u16,
    pub pasta: Option<PathBuf>,
    /// Alguém está ligado nele agora, como uma aba do navegador.
    pub ligado: bool,
    /// Falso para banco de dados, que não abre no navegador.
    pub web: bool,
    pub idade: u64,
    /// O que "Encerrar" fecha: o servidor e quem o mantém de pé.
    pub item: Item,
}

pub fn listar() -> Vec<Servidor> {
    let uid = unsafe { libc::getuid() }.to_string();
    let Ok(saida) = Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-a", "-u", &uid, "-FpnT"]).output() else {
        return Vec::new();
    };
    let t = alivio::tabela();
    let casa = limpeza::casa().unwrap_or_default();
    let mut achados: HashMap<i32, Servidor> = HashMap::new();
    for (pid, (porta, ligado)) in alivio::portas(&String::from_utf8_lossy(&saida.stdout)) {
        let Some(p) = t.get(&pid).filter(|p| interessa(&p.caminho)) else { continue };
        let args = argumentos(pid);
        if !alivio::passa(&args) {
            continue;
        }
        let raiz = raiz(&t, pid, argumentos);
        let (ferramenta, web) = ferramenta(&p.caminho, &args);
        let pasta = pasta_do_processo(pid).filter(|p| *p != casa && p.components().count() > 2);
        let projeto = pasta.as_ref().map_or(ferramenta.clone(), |p| nome_do_projeto(p));
        let item = alivio::novo(Tipo::Servidor, projeto.clone(), String::new(), alivio::familia(&t, raiz));
        let novo = Servidor { projeto, ferramenta, porta, pasta, ligado, web, idade: p.idade, item };
        // O mesmo servidor pode atender em várias portas; vale a menor, que costuma ser a da página.
        match achados.get_mut(&raiz) {
            Some(s) if s.porta <= porta => s.ligado |= ligado,
            Some(s) => *s = Servidor { ligado: ligado || s.ligado, ..novo },
            None => _ = achados.insert(raiz, novo),
        }
    }
    let mut v: Vec<Servidor> = achados.into_values().collect();
    v.sort_by_key(|s| (std::cmp::Reverse(s.item.memoria), s.porta));
    v
}

/// Fora aplicativos, partes do macOS e as próprias sessões do Claude e do Codex.
pub fn interessa(caminho: &str) -> bool {
    let nome = arquivo(caminho);
    let app = caminho.contains(".app/") && !caminho.contains("/Python.app/");
    let sistema = ["/System/", "/usr/libexec/", "/usr/sbin/", "/Library/Apple/", "/Library/SystemExtensions/"];
    let agente = caminho.contains("/claude/versions/") || caminho.contains("/.codex/") || matches!(nome, "claude" | "codex");
    !app && !agente && !sistema.iter().any(|s| caminho.starts_with(s))
}

fn ferramenta(caminho: &str, args: &str) -> (String, bool) {
    if let Some(nome) = alivio::nome_do_servidor(args) {
        return (nome.into(), true);
    }
    let nome = arquivo(caminho);
    let banco = [("postgres", "Postgres"), ("redis-server", "Redis"), ("mysqld", "MySQL"), ("mongod", "MongoDB")];
    match banco.iter().find(|b| b.0 == nome) {
        Some(b) => (b.1.into(), false),
        None if nome == "node" => ("Node.js".into(), true),
        None if nome.to_lowercase().starts_with("python") => ("Python".into(), true),
        None => (nome.into(), true),
    }
}

/// Sobe do processo que atende até o comando que o ligou (npm run dev, por exemplo). Encerrar só
/// a ponta deixaria o comando de pé, às vezes ligando outra no lugar.
fn raiz(t: &Tabela, pid: i32, args: impl Fn(i32) -> String) -> i32 {
    let ferramenta = |p: &Processo| {
        let nome = arquivo(&p.caminho);
        matches!(nome, "node" | "bun" | "deno" | "npm" | "pnpm" | "yarn" | "uv" | "Python") || nome.starts_with("python")
    };
    let concha = |p: &Processo| matches!(arquivo(&p.caminho), "zsh" | "bash" | "sh");
    let (mut raiz, mut atual) = (pid, pid);
    while let Some((acima, p)) = t.get(&atual).and_then(|p| Some((p.pai, t.get(&p.pai)?))) {
        let args = args(acima);
        let sozinho = t.values().filter(|x| x.pai == acima).count() == 1;
        // Um comando que cuida de vários servidores não é parte deste.
        let segue = sozinho || alivio::nome_do_servidor(&args).is_some();
        if ferramenta(p) && segue && !e_agente(&args) {
            raiz = acima;
        } else if !(concha(p) && sozinho) {
            break;
        }
        atual = acima;
    }
    raiz
}

/// O próprio Claude ou Codex rodando em Node. Só o nome do programa conta: um projeto pode morar
/// numa pasta chamada .claude.
fn e_agente(args: &str) -> bool {
    args.split(' ').any(|a| matches!(arquivo(a), "claude" | "codex")) || args.contains("claude-code/")
}

/// Pasta em que o processo foi aberto.
fn pasta_do_processo(pid: i32) -> Option<PathBuf> {
    unsafe {
        let mut i: libc::proc_vnodepathinfo = zeroed();
        let tam = size_of::<libc::proc_vnodepathinfo>() as i32;
        if libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut i).cast(), tam) != tam {
            return None;
        }
        let bytes = std::slice::from_raw_parts((&raw const i.pvi_cdir.vip_path).cast::<u8>(), 1024);
        let fim = bytes.iter().position(|b| *b == 0)?;
        (fim > 1).then(|| Path::new(OsStr::from_bytes(&bytes[..fim])).to_path_buf())
    }
}

/// Último nome do caminho; quando ele não diz nada ("site", "app"), leva o de cima junto.
pub fn nome_do_projeto(pasta: &Path) -> String {
    let vagos: HashSet<&str> = [
        "site", "app", "apps", "web", "www", "api", "src", "repo", "server", "client", "cloud", "desktop", "frontend", "backend",
        "front", "back", "nextjs-version", "video", "out", "dist", "build", "public", "main", "code", "projeto", "final",
    ]
    .into();
    let nomes: Vec<String> = pasta.iter().map(|n| n.to_string_lossy().into_owned()).collect();
    let ultimo = nomes.last().cloned().unwrap_or_default();
    match nomes.len().checked_sub(2).map(|i| &nomes[i]) {
        Some(acima) if vagos.contains(ultimo.to_lowercase().as_str()) && acima != "/" => format!("{acima}/{ultimo}"),
        _ => ultimo,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn p(pai: i32, caminho: &str) -> Processo {
        Processo { pai, nasceu: 1, idade: 0, memoria: 10, cpu: 0, caminho: caminho.into() }
    }

    #[test]
    fn sobe_ate_o_comando_que_ligou() {
        let node = "/opt/homebrew/bin/node";
        let t: Tabela = [
            (1, p(0, "/sbin/launchd")),
            (10, p(1, "/bin/zsh")),
            (11, p(10, "/bin/zsh")),
            (12, p(11, node)), // npm run dev
            (13, p(12, node)), // next dev
            (14, p(13, node)), // next-server
            (15, p(14, node)),
            (20, p(1, node)), // um comando com dois servidores
            (21, p(20, node)),
            (22, p(20, node)),
            (30, p(1, "/Users/x/.local/share/claude/versions/2.1")),
            (31, p(30, "/bin/zsh")),
            (32, p(31, node)),
        ]
        .into();
        let args = |pid| if pid == 13 { "node next dev".to_string() } else { String::new() };
        assert_eq!(raiz(&t, 14, args), 12);
        assert_eq!(raiz(&t, 21, args), 21);
        assert_eq!(raiz(&t, 32, args), 32);
        // Projeto dentro de .claude sobe normalmente; o Claude em Node, não.
        assert_eq!(raiz(&t, 14, |_| "node /x/.claude/worktrees/loja/dev.js".into()), 12);
        assert_eq!(raiz(&t, 14, |_| "node /opt/homebrew/bin/claude".into()), 14);
    }

    #[test]
    fn so_servidores_de_trabalho() {
        assert!(interessa("/opt/homebrew/Cellar/node/25.9.0_2/bin/node"));
        assert!(interessa("/opt/homebrew/Cellar/python@3.13/3.13.1/Frameworks/Python.framework/Versions/3.13/Resources/Python.app/Contents/MacOS/Python"));
        assert!(!interessa("/Applications/Google Drive.app/Contents/MacOS/Google Drive"));
        assert!(!interessa("/usr/libexec/rapportd"));
        assert!(!interessa("/Users/x/.local/share/claude/versions/2.1.0"));
        assert_eq!(ferramenta("/opt/homebrew/bin/postgres", ""), ("Postgres".into(), false));
    }

    #[test]
    fn nome_vago_leva_o_de_cima() {
        assert_eq!(nome_do_projeto(Path::new("/Users/x/loja")), "loja");
        assert_eq!(nome_do_projeto(Path::new("/Users/x/loja/site")), "loja/site");
    }

    #[test]
    fn descobre_a_pasta_do_processo() {
        let esta = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(pasta_do_processo(std::process::id() as i32), Some(esta));
    }
}
