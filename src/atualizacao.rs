//! Versões novas do Respiro: pergunta ao GitHub, baixa, confere a assinatura e troca o app.
//! É a única conexão que o Respiro faz, e dá para desligar no menu.

use std::path::{Path, PathBuf};
use std::process::Command;

use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSBundle, NSData, NSDictionary, NSJSONReadingOptions, NSJSONSerialization, NSString};

pub const PAGINA: &str = "https://github.com/ryaanpng/respiro/releases/latest";
const CONSULTA: &str = "https://api.github.com/repos/ryaanpng/respiro/releases/latest";
/// O pacote só pode vir daqui, diga o GitHub o que disser.
const ORIGEM: &str = "https://github.com/ryaanpng/respiro/releases/download/";
const PACOTE: &str = "Respiro.zip";

/// A versão é a data do lançamento: 2026.12.27. Uma segunda no mesmo dia ganha "-2".
pub const ATUAL: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nova {
    pub versao: String,
    pub pagina: String,
    pacote: String,
}

/// O que deu errado, já com a frase que a pessoa vai ler.
pub type Falha = &'static str;

fn numeros(versao: &str) -> Vec<u32> {
    versao.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

pub fn mais_nova(a: &str, b: &str) -> bool {
    numeros(a) > numeros(b)
}

fn curl(extra: &[&str]) -> Option<Vec<u8>> {
    // Só https, inclusive se houver desvio de endereço. O GitHub exige um nome de cliente.
    let base = ["-sSL", "--proto", PROTOCOLO, "--proto-redir", PROTOCOLO, "--connect-timeout", "15", "-A", "Respiro"];
    let saida = Command::new("/usr/bin/curl").args(base).args(extra).output().ok()?;
    saida.status.success().then_some(saida.stdout)
}

#[cfg(not(feature = "oficina"))]
const PROTOCOLO: &str = "=https";
#[cfg(feature = "oficina")]
const PROTOCOLO: &str = "=http,https";

/// Endereços da consulta e do pacote. Só a versão de oficina, que não é distribuída, aceita outro
/// servidor, para testar a troca do começo ao fim.
fn enderecos() -> (String, String) {
    #[cfg(feature = "oficina")]
    if let Ok(s) = std::env::var("RESPIRO_SERVIDOR") {
        return (format!("{s}/latest"), format!("{s}/"));
    }
    (CONSULTA.into(), ORIGEM.into())
}

/// `Ok(None)` quando já está na mais nova.
pub fn procurar() -> Result<Option<Nova>, Falha> {
    let falhou = || t!("Confira a internet e tente de novo daqui a pouco.");
    let (consulta, origem) = enderecos();
    let resposta = curl(&["--max-time", "30", "-H", "Accept: application/vnd.github+json", "-w", "\n%{http_code}", &consulta]).ok_or_else(falhou)?;
    let corte = resposta.iter().rposition(|b| *b == b'\n').ok_or_else(falhou)?;
    match &resposta[corte + 1..] {
        b"200" => {}
        // Ainda não há nenhuma versão publicada.
        b"404" => return Ok(None),
        _ => return Err(falhou()),
    }
    let nova = ler(&resposta[..corte], &origem).ok_or_else(falhou)?;
    Ok(Some(nova).filter(|n| mais_nova(&n.versao, ATUAL)))
}

fn ler(json: &[u8], origem: &str) -> Option<Nova> {
    let d = NSJSONSerialization::JSONObjectWithData_options_error(&NSData::with_bytes(json), NSJSONReadingOptions(0)).ok()?;
    let d = d.downcast::<NSDictionary>().ok()?;
    let texto = |d: &NSDictionary, c: &str| Some(d.objectForKey(&NSString::from_str(c))?.downcast::<NSString>().ok()?.to_string());
    let versao = texto(&d, "tag_name")?.trim_start_matches('v').to_string();
    if numeros(&versao).len() < 3 || !versao.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-') {
        return None;
    }
    let arquivos: Retained<NSArray> = d.objectForKey(&NSString::from_str("assets"))?.downcast().ok()?;
    let pacote = arquivos.iter().find_map(|a| {
        let a = a.downcast::<NSDictionary>().ok()?;
        (texto(&a, "name")? == PACOTE).then(|| texto(&a, "browser_download_url"))?
    })?;
    let pagina = texto(&d, "html_url").filter(|p| p.starts_with("https://github.com/")).unwrap_or_else(|| PAGINA.into());
    pacote.starts_with(origem).then_some(Nova { versao, pagina, pacote })
}

/// Baixa, confere e põe no lugar. Ao voltar com `Ok`, falta só abrir de novo.
pub fn instalar(nova: &Nova) -> Result<(), Falha> {
    let aqui = PathBuf::from(NSBundle::mainBundle().bundlePath().to_string());
    if !aqui.starts_with("/Applications") {
        return Err(t!("Para se atualizar, o Respiro precisa estar na pasta Aplicativos."));
    }
    let pasta = std::env::temp_dir().join(format!("respiro-atualizacao-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pasta);
    let feito = std::fs::create_dir_all(&pasta).map_err(|_| t!("O download não terminou. Nada foi trocado.")).and_then(|_| {
        let app = baixar(nova, &pasta)?;
        if !confere(&app, &aqui, &nova.versao) {
            return Err(t!("O pacote não tem a mesma assinatura deste Respiro. Nada foi trocado."));
        }
        trocar(&app, &aqui, &pasta.join("anterior.app")).map_err(|_| t!("O macOS não deixou trocar o app. Nada foi trocado."))
    });
    let _ = std::fs::remove_dir_all(&pasta);
    feito
}

fn baixar(nova: &Nova, pasta: &Path) -> Result<PathBuf, Falha> {
    let falhou = || t!("O download não terminou. Nada foi trocado.");
    let zip = pasta.join(PACOTE);
    // O pacote tem menos de 1 MB; 50 é só um teto contra um arquivo errado.
    let limites = ["-f", "--max-time", "180", "--max-filesize", "50000000", "-o"];
    curl(&[&limites[..], &[&zip.to_string_lossy(), &nova.pacote]].concat()).ok_or_else(falhou)?;
    let aberto = pasta.join("nova");
    let abriu = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&aberto).output();
    let app = aberto.join("Respiro.app");
    (abriu.is_ok_and(|a| a.status.success()) && app.is_dir()).then_some(app).ok_or_else(falhou)
}

/// O mesmo identificador e o mesmo certificado do app que está rodando, e a versão prometida.
fn confere(nova: &Path, atual: &Path, versao: &str) -> bool {
    let Some(exigencia) = exigencia(atual) else { return false };
    let assinado = Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep", &format!("-R={exigencia}")]).arg(nova).output();
    let dentro = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(nova.join("Contents/Info.plist"))
        .output();
    assinado.is_ok_and(|a| a.status.success())
        && dentro.is_ok_and(|d| String::from_utf8_lossy(&d.stdout).trim() == versao)
        && mais_nova(versao, ATUAL)
}

/// Como o macOS reconhece este app. Uma cópia assinada sem certificado só reconhece a si mesma, e
/// então nenhum pacote serve: quem compilou o Respiro atualiza compilando de novo.
fn exigencia(app: &Path) -> Option<String> {
    let saida = Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(app).output().ok()?;
    let texto = String::from_utf8_lossy(&saida.stdout).into_owned();
    let linha = texto.lines().find_map(|l| l.split_once("designated => "))?.1.trim();
    (linha.contains("identifier") && linha.contains("certificate")).then(|| linha.to_string())
}

fn trocar(nova: &Path, aqui: &Path, anterior: &Path) -> std::io::Result<()> {
    std::fs::rename(aqui, anterior)?;
    std::fs::rename(nova, aqui).inspect_err(|_| {
        let _ = std::fs::rename(anterior, aqui);
    })
}

/// Espera este processo sair e abre o app que ficou no lugar.
pub fn abrir_de_novo() {
    // Logo que o processo acaba, o macOS às vezes ainda o dá como aberto e recusa o pedido (erro -600).
    let espera = "while /bin/kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.2; done; \
        for n in 1 2 3 4 5 6 7 8 9 10; do /usr/bin/open \"$2\" 2>/dev/null && exit; /bin/sleep 0.5; done";
    let app = NSBundle::mainBundle().bundlePath().to_string();
    let _ = Command::new("/bin/sh").args(["-c", espera, "respiro", &std::process::id().to_string(), &app]).spawn();
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn versoes_por_data() {
        assert!(mais_nova("2026.12.28", "2026.12.27"));
        assert!(mais_nova("2027.1.2", "2026.12.31"));
        assert!(mais_nova("2026.12.27-2", "2026.12.27"));
        assert!(mais_nova("2026.12.28", "2026.12.27-3"));
        assert!(!mais_nova("2026.12.27", "2026.12.27"));
        assert!(!mais_nova("2026.9.30", "2026.12.1"));
        assert!(mais_nova(ATUAL, "1.1.0"));
    }

    fn resposta(tag: &str, nome: &str, url: &str) -> Vec<u8> {
        let j = r#"{"tag_name":"TAG","html_url":"https://github.com/ryaanpng/respiro/releases/tag/TAG","assets":[{"name":"outro.txt","browser_download_url":"https://x"},{"name":"NOME","browser_download_url":"URL"}]}"#;
        j.replace("TAG", tag).replace("NOME", nome).replace("URL", url).into_bytes()
    }

    #[test]
    fn le_a_resposta_do_github() {
        let certo = format!("{ORIGEM}v2026.12.28/Respiro.zip");
        let n = ler(&resposta("v2026.12.28", PACOTE, &certo), ORIGEM).unwrap();
        assert_eq!((n.versao.as_str(), n.pacote.as_str()), ("2026.12.28", certo.as_str()));
        assert!(n.pagina.ends_with("/tag/v2026.12.28"));
        // Pacote de outro lugar, sem o arquivo, com versão estranha ou resposta quebrada: nada.
        assert!(ler(&resposta("v2026.12.28", PACOTE, "https://github.com/outro/respiro/Respiro.zip"), ORIGEM).is_none());
        assert!(ler(&resposta("v2026.12.28", "Outro.zip", &certo), ORIGEM).is_none());
        assert!(ler(&resposta("v2026.12.28;rm", PACOTE, &certo), ORIGEM).is_none());
        assert!(ler(&resposta("beta", PACOTE, &certo), ORIGEM).is_none());
        assert!(ler(b"<html>", ORIGEM).is_none());
    }

    #[test]
    fn volta_atras_se_a_troca_falhar() {
        let p = std::env::temp_dir().join(format!("respiro-teste-troca-{}", std::process::id()));
        let (aqui, nova, anterior) = (p.join("Respiro.app"), p.join("nova.app"), p.join("anterior.app"));
        std::fs::create_dir_all(&aqui).unwrap();
        std::fs::write(aqui.join("v"), "1").unwrap();
        assert!(trocar(&nova, &aqui, &anterior).is_err());
        assert_eq!(std::fs::read_to_string(aqui.join("v")).unwrap(), "1");
        std::fs::create_dir_all(&nova).unwrap();
        std::fs::write(nova.join("v"), "2").unwrap();
        trocar(&nova, &aqui, &anterior).unwrap();
        assert_eq!(std::fs::read_to_string(aqui.join("v")).unwrap(), "2");
        std::fs::remove_dir_all(&p).unwrap();
    }
}
